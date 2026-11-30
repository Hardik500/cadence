//! User settings, stored as TOML in the OS config directory.
//!
//! Nothing here is hardcoded to the personal build: provider order, endpoints
//! and keys are all settings, so a public build can point the same code at a
//! key-holding relay or a licensed provider by changing defaults.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Format version, for migrating values that were saved as old defaults.
    /// A file without it is from 0.1.0, hence the field-level default of 0.
    #[serde(default)]
    pub version: u32,
    pub detection: DetectionSettings,
    pub audio: AudioSettings,
    pub recognition: RecognitionSettings,
    pub lyrics: LyricsSettings,
    pub sync: SyncSettings,
    pub window: WindowSettings,
}

/// How Cadence finds out what is playing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DetectionMode {
    /// Only what the OS media session reports. No audio is captured and no
    /// recognition service is called.
    #[default]
    MediaSession,
    /// Also listen, and identify songs with Shazam (SongRec's unofficial
    /// API), then AudD if it is enabled with a key.
    Shazam,
    /// Also listen, and identify songs with AudD using the user's own key.
    Audd,
}

impl DetectionMode {
    /// True when this mode captures audio and sends it for recognition.
    pub fn listens(self) -> bool {
        self != DetectionMode::MediaSession
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectionSettings {
    pub mode: DetectionMode,
    /// Show the one-time "listening is now opt-in" notice. Set for people
    /// upgrading from a version that listened by default.
    pub opt_in_notice: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioInput {
    /// What this computer is playing (loopback).
    System,
    /// Music in the room.
    Microphone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub input: AudioInput,
    /// Device name; empty means the system default.
    pub device: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecognitionSettings {
    /// Recognizer ids in the order they are tried. Unknown or disabled ids are skipped.
    pub order: Vec<String>,
    /// Also try the next recognizer when one answers "no match".
    pub fallback_on_no_match: bool,
    pub shazam: ShazamSettings,
    pub audd: AuddSettings,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShazamSettings {
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuddSettings {
    /// Off by default: AudD is a paid backup.
    pub enabled: bool,
    pub api_token: String,
    /// AudD's API, or a relay that speaks the same protocol and holds the key.
    pub endpoint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsSettings {
    pub order: Vec<String>,
    pub lrclib_endpoint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSettings {
    /// Light each line this much before it is sung; reading lags hearing.
    pub lead_ms: i64,
    /// Time from capture to your ears. Loopback hears audio before the speakers do.
    pub output_latency_ms: i64,
    /// The same, used instead when the output device is Bluetooth.
    pub bluetooth_latency_ms: i64,
    /// Your manual correction, changed with [ and ].
    pub nudge_ms: i64,
    /// How often to re-check position while synced.
    pub recheck_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct WindowSettings {
    pub always_on_top: bool,
    pub compact: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            input: AudioInput::System,
            device: String::new(),
        }
    }
}

impl Default for RecognitionSettings {
    fn default() -> Self {
        RecognitionSettings {
            order: vec!["shazam".into(), "audd".into()],
            fallback_on_no_match: false,
            shazam: ShazamSettings::default(),
            audd: AuddSettings::default(),
        }
    }
}

impl Default for ShazamSettings {
    fn default() -> Self {
        ShazamSettings { enabled: true }
    }
}

impl Default for AuddSettings {
    fn default() -> Self {
        AuddSettings {
            enabled: false,
            api_token: String::new(),
            endpoint: "https://api.audd.io/".into(),
        }
    }
}

impl Default for LyricsSettings {
    fn default() -> Self {
        LyricsSettings {
            order: vec!["lrclib".into()],
            lrclib_endpoint: "https://lrclib.net".into(),
        }
    }
}

impl Default for SyncSettings {
    fn default() -> Self {
        SyncSettings {
            lead_ms: 150,
            output_latency_ms: 30,
            bluetooth_latency_ms: 200,
            nudge_ms: 0,
            recheck_secs: 10,
        }
    }
}

const CURRENT_VERSION: u32 = 4;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: CURRENT_VERSION,
            detection: DetectionSettings::default(),
            audio: AudioSettings::default(),
            recognition: RecognitionSettings::default(),
            lyrics: LyricsSettings::default(),
            sync: SyncSettings::default(),
            window: WindowSettings::default(),
        }
    }
}

/// Where Cadence keeps its files.
pub struct Paths {
    pub config_file: PathBuf,
    pub cache_dir: PathBuf,
}

impl Paths {
    pub fn system() -> Option<Self> {
        let d = directories::ProjectDirs::from("app", "Cadence", "Cadence")?;
        Some(Paths {
            config_file: d.config_dir().join("settings.toml"),
            cache_dir: d.cache_dir().join("lyrics"),
        })
    }
}

impl Settings {
    /// Missing or unreadable files give defaults; unknown keys are ignored so
    /// older and newer versions can share a file.
    pub fn load(path: &std::path::Path) -> Settings {
        match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str::<Settings>(&s) {
                Ok(mut v) => {
                    v.migrate();
                    v
                }
                Err(e) => {
                    log::warn!("ignoring unreadable settings {}: {e}", path.display());
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    /// Files written by older versions hold the old defaults verbatim; move
    /// those to the new defaults, leaving values the user chose alone.
    fn migrate(&mut self) {
        if self.version < 2 && self.sync.recheck_secs == 45 {
            // 0.1.0 re-checked every 45 s, too slow to notice a new song.
            self.sync.recheck_secs = 20;
        }
        if self.version < 3 && self.sync.recheck_secs == 20 {
            // 0.1.1–0.1.3 re-checked every 20 s; audio-only switching needs 10.
            self.sync.recheck_secs = 10;
        }
        if self.version < 4 {
            // Up to 0.1.8 Cadence always listened. Listening is opt-in now:
            // start these users on the media session and tell them once.
            self.detection.mode = DetectionMode::MediaSession;
            self.detection.opt_in_notice = true;
        }
        self.version = CURRENT_VERSION;
    }

    /// Like [`Settings::load`], but someone who used an older version without
    /// ever writing a settings file (`used_before`: its cache exists) also gets
    /// the opt-in notice. A fresh install gets the defaults and no notice.
    pub fn load_at_startup(path: &std::path::Path, used_before: bool) -> Settings {
        let mut s = Settings::load(path);
        if !path.exists() && used_before {
            s.detection.opt_in_notice = true;
        }
        s
    }

    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let s = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, s)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_personal_and_free() {
        let s = Settings::default();
        assert!(s.recognition.shazam.enabled);
        assert!(!s.recognition.audd.enabled, "AudD must be off by default");
        assert_eq!(s.lyrics.order, ["lrclib"]);
    }

    #[test]
    fn new_installs_only_read_the_media_session() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings::load_at_startup(&dir.path().join("settings.toml"), false);
        assert_eq!(s.detection.mode, DetectionMode::MediaSession);
        assert!(!s.detection.mode.listens());
        assert!(!s.detection.opt_in_notice, "nothing changed for a new user");
    }

    #[test]
    fn upgrading_users_stop_listening_and_get_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.toml");
        // A 0.1.8 file: version 3, no [detection] section.
        std::fs::write(&p, "version = 3\n[sync]\nnudge_ms = 100\n").unwrap();
        let mut s = Settings::load_at_startup(&p, true);
        assert_eq!(s.detection.mode, DetectionMode::MediaSession);
        assert!(s.detection.opt_in_notice);
        assert_eq!(s.sync.nudge_ms, 100);
        // Dismissing it and choosing to listen sticks.
        s.detection.opt_in_notice = false;
        s.detection.mode = DetectionMode::Shazam;
        s.save(&p).unwrap();
        let s = Settings::load_at_startup(&p, true);
        assert_eq!(s.detection.mode, DetectionMode::Shazam);
        assert!(!s.detection.opt_in_notice);
    }

    #[test]
    fn users_without_a_settings_file_also_get_the_notice() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings::load_at_startup(&dir.path().join("settings.toml"), true);
        assert_eq!(s.detection.mode, DetectionMode::MediaSession);
        assert!(s.detection.opt_in_notice);
    }

    #[test]
    fn modes_are_stored_as_readable_words() {
        let mut s = Settings::default();
        s.detection.mode = DetectionMode::MediaSession;
        assert!(
            toml::to_string(&s)
                .unwrap()
                .contains("mode = \"media-session\"")
        );
        let s: Settings = toml::from_str("version = 4\n[detection]\nmode = \"audd\"").unwrap();
        assert_eq!(s.detection.mode, DetectionMode::Audd);
    }

    #[test]
    fn partial_files_fill_in_defaults() {
        let s: Settings = toml::from_str("[sync]\nnudge_ms = -100\n[future]\nx = 1").unwrap();
        assert_eq!(s.sync.nudge_ms, -100);
        assert_eq!(s.sync.lead_ms, 150);
    }

    #[test]
    fn old_files_move_to_new_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.toml");
        std::fs::write(&p, "[sync]\nrecheck_secs = 45\nnudge_ms = 100\n").unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.sync.recheck_secs, 10);
        assert_eq!(s.sync.nudge_ms, 100);
        assert_eq!(s.sync.bluetooth_latency_ms, 200);
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a/settings.toml");
        let mut s = Settings::default();
        s.recognition.audd.enabled = true;
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
    }
}
