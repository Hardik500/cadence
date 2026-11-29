// Records the demo video frame by frame from the real UI, then adds the
// soundtrack (demo/out/soundtrack.wav from audio/build.py) if it exists.
//
//   npm run demo -- --jobs 3                  -> out/cadence-demo.mp4 (+ .webp for the README)
//   npm run demo -- --layout tall --jobs 3    -> out/cadence-demo-tall.mp4 (1080x1920, for social)
//   npm run demo -- --fps 10 --to 12 --no-preview   (quick look at the first 12 s)
//
// Every page gets a virtual clock (timers, requestAnimationFrame, CSS
// animations and transitions), so each frame is rendered at exactly its time
// no matter how slow the machine is. Needs Playwright's Chromium and ffmpeg.
import { createServer } from "vite";
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync, unlinkSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// Playwright isn't an app dependency: `npm i --no-save playwright && npx playwright install chromium`.
const { chromium } = createRequire(import.meta.url)("playwright");

const arg = (name, dflt) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const flag = (name) => process.argv.includes(`--${name}`);
const FPS = Number(arg("fps", 60));
const LAYOUT = arg("layout", "wide");
const SIZE = LAYOUT === "tall" ? { width: 720, height: 1280 } : { width: 1280, height: 720 };
const timeline = JSON.parse(readFileSync(new URL("./timeline.json", import.meta.url)));
const FROM = Number(arg("from", 0));
const TO = Number(arg("to", timeline.duration));
const outDir = fileURLToPath(new URL("./out/", import.meta.url));
mkdirSync(outDir, { recursive: true });
const name = arg("name", LAYOUT === "tall" ? "cadence-demo-tall" : "cadence-demo");
const run = (a) => new Promise((r, j) => spawn("ffmpeg", ["-y", "-loglevel", "error", ...a], { stdio: "inherit" }).on("close", (c) => (c ? j(new Error(`ffmpeg exited ${c}`)) : r())));

// Add the soundtrack, loudness-normalised for the web (-14 LUFS).
async function finish(video) {
  const sound = `${outDir}soundtrack.wav`;
  const mp4 = `${outDir}${name}.mp4`;
  if (existsSync(sound) && FROM === 0) {
    await run(["-i", video, "-ss", "0", "-t", String(TO), "-i", sound, "-map", "0:v", "-map", "1:a", "-c:v", "copy",
      "-af", "loudnorm=I=-14:TP=-1.5:LRA=11", "-ar", "48000", "-c:a", "aac", "-b:a", "192k", "-shortest", "-movflags", "+faststart", mp4]);
    unlinkSync(video);
  } else {
    await run(["-i", video, "-c", "copy", "-movflags", "+faststart", mp4]);
    unlinkSync(video);
  }
  console.log(`Wrote ${mp4}`);
  // README preview: an animated WebP (GitHub shows it inline; a GIF this long and colourful is 10x the size).
  if (!flag("no-preview") && LAYOUT === "wide") {
    await run(["-i", mp4, "-vf", "fps=20,scale=880:-1:flags=lanczos", "-c:v", "libwebp_anim", "-quality", "85", "-loop", "0", `${outDir}${name}.webp`]);
    console.log(`Wrote ${outDir}${name}.webp`);
  }
}

// Runs in every frame before any page script.
function virtualClock() {
  const real = { now: performance.now.bind(performance), raf: window.requestAnimationFrame.bind(window), st: window.setTimeout.bind(window), ct: window.clearTimeout.bind(window) };
  const epoch = Date.now();
  let on = false, now = 0, seq = 0;
  let rafQ = [];
  const timers = new Map();
  const anims = new WeakMap();
  performance.now = () => (on ? now : real.now());
  Date.now = () => (on ? epoch + now : epoch);
  window.requestAnimationFrame = (cb) => {
    if (!on) return real.raf(cb);
    rafQ.push([++seq, cb]);
    return seq;
  };
  window.cancelAnimationFrame = (id) => (rafQ = rafQ.filter(([i]) => i !== id));
  const add = (cb, ms, args, every) => {
    if (!on) return real.st(cb, ms, ...args);
    timers.set(++seq, { at: now + Math.max(0, ms || 0), cb: () => cb(...args), every });
    return seq;
  };
  window.setTimeout = (cb, ms, ...args) => add(cb, ms, args, 0);
  window.setInterval = (cb, ms, ...args) => add(cb, ms, args, Math.max(1, ms || 0));
  window.clearTimeout = window.clearInterval = (id) => (timers.delete(id), real.ct(id));
  window.__vt = {
    begin() { on = true; now = 0; },
    advance(t) {
      now = t;
      for (;;) {
        let next = null;
        for (const [id, tm] of timers) if (tm.at <= now && (!next || tm.at < next[1].at)) next = [id, tm];
        if (!next) break;
        const [id, tm] = next;
        if (tm.every) tm.at += tm.every; else timers.delete(id);
        tm.cb();
      }
      const q = rafQ;
      rafQ = [];
      for (const [, cb] of q) cb(now);
    },
    // Hold every CSS animation and transition at the virtual time.
    sync() {
      for (const a of document.getAnimations()) {
        let r = anims.get(a);
        if (!r) {
          r = { t0: now };
          anims.set(a, r);
          a.pause();
        }
        a.currentTime = now - r.t0;
      }
    },
  };
}

