//! Cadence desktop shell: wires capture → engine → web view, plus tray,
//! global shortcut, pin-on-top and compact mode. All product logic lives in
//! `cadence-core`; this file only connects it to the window.

mod palette;

use std::sync::{Arc, Mutex};

use cadence_audio::Capture;
use cadence_core::cache::LyricsCache;
use cadence_core::config::{AudioInput, DetectionMode, Paths, Settings};
use cadence_core::engine::{Command, Engine, EngineConfig, LyricsService, MediaHint, Snapshot};
use cadence_core::{AudioSource, NoAudio, Ring};
use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tokio::sync::{mpsc, watch};

const TOGGLE_SHORTCUT: &str = "CmdOrCtrl+Alt+L";
const FULL_SIZE: (f64, f64) = (440.0, 640.0);
const COMPACT_SIZE: (f64, f64) = (460.0, 132.0);

struct AppState {
    cmd: mpsc::Sender<Command>,
    capture: Mutex<Option<Capture>>,
    settings: Mutex<Settings>,
    paths: Option<Paths>,
    latest: watch::Receiver<Snapshot>,
    palette: Mutex<Option<palette::Palette>>,
    menu: Mutex<Option<TrayChecks>>,
    /// True while the window shows the no-lyrics screen and wants a fast level feed.
    vibe: watch::Sender<bool>,
}

/// Keeps the now-playing watcher alive for the app's lifetime.
struct NowPlayingWatch(#[allow(dead_code)] Mutex<Option<std::sync::mpsc::Sender<()>>>);

struct TrayChecks {
    system: CheckMenuItem<tauri::Wry>,
    mic: CheckMenuItem<tauri::Wry>,
    pin: CheckMenuItem<tauri::Wry>,
    compact: CheckMenuItem<tauri::Wry>,
}

impl TrayChecks {
    /// The input choices only mean something while Cadence listens.
    fn show_input(&self, s: &Settings) {
        let listens = s.detection.mode.listens();
        let _ = self.system.set_enabled(listens);
        let _ = self.mic.set_enabled(listens);
        let _ = self
            .system
            .set_checked(listens && s.audio.input == AudioInput::System);
        let _ = self
            .mic
            .set_checked(listens && s.audio.input == AudioInput::Microphone);
    }
}

/// Everything the window draws, sent whenever it changes.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UiState {
    #[serde(flatten)]
    snap: Snapshot,
    input: AudioInput,
    pinned: bool,
    compact: bool,
    palette: Option<palette::Palette>,
    platform: &'static str,
    detection: DetectionMode,
    /// Show the one-time "Cadence can listen" notice.
    listen_notice: bool,
    /// Whether an AudD key is saved (the key itself stays on the Rust side).
    audd_key: bool,
}

impl AppState {
    fn ui(&self) -> UiState {
        let s = self.settings.lock().unwrap();
        UiState {
            snap: self.latest.borrow().clone(),
            input: s.audio.input,
            pinned: s.window.always_on_top,
            compact: s.window.compact,
            palette: self.palette.lock().unwrap().clone(),
            platform: std::env::consts::OS,
            detection: s.detection.mode,
            listen_notice: !s.detection.listen_notice_seen && s.detection.mode.listens(),
            audd_key: !s.recognition.audd.api_token.trim().is_empty(),
        }
    }

    fn save(&self) {
        if let Some(p) = &self.paths
            && let Err(e) = self.settings.lock().unwrap().save(&p.config_file)
        {
            log::warn!("couldn't save settings: {e}");
        }
    }
}

fn latency_for(input: AudioInput, s: &Settings) -> f64 {
    match input {
        // The mic hears the speakers, so there is nothing to compensate.
        AudioInput::Microphone => 0.0,
        AudioInput::System => s.sync.output_latency_ms as f64 / 1000.0,
    }
}

fn bluetooth_latency_for(input: AudioInput, s: &Settings) -> f64 {
    match input {
        AudioInput::Microphone => 0.0,
        AudioInput::System => s.sync.bluetooth_latency_ms as f64 / 1000.0,
    }
}

