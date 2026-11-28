// Draws the demo video. render(t) is a pure function of the timeline time t
// (seconds), except for one-off moments (state pushes, clicks) that fire as
// t passes them. Timings are shared with the soundtrack in timeline.json.
import TL from "./timeline.json";

const S = TL.scenes;
const BEAT = 60 / TL.bpm;

// ---------- content (all songs and lyrics are made up for the demo) ----------
const SONGS = {
  lanterns: {
    track: { title: "The Quiet Hours of a Very Long Evening", artist: "Paper Lanterns", album: "Night Bus", coverUrl: null },
    palette: ["#e0566f", "#7d3a8c", "#f0a35e"],
    lrc: [
      [8.0, "Streetlights hum a borrowed tune"],
      [12.0, "I keep the window open"],
      [16.0, "Counting cars like falling stars"],
      [20.0, "Every one a promise broken"],
      [24.0, "Hold the quiet, hold it close"],
      [28.0, "Till the morning finds us"],
      [32.0, ""],
      [40.0, "Paper lanterns, paper ghosts"],
    ],
  },
  glasshouse: {
    track: { title: "Glasshouse Weather", artist: "The Small Hours", album: "Tin Roof", coverUrl: null },
    palette: ["#3f86f0", "#23307f", "#35d2c0"],
    lrc: [
      [1.0, "Rain on the glasshouse roof"],
      [3.0, "Every drop a little drum"],
      [5.0, "We were singing out of tune"],
      [7.0, "Waiting on the summer sun"],
      [9.0, "Turn it up and let it shake"],
      [11.0, "Let the whole street hear us"],
    ],
  },
};

// ---------- layouts ----------
const LAYOUTS = {
  wide: {
    W: 1280, H: 720,
    full: { x: 760, y: 40, w: 440, h: 640 },
    compact: { x: 744, y: 138, w: 460, h: 132 },
    editor: { x: 560, y: 118, w: 660, h: 540 },
    caption: { x: 96, y: 0, w: 560, h: 720 },
    hook: 108, cap: 66, sub: 23,
    chips: [[640, 96], [1150, 200], [650, 520], [1120, 600]],
  },
  tall: {
    W: 720, H: 1280,
    full: { x: 140, y: 560, w: 440, h: 640 },
    compact: { x: 130, y: 640, w: 460, h: 132 },
    editor: { x: 40, y: 580, w: 640, h: 600 },
    caption: { x: 64, y: 150, w: 600, h: 340 },
    hook: 96, cap: 70, sub: 25,
    chips: [[70, 520], [470, 640], [80, 1010], [440, 1150]],
  },
};
const layout = new URLSearchParams(location.search).get("layout") === "tall" ? "tall" : "wide";
const L = LAYOUTS[layout];
document.documentElement.style.cssText += `;--hook-size:${L.hook}px;--cap-size:${L.cap}px;--sub-size:${L.sub}px`;
Object.assign(document.body.style, { width: `${L.W}px`, height: `${L.H}px` });

// ---------- helpers ----------
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const seg = (t, a, b) => clamp((t - a) / (b - a));
const ease = (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);
const out = (x) => 1 - Math.pow(1 - x, 3);
// A springy 0 -> 1 with a little overshoot, d seconds after it starts.
const spring = (d) => (d <= 0 ? 0 : 1 - Math.exp(-d * 9) * Math.cos(d * 13));
const lerp = (a, b, k) => a + (b - a) * k;
const $ = (id) => document.getElementById(id);
const style = (el, o) => Object.assign(typeof el === "string" ? $(el).style : el.style, o);
const rect = (el, r) => style(el, { left: `${r.x}px`, top: `${r.y}px`, width: `${r.w}px`, height: `${r.h}px` });

