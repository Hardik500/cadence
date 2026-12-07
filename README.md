# Cadence

**Time-synced lyrics for whatever your computer is playing.**

Cadence reads what your music player is playing, finds the lyrics and scrolls
them in time, like the lyrics view in Apple Music, but for Spotify, YouTube
or YouTube Music in a browser, and most other players. Free, no accounts, no
sign-in to any music service.

<p align="center">
  <a href="https://github.com/Hardik500/cadence/releases/download/v0.1.6/cadence-demo.mp4"><img src="https://github.com/Hardik500/cadence/releases/download/v0.1.6/cadence-demo.webp" width="800" alt="Cadence demo: it hears a song, scrolls the lyrics in time, nudges timing, goes compact and follows a song switch"></a>
  <br><sub><a href="https://github.com/Hardik500/cadence/releases/download/v0.1.6/cadence-demo.mp4">Watch with sound (1080p)</a> · <a href="https://github.com/Hardik500/cadence/releases/download/v0.1.6/cadence-demo-tall.mp4">vertical</a> · song, lyrics and music in the video are made up</sub>
</p>

<p align="center">
  <img src="docs/images/lyrics.png" width="360" alt="Cadence showing time-synced lyrics with the current line highlighted">
  &nbsp;
  <img src="docs/images/listening.png" width="360" alt="Cadence waiting for music">
</p>
<p align="center">
  <img src="docs/images/compact.png" width="460" alt="Cadence in compact mode, showing the current and next line">
</p>
<p align="center"><sub>Song and lyrics in the screenshots are made up.</sub></p>

<p align="center">
  <a href="https://github.com/Hardik500/cadence/releases/latest"><b>Download the latest release</b></a>
  · Windows 10/11 · macOS · Linux
</p>

## How it works

```
your player ──► OS media session ──► Cadence ──► LRCLIB ──► lyrics, in time
 (title, artist, position)                  (title + artist)
              when it isn't reported: listen ──► Shazam (SongRec) or AudD
```

- **Player first.** Your player already tells the system what it's playing
  (Windows media controls: Spotify, browsers, most players; MPRIS on Linux).
  Cadence reads the title, artist and position from there, shows the lyrics as
  soon as the song starts, and follows pause, play and seeks instantly.
- **Lyrics** come from [LRCLIB](https://lrclib.net), a free, open, community
  database of time-stamped lyrics. When several uploads disagree, Cadence uses
  the timing most of them agree on; lyrics timed for a different version
  (unplugged, live, remix) are shown untimed rather than wrong.
- **Listening, automatically.** Cadence also fingerprints a few seconds of
  audio to identify songs your player doesn't report (a game, a video, music
  in the room through the mic, anything on a Mac) and to fine-tune timing to a
  few milliseconds. It's on by default so nothing needs setting up; choose
  *Player only* in Song detection to turn it off (Windows and Linux; on a Mac,
  song detection needs listening for now). Slowed and sped-up versions are followed at
  their own speed.
- A local clock keeps the highlighted line on the beat, compensates for
  Bluetooth delay, and quietly re-checks itself.

Windows is the most tested platform. macOS and Linux builds are produced by
CI on every release but have had less real-world use.

## Song detection modes

Nothing to set up: the default works out of the box. To change it, use the
sliders button in the window, or tray → **Song Detection…**:

| Mode | What it does | What leaves your computer |
| --- | --- | --- |
| **Automatic** (default) | Uses what your player reports, and listens to a few seconds of what's playing to identify anything it doesn't report and to keep timing exact. | The song's title and artist, to LRCLIB; an audio fingerprint to Shazam through an unofficial API (from SongRec; may stop working at any time), and the matched song's id to Apple's public lookup for its length. |
| **Player only** | Only reads the song and position your player reports to the system. No audio is recorded. Windows and Linux only: on macOS this mode can't detect songs, so there song detection needs listening for now. | The song's title and artist, to LRCLIB. |
| **Listen with AudD (your own API key)** | Like Automatic, using [AudD](https://audd.io), a paid service, with your key. | Also: a few seconds of audio to AudD. |

macOS doesn't let apps read what's playing (Apple closed that API in macOS
15.4), so on a Mac, Cadence listens; macOS asks once for permission to record
system audio.

Upgrading from 0.1.9? It started everyone in *Media session only*; Cadence
moves you back to *Automatic*. Pick *Player only* if you want no listening.

## Install

Download the installer for your OS from the
[latest release](https://github.com/Hardik500/cadence/releases/latest):

| OS | File | First launch |
| --- | --- | --- |
| Windows 10/11 | `Cadence_x.y.z_x64-setup.exe` | See below. |
| macOS 14.6+ | `Cadence_x.y.z_universal.dmg` | Drag to Applications, open it once, then **System Settings → Privacy & Security → Open Anyway**. Allow **System Audio Recording** when asked (listening modes only). |
| Linux | `.AppImage`, `.deb` or `.rpm` | `chmod +x Cadence*.AppImage` and run it. Listening uses the PulseAudio/PipeWire monitor of your default output. |

### Windows says it's an unrecognized app

The builds are not code-signed yet (a certificate costs money every year), so
Windows SmartScreen shows **"Windows protected your PC"** the first time.
Click **More info → Run anyway**. It only asks once. The installers are built
from this repository's source by GitHub Actions
([release workflow](.github/workflows/release.yml)).

## Using it

Play music, and Cadence shows the lyrics in a few seconds. The rest of the app:

- **Tray / menu-bar icon:** show or hide the window, Song Detection, what to
  listen to in a listening mode (*This Computer* or *Music Around Me* through
  the mic), Keep on Top, Compact, and quit. Closing the window only hides it.
- **Hover the window** for Keep on Top, Compact, and the timing nudge. A
  timing fix applies to that song only and is remembered for next time.
- **Keys:** `[` and `]` shift the lyrics 50 ms earlier or later (remembered).
  `Ctrl+Alt+L` (`⌘⌥L` on a Mac) shows or hides Cadence from anywhere.

## Settings file

Song detection and the common options are in the app. Advanced options live
in a TOML file you can open from the tray menu (**Open Settings File…**).
Restart Cadence after editing.

```toml
[detection]
mode = "media-session"          # or "shazam" or "audd"

[recognition]
order = ["shazam", "audd"]      # tried in this order in "shazam" mode
fallback_on_no_match = false    # also ask AudD when Shazam says "no match"

[recognition.audd]               # paid: ~$5/month for 1,000 requests
enabled = false                  # AudD as a backup in "shazam" mode
api_token = ""
endpoint = "https://api.audd.io/"

[sync]
lead_ms = 150                    # light each line slightly early
output_latency_ms = 30           # wired and built-in outputs
bluetooth_latency_ms = 200       # used instead when the output is Bluetooth
recheck_secs = 10                # audio-only; 60 s while the player keeps time
```

Locations: Windows `%APPDATA%\Cadence\Cadence\config\settings.toml`, macOS
`~/Library/Application Support/app.Cadence.Cadence/settings.toml`, Linux
`~/.config/cadence/settings.toml`.

Logs of this run and the one before (`cadence.old.log`) are kept next to the cache, and **Show Log File…** in the tray opens them: Windows
`%LOCALAPPDATA%\Cadence\Cadence\cache\cadence.log`, macOS
`~/Library/Caches/app.Cadence.Cadence/cadence.log`, Linux `~/.cache/cadence/cadence.log`.

## Privacy

No accounts, no telemetry, no analytics, no ads. Cadence talks only to the
services below, and only for the reason given. Full details in
[PRIVACY.md](PRIVACY.md).

- **Always:** the song's title and artist (and length, when known) go to
  [LRCLIB](https://lrclib.net) to look up lyrics.
- **Unless you choose *Player only*:** an audio fingerprint goes to Shazam
  (*Automatic*, the default) or a few seconds of audio go to AudD with your key
  (*AudD* mode). In Automatic mode, the matched song's Apple Music id goes to Apple's
  public lookup, and its cover art is downloaded from Apple's servers.
  Fingerprints are made on your computer; recordings are never saved.
- **On your computer:** lyrics are cached in `%LOCALAPPDATA%\Cadence\Cadence\cache\lyrics`
  (Windows), `~/Library/Caches/app.Cadence.Cadence/lyrics` (macOS) or
  `~/.cache/cadence/lyrics` (Linux), next to the log files. Delete the folder
  any time.

## Disclaimer

Cadence is an independent hobby project. It is **not affiliated with or
endorsed by Musixmatch, Shazam, Apple, Spotify, LRCLIB**, AudD or any music
service. Names are used only to say what Cadence works with.

- **Lyrics** are provided by LRCLIB's community and belong to their respective
  owners (authors and publishers). Cadence fetches and displays them for
  personal use; it never bundles, hosts or redistributes lyrics.
- **Recognition via SongRec** uses Shazam's undocumented endpoint, the same
  way [SongRec](https://github.com/marin-m/SongRec) does. It is an unofficial,
  reverse-engineered API: it can be rate-limited, changed or blocked at any
  time, and you use it at your own discretion. It is off unless you choose it.
- Provided as is, without warranty (see the license).

## Building

See [docs/DEVELOPING.md](docs/DEVELOPING.md) and
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Recognizers and lyrics sources
sit behind small traits, so a licensed provider can replace the free ones.

Bug reports and feature ideas: [open an issue](https://github.com/Hardik500/cadence/issues/new/choose).
If a song shows the wrong lyrics or timing, include the song, the player, your
detection mode and `cadence.log` (see above).

## Credits

- [LRCLIB](https://lrclib.net) for the free, open lyrics database.
- [SongRec](https://github.com/marin-m/SongRec) by Marin M.: the Shazam
  fingerprinting in `crates/cadence-shazam` is adapted from it (GPL-3.0).
- Built with [Tauri](https://tauri.app), [Svelte](https://svelte.dev) and Rust.

## License

[GPL-3.0-or-later](LICENSE), because the fingerprinting code is derived from
SongRec (GPL-3.0). You may use, share and change Cadence; if you distribute a
modified version, its source must be available under the same license.
