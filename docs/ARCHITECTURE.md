# Architecture

One process. The Rust core owns audio, recognition, lyrics and the clock. The
web view only draws what it's told.

```
 ┌──────────────── cadence-audio ────────────────┐
 │ WASAPI loopback · Core Audio tap · Pulse      │
 │ monitor · microphone  ──►  16 kHz mono Ring   │
 └───────────────────────┬───────────────────────┘
                         │ AudioSource (trait)
 ┌───────────────────────▼──────── cadence-core ─────────────────────────┐
 │ Engine: Listening → Identifying → Synced ⇄ Paused, NotFound            │
 │   ├─ RecognizerChain ──► Recognizer (trait) ── shazam │ audd │ …       │
 │   ├─ LyricsService ──► cache ──► LyricsChain ──► LyricsProvider (trait)│
 │   └─ SyncClock (anchor, pause, seek, drift fit)                        │
 │ publishes Snapshot { phase, track, lyrics, position, rate, … }         │
 └───────────────────────┬───────────────────────────────────────────────┘
                         │ watch channel
 ┌───────────────────────▼────────── app/src-tauri ──────────────────────┐
 │ tray · global shortcut · pin · compact · cover palette · settings I/O  │
 │ emits "cadence://state" ──► Svelte window extrapolates position at 60fps│
 └────────────────────────────────────────────────────────────────────────┘
```

## Song detection modes

`[detection] mode` in settings, chosen in the window's **Song detection** sheet
(tray → *Song Detection…*):

| Mode | Audio capture | Recognizers |
| --- | --- | --- |
| `auto` (default; read from `shazam` too) | loopback or mic | Shazam, then AudD if `recognition.audd.enabled` |
| `media-session` ("Player only") | none: no stream is opened | none |
| `audd` | loopback or mic | AudD only (needs `api_token`) |

The gate is in two places. The shell (`start_capture`) never opens a capture
stream in media-session mode and hands the engine `NoAudio`.
`cadence_providers::recognizers` returns an empty chain, and an engine with
no recognizers is **player-only**: `tick` never reads the source, no
recognition starts, and the OS media session alone sets the song, position,
pause and play (`Engine::player_tick`). A player that gives no position gets
untimed lyrics. Changing mode sends `Command::SetRecognizers` and then
`Command::SetSource`. Tests: `engine::tests::media_session_mode_*`,
`turning_listening_off_stops_recognition`, and the registry and config tests.

`auto` is the default so Cadence works with no setup (on a Mac nothing else
can see what's playing). The engine already puts the player first in a
listening mode: a reported item is shown at once on the player's timeline and
audio only confirms it now and then (`player_recheck_every`); songs the player
doesn't report are identified by ear. 0.1.9 (`version` 4) defaulted to
`media-session` and moved everyone onto it, so a `version` 4 file in
`media-session` migrates to `auto`; the old `opt_in_notice` key is ignored.

## Crates

| Crate | Job | Depends on |
| --- | --- | --- |
| `cadence-core` | Domain types, the `Recognizer`/`LyricsProvider`/`AudioSource` traits, LRC parser, resampler, sync clock, settings, lyrics cache, engine. No network or OS code. | — |
| `cadence-shazam` | Shazam signature generation (from SongRec, GPL-3) and the HTTP call. | core |
| `cadence-providers` | AudD, LRCLIB, and the registry that builds chains from settings. Shazam is an optional `shazam` feature. | core, shazam? |
| `cadence-audio` | Capture via cpal, resampled into a `Ring`; reopens itself whenever the stream dies or the default device changes (backing off, never giving up; the user only sees a plain "Retrying…" note after ~4 s of failures). | core |
| `cadence-cli` | Spike and diagnostic tools (`capture`, `recognize`, `offset-test`, `sync-test`, `listen`). | all |
| `app/src-tauri` | The desktop shell. | core, providers, audio |

## Timing model

Every recognizer reports the song position **at the end of the clip**
(`Recognition::offset_secs`); Shazam reports the start, so its client adds the
clip length. The engine anchors `SyncClock` at the clip's capture time, never
the response time, so network latency doesn't matter.

What the window draws: `clock − output_latency + lead + nudge`. Loopback hears
audio before the speakers, hence `output_latency` (0 for the microphone);
`lead` lights a line ~150 ms early because reading lags hearing.
`nudge` is the user's correction for the current song (`Command::Nudge`),
saved in that song's lyrics cache file (`nudge_ms`) and restored when it is
adopted again; other songs start at 0. Before 0.2.0 it was one global
`sync.nudge_ms`, now ignored.

Re-checks (every 10 s when listening by ear, 60 s while the player keeps time) fold small errors into a least-squares fit (offset and
rate, rate clamped to ±2%); errors over 0.25 s are corrected in one step
(recognizer offsets are accurate to a few ms, so a large error means the clock
is wrong), and errors over 2 s are treated as a seek. Silence for
1.2 s pauses the clock at the moment silence began; sound resumes it. 30 s of
silence forgets the song.

**Player first.** When the OS media session reports the current item with a
timeline (Windows media controls; MPRIS on Linux), the engine shows that song
straight away with the clock anchored to the player's position, follows the
player's pause, play and seeks, and runs one short audio check to confirm the
song and pick up cover art. On the maintainer's PC, YouTube Music's position
matched Shazam's within ±7 ms. While the player keeps time, audio checks run
every 60 s instead of 20 s, and a recognizer that doesn't know the song (common
for new or regional releases) changes nothing. macOS closed its now-playing API
to third-party apps in 15.4, so the Mac build is audio-only.