// ---------- kinetic text ----------
// "Off by a beat?|*Nudge it." -> lines split on |, *word is the accent word.
function kinetic(el, text) {
  el.innerHTML = text
    .split("|")
    .map((line) => line.split(" ").map((w) => `<span class="w${w.startsWith("*") ? " acc" : ""}">${w.replace("*", "")}</span>`).join(" "))
    .join("<br>");
  return [...el.querySelectorAll(".w")];
}
function animateWords(words, t, t0, t1, stagger = 0.07) {
  words.forEach((w, i) => {
    const p = spring(t - t0 - i * stagger);
    const q = ease(seg(t, t1 - 0.35 + i * 0.03, t1 + i * 0.03));
    style(w, {
      opacity: clamp(p * 1.4) * (1 - q),
      transform: `translateY(${(1 - p) * 0.5}em) scale(${0.82 + 0.18 * p})`,
      filter: `blur(${Math.max(0, (1 - p) * 8) + q * 6}px)`,
    });
  });
}

// ---------- static setup ----------
function paintSet(el, colors) {
  const [a, b, c] = [...el.children];
  const soft = (hex) => `radial-gradient(closest-side, ${hex} 0%, ${hex}b0 35%, ${hex}00 100%)`;
  Object.assign(a.style, { background: soft(colors[0]), width: "75%", height: "90%", left: "-5%", top: "-5%" });
  Object.assign(b.style, { background: soft(colors[1]), width: "80%", height: "95%", right: "-8%", bottom: "-10%" });
  Object.assign(c.style, { background: soft(colors[2]), width: "50%", height: "60%", left: "30%", top: "28%", opacity: 0.45 });
}
paintSet($("bgA"), SONGS.lanterns.palette);
paintSet($("bgB"), SONGS.glasshouse.palette);

rect("editor", L.editor);
{
  const widths = [62, 88, 74, 0, 91, 83, 70, 95, 40, 0, 86, 77, 92, 58, 0, 80, 90, 66, 84, 50, 0, 72, 88, 61, 0, 79, 85];
  $("editorBody").innerHTML = widths
    .map((w, i) => (w ? `<div class="ln" style="width:${w}%;background:rgba(255,255,255,${i === 0 ? 0.32 : 0.09})"></div>` : `<div class="ln"></div>`))
    .join("");
}

const hookA = kinetic($("hookA").firstElementChild, "You know the *tune.");
const hookB = kinetic($("hookB").firstElementChild, "But not the *words?");
const WORDS = "words?";

rect("captions", L.caption);
$("captions").innerHTML = TL.captions.map((_, i) => `<div class="cap" id="cap${i}"><h1></h1><p></p></div>`).join("");
const caps = TL.captions.map(([a, b, h, p], i) => {
  const el = $(`cap${i}`);
  el.querySelector("p").innerHTML = p;
  return { a, b, el, words: kinetic(el.querySelector("h1"), h), sub: el.querySelector("p") };
});
if (layout === "tall") for (const c of caps) c.el.style.textAlign = "left";

const ICONS = {
  Spotify: '<circle cx="12" cy="12" r="9"/><path d="M7.5 9.5c3-1 6.5-.7 9 .8M8 12.6c2.5-.7 5.3-.4 7.4.8M8.6 15.4c2-.5 4-.3 5.7.6"/>',
  YouTube: '<rect x="3" y="6" width="18" height="12" rx="4"/><path d="M10.5 9.5v5l4-2.5z"/>',
  "Local files": '<path d="M9 18V6l10-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="16.5" cy="16" r="2.5"/>',
  "The room": '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>',
};
$("chips").innerHTML = TL.chips.map(([, label], i) => `<div class="src" id="chip${i}"><svg viewBox="0 0 24 24">${ICONS[label]}</svg>${label}</div>`).join("");
TL.chips.forEach((_, i) => style(`chip${i}`, { left: `${L.chips[i][0]}px`, top: `${L.chips[i][1]}px` }));

// ---------- the app window's state ----------
const app = () => $("app").contentWindow;
const appDoc = () => $("app").contentDocument;
let song = null; // { key, t0, pos0 }
const ui = { pinned: false, compact: false, nudgeMs: 0, phase: "listening", level: 0, rev: 1 };

const position = (t) => (song ? song.pos0 + (t - song.t0) + ui.nudgeMs / 1000 : null);

