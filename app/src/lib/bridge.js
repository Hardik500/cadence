// Talks to the Rust side. Outside Tauri (plain `npm run dev` in a browser)
// it runs a preview harness so the window can be designed and screenshotted
// without audio: pick a state with ?preview=synced|listening|identifying|
// notfound|plain|nolyrics|paused|compact|problem
// (add &compact=1, &paused or &instrumental to combine; &settings opens the
// detection sheet, &notice shows the first-run listening notice,
// &detection=media-session|audd,
// &platform=macos).

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function invoke(cmd, args) {
  if (inTauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke(cmd, args);
  }
  return preview.invoke(cmd, args);
}

export async function onState(cb) {
  if (inTauri) {
    const { listen } = await import("@tauri-apps/api/event");
    const un = await listen("cadence://state", (e) => cb(e.payload));
    cb(await invoke("current_state"));
    return un;
  }
  return preview.start(cb);
}

// The tray's "Song Detection…" asks the window to open its settings sheet.
export async function onOpenSettings(cb) {
  if (inTauri) {
    const { listen } = await import("@tauri-apps/api/event");
    return listen("cadence://open-settings", () => cb());
  }
  if (new URLSearchParams(location.search).has("settings")) setTimeout(cb, 0);
  return () => {};
}

// Fast loudness feed (~15 Hz) for the no-lyrics screen. Only flows after
// invoke("set_vibe", { on: true }).
export async function onLevel(cb) {
  if (inTauri) {
    const { listen } = await import("@tauri-apps/api/event");
    return listen("cadence://level", (e) => cb(e.payload));
  }
  return preview.onLevel(cb);
}

export async function windowAction(action) {
  if (!inTauri) return;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const w = getCurrentWindow();
  if (action === "minimize") await w.minimize();
  if (action === "close") await w.close();
  if (action === "drag") await w.startDragging();
}

export const isPreview = !inTauri;

// ---- preview harness (browser only) ----
const LRC = [
  [8.2, "Streetlights hum a borrowed tune"],
  [12.6, "I keep the window open"],
  [17.1, "Counting cars like falling stars"],
  [21.5, "Every one a promise broken"],
  [26.0, "Hold the quiet, hold it close"],
  [30.4, "Till the morning finds us"],
  [34.9, ""],
  [44.0, "Paper lanterns, paper ghosts"],
  [48.4, "Drifting where the river winds us"],
  [52.8, "Oh, the quiet hours"],
  [57.2, "Oh, the quiet hours"],
];

const preview = {
  invoke(cmd, args) {
    if (cmd === "nudge") {
      this.nudge = (this.nudge || 0) + args.deltaMs;
      this.emit();
      return Promise.resolve(this.nudge);
    }
    if (cmd === "set_pinned") (this.pinned = args.pinned), this.emit();
    if (cmd === "set_compact") (this.compact = args.compact), this.emit();
    if (cmd === "set_vibe") this.vibe = args.on;
    if (cmd === "dismiss_notice") (this.notice = false), this.emit();
    if (cmd === "set_detection") {
      if (args.mode === "audd" && !args.auddToken && !this.auddKey) return Promise.reject("Add your AudD API key first.");
      this.detection = args.mode;
      this.auddKey = this.auddKey || !!args.auddToken;
      this.notice = false;
      this.emit();
    }
    return Promise.resolve();
  },
  start(cb) {
    const q = new URLSearchParams(location.search);
    this.mode = q.get("preview") || "synced";
    this.forceCompact = q.get("compact") === "1";
    this.at = Number(q.get("at") || 20);
    this.compact = this.mode === "compact" || this.forceCompact;
    this.detection = q.get("detection") || "auto";
    this.notice = q.has("notice");
    this.cb = cb;
    this.emit();
    return () => {};
  },
  // A fake beat: a kick every ~0.47 s (128 bpm) over a quieter bed.
  onLevel(cb) {
    const t0 = performance.now();
    const id = setInterval(() => {
      if (!this.vibe) return;
      const t = (performance.now() - t0) / 1000;
      const kick = Math.exp(-((t % 0.469) * 9));
      cb(0.02 + 0.08 * kick + 0.01 * Math.random());
    }, 66);
    return () => clearInterval(id);
  },
  emit() {
    const q = new URLSearchParams(location.search);
    const m = this.mode;
    const synced = ["synced", "paused", "compact", "problem"].includes(m);
    const still = m === "paused" || new URLSearchParams(location.search).has("paused");
    const track = synced || m === "plain" || m === "nolyrics"
      ? { title: "The Quiet Hours of a Very Long Evening", artist: "Paper Lanterns", album: "Night Bus", coverUrl: null }
      : null;
    const lyrics = synced
      ? { synced: LRC.map(([time, text]) => ({ time, text })), plain: null, instrumental: false, source: "preview" }
      : m === "plain"
        ? { synced: [], plain: LRC.map((l) => l[1]).filter(Boolean).join("\n"), instrumental: false, source: "preview" }
        : m === "nolyrics"
          ? { synced: [], plain: null, instrumental: new URLSearchParams(location.search).has("instrumental"), source: "preview" }
          : null;
    this.cb({
      phase: still ? "paused" : { nolyrics: "synced", synced: "synced", compact: "synced", problem: "synced", plain: "synced", paused: "paused", listening: "listening", identifying: "identifying", notfound: "notFound" }[m],
      track,
      lyrics,
      lyricsLoading: false,
      position: track ? this.at : null,
      rate: still ? 0 : 1,
      level: m === "listening" ? 0 : 0.2,
      nudgeMs: this.nudge || 0,
      problem: m === "problem" ? "Can't reach the recognition service. Check your connection." : null,
      contentRev: 1,
      input: "system",
      pinned: !!this.pinned,
      compact: !!this.compact,
      palette: { colors: ["#e0566f", "#7d3a8c", "#f0a35e"], light: false },
      platform: q.get("platform") || (navigator.userAgent.includes("Mac") ? "macos" : "windows"),
      detection: this.detection,
      listenNotice: !!this.notice,
      auddKey: !!this.auddKey,
    });
  },
};