const JOBS = Number(arg("jobs", 1));
if (JOBS > 1) {
  // Each part fast-forwards from 0, so every part sees the same timeline.
  const step = Math.ceil(((TO - FROM) * FPS) / JOBS) / FPS;
  const parts = [];
  await Promise.all(Array.from({ length: JOBS }, (_, j) => {
    const part = `${name}.part${j}`;
    parts.push(`${outDir}${part}.mp4`);
    const a = ["--fps", String(FPS), "--layout", LAYOUT, "--from", String(FROM + j * step), "--to", String(Math.min(TO, FROM + (j + 1) * step)), "--name", part, "--part"];
    return new Promise((r, rej) => spawn(process.execPath, [fileURLToPath(import.meta.url), ...a], { stdio: "inherit" }).on("close", (c) => (c ? rej(new Error(`part ${j} failed`)) : r())));
  }));
  writeFileSync(`${outDir}${name}.parts.txt`, parts.map((p) => `file '${p}'`).join("\n"));
  await run(["-f", "concat", "-safe", "0", "-i", `${outDir}${name}.parts.txt`, "-c", "copy", `${outDir}${name}.video.mp4`]);
  for (const p of parts) unlinkSync(p);
  unlinkSync(`${outDir}${name}.parts.txt`);
  await finish(`${outDir}${name}.video.mp4`);
  process.exit(0);
}

const server = await createServer({ configFile: fileURLToPath(new URL("./vite.config.js", import.meta.url)) });
await server.listen();
const url = `${server.resolvedUrls.local[0]}demo/stage.html?layout=${LAYOUT}`;

const browser = await chromium.launch({ args: ["--force-color-profile=srgb", "--disable-lcd-text"] });
const context = await browser.newContext({ viewport: SIZE, deviceScaleFactor: 1.5 });
await context.addInitScript(virtualClock);
const page = await context.newPage();
page.on("pageerror", (e) => console.error("page error:", e.message));
await page.goto(url);
await page.waitForFunction(() => window.stageReady === true);
await page.evaluate(() => document.fonts.ready);
const appFrame = page.frames().find((f) => f.url().includes("window.html"));
await appFrame.evaluate(() => document.fonts.ready);
for (const f of [page.mainFrame(), appFrame]) await f.evaluate(() => window.__vt.begin());

const isPart = flag("part");
const video = `${outDir}${name}${isPart ? "" : ".video"}.mp4`;
const ff = spawn("ffmpeg", ["-y", "-loglevel", "error", "-f", "image2pipe", "-framerate", String(FPS), "-c:v", "png", "-i", "-",
  "-c:v", "libx264", "-preset", "slow", "-crf", "16", "-pix_fmt", "yuv420p", "-tune", "animation", video], { stdio: ["pipe", "inherit", "inherit"] });
const cdp = await context.newCDPSession(page);

const first = Math.round(FROM * FPS), last = Math.round(TO * FPS);
const started = Date.now();
// Fast-forward to --from without capturing (still steps every frame so the timeline's events fire).
for (let i = 0; i < last; i++) {
  const t = i / FPS;
  await appFrame.evaluate((t) => window.__vt.advance(t * 1000), t);
  await page.evaluate((t) => { window.__vt.advance(t * 1000); window.stageAPI.render(t); }, t);
  await appFrame.evaluate(() => window.__vt.sync());
  await page.evaluate(() => window.__vt.sync());
  if (i < first) continue;
  const { data } = await cdp.send("Page.captureScreenshot", { format: "png", clip: { x: 0, y: 0, ...SIZE, scale: 1.5 } });
  if (!ff.stdin.write(Buffer.from(data, "base64"))) await new Promise((r) => ff.stdin.once("drain", r));
  if (i % FPS === 0 && !isPart) process.stdout.write(`\r${t.toFixed(0)} / ${TO.toFixed(0)} s  (${((Date.now() - started) / 1000).toFixed(0)} s elapsed)`);
}
ff.stdin.end();
await new Promise((r) => ff.on("close", r));
await browser.close();
await server.close();
if (!isPart) {
  process.stdout.write("\n");
  await finish(video);
}