function push(t) {
  const s = song && SONGS[song.key];
  app().cadence.push({
    phase: ui.phase,
    track: s ? s.track : null,
    lyrics: s ? { synced: s.lrc.map(([time, text]) => ({ time, text })), plain: null, instrumental: false, source: "demo" } : null,
    lyricsLoading: false,
    position: position(t),
    rate: s ? 1 : 0,
    level: ui.level,
    nudgeMs: ui.nudgeMs,
    problem: null,
    contentRev: ui.rev,
    input: "system",
    pinned: ui.pinned,
    compact: ui.compact,
    palette: { colors: (s ?? SONGS.lanterns).palette, light: false },
    platform: "windows",
  });
}

let now = 0;
window.stage = {
  onInvoke(cmd, args) {
    if (cmd === "nudge") ui.nudgeMs += args.deltaMs;
    if (cmd === "set_pinned") ui.pinned = args.pinned;
    if (cmd === "set_compact") ui.compact = args.compact;
    push(now);
    return cmd === "nudge" ? ui.nudgeMs : undefined;
  },
};

const clicks = [
  { at: S.nudge[0], sel: 'button[aria-label="Lyrics earlier"]' },
  { at: S.nudge[1], sel: 'button[aria-label="Lyrics earlier"]' },
  { at: S.pin, sel: 'button[aria-label="Keep on top"]' },
  { at: S.compact, sel: 'button[aria-label="Compact"]' },
  { at: S.expand, sel: 'button[aria-label="Full window"]' },
];
const events = [
  [0, (t) => push(t)],
  [S.identify, (t) => ((ui.phase = "identifying"), push(t))],
  [S.play1, (t) => ((song = { key: "lanterns", t0: t, pos0: S.play1Pos }), (ui.phase = "synced"), (ui.level = 0.2), ui.rev++, push(t))],
  [S.switchSong, (t) => ((song = { key: "glasshouse", t0: t, pos0: S.play2Pos }), (ui.nudgeMs = 0), ui.rev++, push(t))],
  ...clicks.map((c) => [c.at, () => appDoc().querySelector(c.sel)?.click()]),
].sort((a, b) => a[0] - b[0]);
let fired = 0;
let lastLevelPush = -1;

// ---------- cursor ----------
const target = (sel) => () => {
  const el = appDoc().querySelector(sel);
  if (!el) return null;
  const r = el.getBoundingClientRect();
  const w = $("win").getBoundingClientRect();
  return [w.left + r.left + r.width / 2, w.top + r.top + r.height / 2];
};
const off = (dx, dy) => () => [L.full.x + L.full.w + dx, L.full.y + L.full.h + dy];
const MOVES = [
  [S.cursorIn - 0.2, S.nudge[0] - 0.15, target('button[aria-label="Lyrics earlier"]')],
  [S.pin - 0.8, S.pin - 0.1, target('button[aria-label="Keep on top"]')],
  [S.compact - 0.7, S.compact - 0.1, target('button[aria-label="Compact"]')],
  [S.leave1, S.leave1 + 0.9, () => [L.editor.x + L.editor.w * 0.6, L.editor.y + L.editor.h * 0.6]],
  [S.expand - 0.9, S.expand - 0.1, target('button[aria-label="Full window"]')],
  [S.leave2, S.leave2 + 0.8, off(30, -40)],
];
const lastPos = MOVES.map(() => null);
function cursorAt(t) {
  let p = off(40, 40)();
  MOVES.forEach(([a, b, to], i) => {
    if (t < a) return;
    const dest = (t <= b ? to() : null) ?? lastPos[i] ?? p;
    if (t <= b) lastPos[i] = dest;
    const k = ease(seg(t, a, b));
    p = [lerp(p[0], dest[0], k), lerp(p[1], dest[1], k)];
  });
  return p;
}

// Light-leak style flashes on the big cuts: [time, colour].
const FLASHES = [[4.0, "#ff8a7a"], [S.switchSong, "#5fb2ff"], [S.outroIn[0], "#ff9ad0"]];

// ---------- render ----------
let hovering = false;