/// Start capture if the detection mode listens; otherwise no stream is
/// opened at all. On failure the engine still runs on an empty source and
/// the UI shows the problem.
fn start_capture(
    mode: DetectionMode,
    input: AudioInput,
) -> (Option<Capture>, Arc<dyn AudioSource>) {
    if !mode.listens() {
        log::info!("song detection: media session only; no audio capture");
        return (None, Arc::new(NoAudio));
    }
    match Capture::start_or_retry(input) {
        Ok(c) => {
            let s = c.source();
            (Some(c), s)
        }
        Err(e) => {
            log::error!("capture failed: {e}");
            let r = Ring::new(1.0);
            r.set_error(e);
            (None, Arc::new(r))
        }
    }
}

#[tauri::command]
fn current_state(state: State<'_, Arc<AppState>>) -> UiState {
    state.ui()
}

/// The no-lyrics screen asks for a fast loudness feed while it's showing.
#[tauri::command]
fn set_vibe(on: bool, state: State<'_, Arc<AppState>>) {
    state.vibe.send_replace(on);
}

/// Emit the loudness of the last ~70 ms at ~15 Hz, only while the window
/// asks for it and is visible. Off, it sleeps until asked again.
async fn level_feed(app: AppHandle, state: Arc<AppState>) {
    let mut on = state.vibe.subscribe();
    loop {
        if on.wait_for(|v| *v).await.is_err() {
            return;
        }
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(66));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while *on.borrow() {
            tick.tick().await;
            if !window(&app).is_some_and(|w| w.is_visible().unwrap_or(false)) {
                continue;
            }
            let src = state.capture.lock().unwrap().as_ref().map(|c| c.source());
            if let Some(level) = src.and_then(|s| s.latest(0.07)).map(|c| c.rms()) {
                let _ = app.emit("cadence://level", level);
            }
        }
    }
}

