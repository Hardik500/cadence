# Demo video

The launch video (attached to the v0.1.6 GitHub release and linked from the
top-level README) is made from the **real UI**, with an
original soundtrack. Everything is free and runs locally.

- **Pictures:** the Svelte app runs inside a stage (`stage.html`, `stage.js`)
  that scripts what happens (a hook, listening, a song, nudging, compact mode,
  a song switch) and draws kinetic captions, background, flashes and a cursor.
  `record.mjs` gives every page a virtual clock (timers,
  `requestAnimationFrame`, CSS animations and transitions) and steps it one
  frame at a time, so the video is smooth and identical on any machine.
- **Sound:** `audio/build.py` synthesises a 120 BPM music bed and the sound
  effects with numpy, and reads the voiceover with
  [Kokoro](https://github.com/thewh1teagle/kokoro-onnx) (Apache-2.0). The music
  ducks under the voice; the mix is normalised to -14 LUFS.
- **Timing:** `timeline.json` is shared by both, so cuts, clicks, whooshes and
  the voice line up. A bar is 2 s; lyric lines change on the bar.

```sh
cd app
# once: Playwright + Chromium, ffmpeg, and the voice
npm i --no-save playwright && npx playwright install chromium
pip install numpy scipy soundfile kokoro-onnx
mkdir -p demo/audio/models && cd demo/audio/models
curl -LO https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/kokoro-v1.0.int8.onnx
curl -LO https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/voices-v1.0.bin
cd ../../..

npm run demo:audio                       # demo/out/soundtrack.wav
npm run demo -- --jobs 3                 # 1920x1080 MP4 + WebP preview
npm run demo -- --layout tall --jobs 3   # 1080x1920 MP4 for social
npm run demo -- --fps 10 --to 12 --no-preview   # quick look at the first 12 s
npm run demo:serve                       # watch the stage live in a browser
```

Then upload `demo/out/cadence-demo.mp4`, `cadence-demo-tall.mp4` and
`cadence-demo.webp` to the release the README links to (they stay out of git
so clones stay small): `gh release upload v0.1.6 demo/out/cadence-demo* --clobber`.

- Change the words, voice or timing in `timeline.json` (`vo.voice` takes any
  Kokoro voice, e.g. `am_michael`, `bf_emma`).
- The only change to the app is the bridge: `demo/bridge.js` replaces
  `src/lib/bridge.js` and takes states from the stage.
- Songs, artists and lyrics are made up and the music is synthesised here.
  Keep it that way: the video is public. The font is Inter (install it for
  the same look); the app itself uses Segoe UI / SF Pro.