function render(t) {
  now = t;
  while (fired < events.length && events[fired][0] <= t) events[fired++][1](t);

  if (ui.phase !== "synced" && t >= S.winIn[0] && t - lastLevelPush >= 0.1) {
    lastLevelPush = t;
    ui.level = 0.04 + 0.07 * Math.abs(Math.sin(t * 5.3) * Math.cos(t * 2.1));
    push(t);
  }

  // Background, breathing with the kick drum once the beat drops.
  const drums = t >= TL.music.dropAt && t < TL.music.finalChord + 0.5 && !(t >= TL.music.breakdown[0] && t < TL.music.breakdown[1]);
  const pulse = drums ? Math.exp(-((t - TL.music.dropAt) % BEAT) / 0.13) : 0;
  const k = ease(seg(t, S.switchSong - 0.2, S.switchSong + 1.2));
  const drift = (i) => `translate(${Math.sin(t / (7 + i)) * 4}%, ${Math.cos(t / (9 + i)) * 4}%) scale(${1 + 0.05 * Math.sin(t / 6 + i)})`;
  for (const id of ["bgA", "bgB"]) [...$(id).children].forEach((el, i) => (el.style.transform = drift(i)));
  const hookDim = 1 - 0.65 * (1 - ease(seg(t, 3.3, 4.0)));
  const bgLevel = (0.5 - 0.12 * ease(seg(t, S.winIn[0], S.winIn[1])) + pulse * 0.035) * hookDim;
  style("bgA", { opacity: bgLevel * (1 - k) });
  style("bgB", { opacity: bgLevel * k });
  const pal = k < 0.5 ? SONGS.lanterns.palette : SONGS.glasshouse.palette;
  document.documentElement.style.setProperty("--c1", pal[0]);
  document.documentElement.style.setProperty("--c3", pal[2]);

  // Hook: two kinetic lines; "words?" is scrambled until it glitches into place.
  animateWords(hookA, t, S.hookA[0], S.hookA[1], 0.25);
  animateWords(hookB, t, S.hookB[0], S.hookB[1], 0.25);
  const acc = hookB[hookB.length - 1];
  const glitchAt = 2.6;
  if (t < glitchAt) {
    const f = Math.floor(t * 18);
    acc.textContent = [...WORDS].map((c, i) => (c === "?" ? c : "#%&@*$!?"[(f * 7 + i * 13) % 8])).join("");
  } else acc.textContent = WORDS;
  const g = seg(t, glitchAt, glitchAt + 0.3);
  const jit = g > 0 && g < 1 ? Math.sin(t * 157) * 6 : 0;
  $("hookB").style.textShadow = jit ? `${jit}px 0 rgba(255,60,120,.7), ${-jit}px 0 rgba(60,200,255,.7)` : "none";

  // Logo
  const lp = spring(t - S.logo[0] - 0.05);
  const lo = ease(seg(t, S.logo[1] - 0.45, S.logo[1]));
  style("logo", { opacity: clamp(lp * 1.5) * (1 - lo), transform: `scale(${0.86 + 0.14 * lp + lo * 0.06})`, filter: `blur(${(1 - clamp(lp)) * 10 + lo * 10}px)` });
  const op = spring(t - S.outroIn[0]);
  style("outro", { opacity: clamp(op * 1.5), transform: `scale(${0.9 + 0.1 * op})` });

  // Flashes
  let fl = 0;
  let flc = "#fff";
  for (const [at, c] of FLASHES) {
    const x = (t - at) / 0.7;
    if (x > -0.25 && x < 1) {
      const v = x < 0 ? 1 + x * 4 : Math.pow(1 - x, 2);
      if (v > fl) (fl = v), (flc = c);
    }
  }
  style("flash", { opacity: fl * 0.55, background: `radial-gradient(ellipse at 30% 40%, ${flc}, transparent 65%), radial-gradient(ellipse at 80% 70%, ${flc}aa, transparent 60%)` });

  // Captions
  for (const c of caps) {
    animateWords(c.words, t, c.a, c.b);
    const s = out(seg(t, c.a + 0.35, c.a + 0.85));
    const q = ease(seg(t, c.b - 0.35, c.b));
    style(c.sub, { opacity: s * (1 - q), transform: `translateY(${(1 - s) * 12}px)` });
    c.el.style.visibility = t >= c.a - 0.1 && t <= c.b + 0.4 ? "visible" : "hidden";
    // Vertically centre in the caption box.
    if (!c.placed && c.el.offsetHeight) {
      c.el.style.top = `${(L.caption.h - c.el.offsetHeight) / 2}px`;
      c.placed = true;
    }
  }

  // Window: enter, compact morph, exit
  const m = ease(seg(t, S.compact, S.compact + 0.5)) * (1 - ease(seg(t, S.expand, S.expand + 0.5)));
  const F = L.full, C = L.compact;
  const r = { x: lerp(F.x, C.x, m), y: lerp(F.y, C.y, m), w: lerp(F.w, C.w, m), h: lerp(F.h, C.h, m) };
  const wIn = spring(t - S.winIn[0]);
  const wOut = ease(seg(t, ...S.winOut));
  rect("win", r);
  style("win", {
    opacity: clamp(wIn * 1.6) * (1 - wOut),
    transform: `translateY(${(1 - wIn) * 60 - wOut * 30}px) scale(${lerp(0.92, 1, wIn) - wOut * 0.05})`,
  });
  const e = ease(seg(t, S.compact - 0.3, S.compact + 0.45)) * (1 - ease(seg(t, S.expand, S.expand + 0.45)));
  style("editor", { opacity: e, transform: `translateY(${(1 - e) * 24}px) scale(${lerp(0.97, 1, e)})` });

  // Source chips pop in around the window, bob, then fly off.
  TL.chips.forEach(([at], i) => {
    const p = spring(t - at);
    const gone = ease(seg(t, S.play1 + 0.7 + i * 0.06, S.play1 + 1.1 + i * 0.06));
    style(`chip${i}`, {
      opacity: clamp(p * 1.5) * (1 - gone),
      transform: `translateY(${-gone * 30}px) scale(${(0.6 + 0.4 * p) * (1 - gone * 0.2)}) rotate(${(i % 2 ? 1 : -1) * 2 * (1 - p)}deg)`,
    });
  });

  // Cursor, hover and clicks
  const cv = seg(t, S.cursorIn - 0.2, S.cursorIn + 0.2) * (1 - seg(t, S.cursorOut, S.cursorOut + 0.3));
  const [px, py] = cursorAt(t);
  const press = clicks.some((c) => t >= c.at - 0.06 && t < c.at + 0.1);
  style("cursor", { opacity: cv, transform: `translate(${px - 4}px, ${py - 3}px) scale(${press ? 0.86 : 1})` });
  const last = [...clicks].reverse().find((c) => t >= c.at);
  const rp = last ? seg(t, last.at, last.at + 0.45) : 1;
  style("ripple", { left: `${px}px`, top: `${py}px`, opacity: rp < 1 ? (1 - rp) * 0.9 : 0, transform: `scale(${0.4 + rp * 0.9})` });

  const wr = $("win").getBoundingClientRect();
  const inside = cv > 0.5 && px >= wr.left && px <= wr.right && py >= wr.top && py <= wr.bottom;
  const main = appDoc().querySelector("main");
  if (main && inside) main.dispatchEvent(new MouseEvent("mousemove", { bubbles: true }));
  if (main && hovering && !inside) main.dispatchEvent(new MouseEvent("mouseleave"));
  hovering = inside;
}

window.stageAPI = { render, duration: TL.duration, width: L.W, height: L.H };
$("app").addEventListener("load", () => {
  const ready = () => (app().cadence ? (window.stageReady = true) : setTimeout(ready, 20));
  ready();
});

// Live preview in a normal browser (the recorder drives render() itself).
if (!window.__vt) {
  const start = performance.now();
  const tick = () => {
    if (window.stageReady) render(((performance.now() - start) / 1000) % TL.duration);
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}