#[tauri::command]
async fn retry(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state
        .cmd
        .send(Command::Retry)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn nudge(delta_ms: i64, state: State<'_, Arc<AppState>>) -> Result<i64, String> {
    let total = {
        let mut s = state.settings.lock().unwrap();
        s.sync.nudge_ms = (s.sync.nudge_ms + delta_ms).clamp(-5000, 5000);
        s.sync.nudge_ms
    };
    state.save();
    state
        .cmd
        .send(Command::SetNudge(total))
        .await
        .map_err(|e| e.to_string())?;
    Ok(total)
}

#[tauri::command]
fn set_pinned(pinned: bool, app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    apply_pinned(&app, &state, pinned)
}

#[tauri::command]
fn set_compact(
    compact: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    apply_compact(&app, &state, compact)
}

#[tauri::command]
async fn set_input(
    input: AudioInput,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    apply_input(&app, state.inner().clone(), input).await
}

/// Change how songs are detected. `audd_token`, when given, replaces the
/// saved AudD key.
#[tauri::command]
async fn set_detection(
    mode: DetectionMode,
    audd_token: Option<String>,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    apply_detection(&app, state.inner().clone(), mode, audd_token).await
}

#[tauri::command]
fn dismiss_notice(app: AppHandle, state: State<'_, Arc<AppState>>) {
    state.settings.lock().unwrap().detection.listen_notice_seen = true;
    state.save();
    push(&app, &state);
}

#[tauri::command]
fn open_privacy_settings(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = if cfg!(target_os = "macos") {
        "x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture"
    } else if cfg!(target_os = "windows") {
        "ms-settings:privacy-microphone"
    } else {
        return Ok(());
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn apply_pinned(app: &AppHandle, state: &AppState, pinned: bool) -> Result<(), String> {
    if let Some(w) = window(app) {
        w.set_always_on_top(pinned).map_err(|e| e.to_string())?;
    }
    state.settings.lock().unwrap().window.always_on_top = pinned;
    state.save();
    if let Some(m) = state.menu.lock().unwrap().as_ref() {
        let _ = m.pin.set_checked(pinned);
    }
    push(app, state);
    Ok(())
}

fn apply_compact(app: &AppHandle, state: &AppState, compact: bool) -> Result<(), String> {
    if let Some(w) = window(app) {
        let (wd, ht) = if compact { COMPACT_SIZE } else { FULL_SIZE };
        let min = if compact {
            LogicalSize::new(300.0, 96.0)
        } else {
            LogicalSize::new(320.0, 360.0)
        };
        let _ = w.set_min_size(Some(min));
        w.set_size(LogicalSize::new(wd, ht))
            .map_err(|e| e.to_string())?;
    }
    state.settings.lock().unwrap().window.compact = compact;
    state.save();
    if let Some(m) = state.menu.lock().unwrap().as_ref() {
        let _ = m.compact.set_checked(compact);
    }
    push(app, state);
    Ok(())
}

async fn apply_input(
    app: &AppHandle,
    state: Arc<AppState>,
    input: AudioInput,
) -> Result<(), String> {
    state.settings.lock().unwrap().audio.input = input;
    state.save();
    restart_source(app, state).await
}

async fn apply_detection(
    app: &AppHandle,
    state: Arc<AppState>,
    mode: DetectionMode,
    audd_token: Option<String>,
) -> Result<(), String> {
    let chain = {
        let mut s = state.settings.lock().unwrap();
        if let Some(t) = audd_token {
            s.recognition.audd.api_token = t.trim().to_string();
        }
        if mode == DetectionMode::Audd && s.recognition.audd.api_token.is_empty() {
            return Err("Add your AudD API key first.".into());
        }
        s.detection.mode = mode;
        // A mode was chosen: the notice has done its job.
        s.detection.listen_notice_seen = true;
        cadence_providers::recognizers(&s)
    };
    state.save();
    log::info!("song detection set to {mode:?}");
    // Recognizers first: once they're gone the engine stops reading audio,
    // before the new source (or none) arrives.
    state
        .cmd
        .send(Command::SetRecognizers(chain))
        .await
        .map_err(|e| e.to_string())?;
    restart_source(app, state).await
}

/// Reopen capture for the current mode and input (or close it, when the mode
/// doesn't listen) and hand the result to the engine.
async fn restart_source(app: &AppHandle, state: Arc<AppState>) -> Result<(), String> {
    let (mode, input, latency, bluetooth) = {
        let s = state.settings.lock().unwrap();
        let input = s.audio.input;
        (
            s.detection.mode,
            input,
            latency_for(input, &s),
            bluetooth_latency_for(input, &s),
        )
    };
    // Stop the old stream before opening the new one.
    drop(state.capture.lock().unwrap().take());
    let (cap, src) = tauri::async_runtime::spawn_blocking(move || start_capture(mode, input))
        .await
        .map_err(|e| e.to_string())?;
    *state.capture.lock().unwrap() = cap;
    state
        .cmd
        .send(Command::SetSource(src, latency, bluetooth))
        .await
        .map_err(|e| e.to_string())?;
    if let Some(m) = state.menu.lock().unwrap().as_ref() {
        m.show_input(&state.settings.lock().unwrap());
    }
    push(app, &state);
    Ok(())
}

/// Show the window with the song-detection settings open.
fn open_settings(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    let _ = app.emit("cadence://open-settings", ());
}

fn push(app: &AppHandle, state: &AppState) {
    let _ = app.emit("cadence://state", state.ui());
}

/// Hide the window if it's showing, otherwise show and focus it.
///
/// From the tray, "showing" means visible and not minimised: clicking the
/// tray icon or its menu takes focus from the window, so focus can't be the
/// test there (it was, and the item could only ever show). From the global
/// shortcut, focus is untouched, so a visible window that is behind others is
/// brought forward instead, unless it's pinned on top and so already in view.
fn toggle_window(app: &AppHandle, from_tray: bool) {
    if let Some(w) = window(app) {
        let showing = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false);
        let in_front =
            from_tray || w.is_focused().unwrap_or(false) || w.is_always_on_top().unwrap_or(false);
        if showing && in_front {
            let _ = w.hide();
        } else {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}

fn build_tray(app: &AppHandle, state: &Arc<AppState>) -> tauri::Result<()> {
    let s = state.settings.lock().unwrap().clone();
    let show = MenuItem::with_id(
        app,
        "toggle",
        "Show or Hide Cadence",
        true,
        Some(TOGGLE_SHORTCUT),
    )?;
    let system = CheckMenuItem::with_id(
        app,
        "src-system",
        "Listen to This Computer",
        true,
        s.audio.input == AudioInput::System,
        None::<&str>,
    )?;
    let mic = CheckMenuItem::with_id(
        app,
        "src-mic",
        "Listen to Music Around Me",
        true,
        s.audio.input == AudioInput::Microphone,
        None::<&str>,
    )?;
    let pin = CheckMenuItem::with_id(
        app,
        "pin",
        "Keep on Top",
        true,
        s.window.always_on_top,
        None::<&str>,
    )?;
    let compact = CheckMenuItem::with_id(
        app,
        "compact",
        "Compact",
        true,
        s.window.compact,
        None::<&str>,
    )?;
    let detection = MenuItem::with_id(app, "detection", "Song Detection…", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Open Settings File…", true, None::<&str>)?;
    let logs = MenuItem::with_id(app, "logs", "Show Log File…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Cadence", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &show,
            &sep()?,
            &system,
            &mic,
            &sep()?,
            &pin,
            &compact,
            &sep()?,
            &detection,
            &settings,
            &logs,
            &quit,
        ],
    )?;
    let checks = TrayChecks {
        system,
        mic,
        pin,
        compact,
    };
    checks.show_input(&s);
    *state.menu.lock().unwrap() = Some(checks);

    let st = state.clone();
    TrayIconBuilder::with_id("main")
        .icon(tray_icon(app))
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Cadence")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(move |app, e| {
            let st = st.clone();
            match e.id().as_ref() {
                "toggle" => toggle_window(app, true),
                "detection" => open_settings(app),
                "src-system" | "src-mic" => {
                    let input = if e.id().as_ref() == "src-mic" {
                        AudioInput::Microphone
                    } else {
                        AudioInput::System
                    };
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = apply_input(&app, st, input).await {
                            log::warn!("switching input failed: {e}");
                        }
                    });
                }
                "pin" => {
                    let now = !st.settings.lock().unwrap().window.always_on_top;
                    let _ = apply_pinned(app, &st, now);
                }
                "compact" => {
                    let now = !st.settings.lock().unwrap().window.compact;
                    let _ = apply_compact(app, &st, now);
                }
                "settings" => {
                    if let Some(p) = &st.paths {
                        if !p.config_file.exists() {
                            st.save();
                        }
                        use tauri_plugin_opener::OpenerExt;
                        let _ = app
                            .opener()
                            .open_path(p.config_file.to_string_lossy(), None::<&str>);
                    }
                }
                "logs" => {
                    if let Some(f) = log_file() {
                        use tauri_plugin_opener::OpenerExt;
                        let _ = app.opener().reveal_item_in_dir(&f);
                    }
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
                && !cfg!(target_os = "macos")
            {
                toggle_window(tray.app_handle(), true);
            }
        })
        .build(app)?;
    Ok(())
}

/// Log to `cadence.log` next to the lyrics cache, so a problem can be
/// diagnosed from a release build with no console. The previous run (or the
/// first half of a long one) is kept as `cadence.old.log`; together they stay
/// under ~4 MB.
fn init_logging() {
    let mut b = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    if let Some(f) = log_file()
        && std::fs::create_dir_all(f.parent().unwrap()).is_ok()
        && let Ok(w) = RotatingLog::open(f)
    {
        b.target(env_logger::Target::Pipe(Box::new(w)));
    }
    let _ = b.try_init();
}

fn log_file() -> Option<std::path::PathBuf> {
    Paths::system()?
        .cache_dir
        .parent()
        .map(|d| d.join("cadence.log"))
}

struct RotatingLog {
    path: std::path::PathBuf,
    file: std::fs::File,
    written: u64,
}

impl RotatingLog {
    const LIMIT: u64 = 2 * 1024 * 1024;

    fn open(path: std::path::PathBuf) -> std::io::Result<Self> {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
        Ok(RotatingLog {
            file: std::fs::File::create(&path)?,
            path,
            written: 0,
        })
    }
}

impl std::io::Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written >= Self::LIMIT
            && let Ok(fresh) = RotatingLog::open(self.path.clone())
        {
            *self = fresh;
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// A monochrome glyph for the macOS menu bar; the full-colour icon elsewhere,
/// where tray icons sit on both light and dark taskbars.
fn tray_icon(app: &AppHandle) -> tauri::image::Image<'static> {
    if cfg!(target_os = "macos")
        && let Ok(i) = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
    {
        return i.to_owned();
    }
    app.default_window_icon()
        .cloned()
        .expect("app icon")
        .to_owned()
}

pub fn run() {
    init_logging();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = window(app) {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _sc: &Shortcut, e| {
                    if e.state() == ShortcutState::Pressed {
                        toggle_window(app, false);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let paths = Paths::system();
            // The lyrics cache only exists if an earlier version ran here.
            let settings = paths
                .as_ref()
                .map(|p| Settings::load(&p.config_file))
                .unwrap_or_default();
            let cache = paths
                .as_ref()
                .map(|p| LyricsCache::new(p.cache_dir.clone()));

            let (capture, source) = start_capture(settings.detection.mode, settings.audio.input);
            let cfg = EngineConfig {
                lead: settings.sync.lead_ms as f64 / 1000.0,
                output_latency: latency_for(settings.audio.input, &settings),
                bluetooth_latency: bluetooth_latency_for(settings.audio.input, &settings),
                nudge: settings.sync.nudge_ms as f64 / 1000.0,
                recheck_every: settings.sync.recheck_secs.max(10) as f64,
                ..EngineConfig::default()
            };
            let engine = Engine::new(
                cfg,
                source,
                cadence_providers::recognizers(&settings),
                LyricsService {
                    chain: cadence_providers::lyrics(&settings),
                    cache,
                },
            );
            let (cmd_tx, cmd_rx) = mpsc::channel(16);
            let (snap_tx, snap_rx) = watch::channel(engine.snapshot(std::time::Instant::now()));
            tauri::async_runtime::spawn(engine.run(cmd_rx, snap_tx));

            let state = Arc::new(AppState {
                cmd: cmd_tx,
                capture: Mutex::new(capture),
                settings: Mutex::new(settings.clone()),
                paths,
                latest: snap_rx.clone(),
                palette: Mutex::new(None),
                menu: Mutex::new(None),
                vibe: watch::channel(false).0,
            });
            app.manage(state.clone());
            tauri::async_runtime::spawn(level_feed(app.handle().clone(), state.clone()));

            // The OS now-playing title, as a hint that the song changed.
            let hint_tx = state.cmd.clone();
            let stop = cadence_nowplaying::watch(move |np| {
                let hint = np.map(|n| MediaHint {
                    title: n.title,
                    artist: n.artist,
                    album: n.album,
                    duration: n.duration,
                    position: n.position,
                    playing: n.playing,
                    at: n.at,
                });
                let _ = hint_tx.blocking_send(Command::NowPlaying(hint));
            });
            app.manage(NowPlayingWatch(Mutex::new(Some(stop))));

            // Forward engine snapshots to the window, and fetch cover colours per song.
            let handle = app.handle().clone();
            let st = state.clone();
            let mut rx = snap_rx;
            tauri::async_runtime::spawn(async move {
                let mut cover: Option<String> = None;
                let http = reqwest::Client::new();
                while rx.changed().await.is_ok() {
                    let url = rx
                        .borrow_and_update()
                        .track
                        .as_ref()
                        .and_then(|t| t.cover_url.clone());
                    if url != cover {
                        cover = url.clone();
                        *st.palette.lock().unwrap() = None;
                        if let Some(u) = url {
                            let (h2, st2, http) = (handle.clone(), st.clone(), http.clone());
                            tauri::async_runtime::spawn(async move {
                                if let Some(p) = palette::from_url(&http, &u).await {
                                    let still = st2
                                        .latest
                                        .borrow()
                                        .track
                                        .as_ref()
                                        .and_then(|t| t.cover_url.clone())
                                        == Some(u);
                                    if still {
                                        *st2.palette.lock().unwrap() = Some(p);
                                        push(&h2, &st2);
                                    }
                                }
                            });
                        }
                    }
                    push(&handle, &st);
                }
            });

            build_tray(app.handle(), &state)?;
            if let Ok(sc) = TOGGLE_SHORTCUT.parse::<Shortcut>()
                && let Err(e) = app.global_shortcut().register(sc)
            {
                log::warn!("couldn't register {TOGGLE_SHORTCUT}: {e}");
            }
            if settings.window.always_on_top {
                let _ = apply_pinned(app.handle(), &state, true);
            }
            if settings.window.compact {
                let _ = apply_compact(app.handle(), &state, true);
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the window hides it; Quit lives in the tray menu.
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            current_state,
            retry,
            nudge,
            set_pinned,
            set_compact,
            set_input,
            set_vibe,
            set_detection,
            dismiss_notice,
            open_privacy_settings
        ])
        .run(tauri::generate_context!())
        .expect("error while running Cadence");
}