Song changes, fastest first: the OS now-playing title changes
(`cadence-nowplaying`, Windows media controls) → drop the lyrics and identify
from audio recorded after the change (~5 s); any gap of 0.35 s or more → a 4 s
confirmation check once sound is back; two re-checks in a row that don't match
→ identify afresh. A re-check that names a *different* song switches at once, except: never
while the player's title still matches the current song (compilations and
medleys share audio with the album cut, and Shazam sometimes names the medley),
never when Shazam lists the current song among its matches, and only after a
second agreeing check when the player's title names neither song.

**Pausing hands the session away.** On Windows, pausing often makes another
app's paused item (a Chrome tab) the "current" media session. A new item that
isn't playing doesn't replace the song (nor is a paused one adopted at launch);
it is adopted only once it plays. Items under 30 s are notification sounds and
are ignored.
A failed audio check isn't shown while the player keeps time, and the
"can't reach" banner clears on the next answer from the service.

**Which recording.** Shazam usually lists every recording a clip matches,
each with its own position: the same audio is often an album cut, a shorter
single edit and a compilation (one test song's edit runs 65 s behind the
album cut). The engine remembers which recording it is following and always
reads that one's position, so a re-check after a seek can't hop timelines.

**Video timelines.** A player's position is the file's position: a music video
with an intro runs ahead of the song. The first audio check learns that
difference, and later player seeks and pauses are mapped through it.

**Gaps.** Silence is measured when it ends, so the quarter-second gap of a seek
or track change triggers a 3 s confirmation check even though the engine only
looks every 100 ms.

**Other versions.** Shazam often matches a slowed, sped-up or lofi version to
the original recording and reports the speed difference (`timeskew`; a clip
played at 0.96× gives −0.039). The clock then runs at that speed so the
original's lyric timings still line up (simulated 4%-slowed playback: error
under 17 ms). Lyrics uploaded for a different version ("Unplugged", "Live",
"Remix"…, or a length more than 3 s off) are shown untimed rather than wrong.

**Microphone.** Room audio is quiet and its quiet moments aren't pauses, so the
mic uses a lower silence threshold (RMS 0.0005), waits 5 s before pausing,
ignores short gaps, ignores this computer's player info (the mic hears the
room), and every clip is normalised before fingerprinting. It never falls back to the idle screen while sound plays.

**Listen again.** The circular-arrow button (or R) sends `Command::Retry`: the
engine drops the song and identifies from audio recorded after the press, the
same path as switching input.

**No lyrics and instrumental stretches.** `app/src/Ambient.svelte` draws a
music visual in the cover's colours (one of five scenes, random per song,
swapped every minute) for songs without lyrics and, behind the lyrics, during
long intros, breaks and outros (`Lyrics.svelte` reports those). The 4 Hz
snapshot is too slow to pulse to, so while the visual shows and plays the
window calls `set_vibe(true)` and the shell emits `cadence://level` (RMS of
the last 70 ms) at ~15 Hz; otherwise the feed sleeps. It reads the capture
ring only, so the engine is untouched.

Lyrics choice: Shazam gives no length, so Cadence asks Apple's public lookup
(by the Apple Music id Shazam links to). LRCLIB is searched by title, uploads
are matched to the artist loosely, uploads more than 3 s off the length are
dropped, and among the rest the one whose line timings agree most with the
others wins. Bluetooth outputs (detected via cpal) get `bluetooth_latency_ms`.

## Going public later

Nothing in the engine is tied to Shazam, AudD, LRCLIB or personal use:

- **Licensed recognizer** (ACRCloud, AudD on a company key): implement
  `Recognizer` in `cadence-providers`, add one arm to `recognizers()`.
- **Licensed lyrics** (a commercial lyrics catalogue): implement `LyricsProvider`, add
  one arm to `lyrics()`. The chain prefers synced results across providers.
- **Keys off the client:** AudD's `endpoint` is a setting, so a small relay that
  speaks AudD's protocol and adds the key server-side drops in with no code
  change. A relay for another provider is one more `Recognizer`.
- **Licence boundary:** the only GPL-derived code is `cadence-shazam`, behind
  the `shazam` cargo feature. A closed or differently licensed build turns that
  feature off (and the rest of the code would need relicensing by its owner).
- **Signing and updates:** the bundle config already produces MSI/NSIS, DMG
  and AppImage/deb. Adding signing is CI secrets plus `bundle.windows.certificateThumbprint`
  / `bundle.macOS.signingIdentity`; adding auto-update is `tauri-plugin-updater`
  pointed at a public release feed.
- **Settings** are versionless TOML with defaults for every key, so new
  options never break old files.
