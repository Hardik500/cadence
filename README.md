# Cadence

**Time-synced lyrics for whatever your computer is playing.**

Cadence hears the song, finds its lyrics and scrolls them in time, like the
lyrics view in Apple Music, but for anything: Spotify, YouTube or YouTube
Music in a browser, a local file, a game, or music in the room through your
microphone. No sign-in to any music service.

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

## How it works

- **Player first.** When your player reports what it's playing (Windows media
  controls: Spotify, browsers, most players; MPRIS on Linux), Cadence shows
  the lyrics as soon as the song starts and follows pause, play and seeks
  instantly.
- **Listening.** Otherwise, and to confirm, it fingerprints a few seconds of
  audio on your computer and asks Shazam which song it is and where in the
  song you are (accurate to a few milliseconds). Slowed and sped-up versions
  are followed at their own speed.
- **Lyrics** come from [LRCLIB](https://lrclib.net), a free, open, community
  database of time-stamped lyrics. When several uploads disagree, Cadence uses
  the timing most of them agree on; lyrics timed for a different version
  (unplugged, live, remix) are shown untimed rather than wrong.
- A local clock keeps the highlighted line on the beat, compensates for
  Bluetooth delay, and quietly re-checks itself.

Windows is the most tested platform. macOS and Linux builds are produced by
CI on every release but have had less real-world use.

## Install

Download the installer for your OS from the
[latest release](https://github.com/Hardik500/cadence/releases/latest).
The builds are not code-signed (that costs money every year), so each OS
warns you once:

| OS | File | First launch |
| --- | --- | --- |
| Windows 10/11 | `Cadence_x.y.z_x64-setup.exe` | SmartScreen shows "Windows protected your PC": click **More info → Run anyway**. |
| macOS 14.6+ | `Cadence_x.y.z_universal.dmg` | Drag to Applications, open it once, then **System Settings → Privacy & Security → Open Anyway**. Allow **System Audio Recording** when asked. |
| Linux | `.AppImage` or `.deb` | `chmod +x Cadence*.AppImage` and run it. Uses the PulseAudio/PipeWire monitor of your default output. |

## Using it

Play music, and Cadence shows the lyrics in a few seconds. The rest of the app:

- **Tray / menu-bar icon:** show or hide the window, choose what to listen to
  (*This Computer* or *Music Around Me* through the mic), Keep on Top, Compact,
  and quit. Closing the window only hides it.
- **Hover the window** for Keep on Top, Compact, and the timing nudge.
- **Keys:** `[` and `]` shift the lyrics 50 ms earlier or later (remembered).
  `Ctrl+Alt+L` (`⌘⌥L` on a Mac) shows or hides Cadence from anywhere.

## Settings file

There's no settings screen. Advanced options live in a TOML file you can open
from the tray menu (**Open Settings File…**). Restart Cadence after editing.

```toml
[recognition]
order = ["shazam", "audd"]      # tried in this order
fallback_on_no_match = false    # also ask the next one when Shazam says "no match"

[recognition.audd]               # paid backup: ~$5/month for 1,000 requests
enabled = false
api_token = ""
endpoint = "https://api.audd.io/"

[sync]
lead_ms = 150                    # light each line slightly early
output_latency_ms = 30           # wired and built-in outputs
bluetooth_latency_ms = 200       # used instead when the output is Bluetooth
nudge_ms = 0                     # what [ and ] change
recheck_secs = 10                # audio-only; 60 s while the player keeps time
```

Locations: Windows `%APPDATA%\Cadence\Cadence\config\settings.toml`, macOS
`~/Library/Application Support/app.Cadence.Cadence/settings.toml`, Linux
`~/.config/cadence/settings.toml`.

Logs of this run and the one before (`cadence.old.log`) are kept next to the cache, and **Show Log File…** in the tray opens them: Windows
`%LOCALAPPDATA%\Cadence\Cadence\cache\cadence.log`, macOS
`~/Library/Caches/app.Cadence.Cadence/cadence.log`, Linux `~/.cache/cadence/cadence.log`.

## Privacy

Audio is fingerprinted on your computer. Only the fingerprint goes to Shazam
(or a short clip to AudD, if you enabled it), only the song's title and
artist go to LRCLIB, and the Apple Music track id goes to Apple's public
lookup to get the song's length (it picks the right lyrics upload). Nothing else leaves the machine.

## Disclaimer

Cadence is an independent hobby project, not affiliated with or endorsed by
Shazam, Apple, LRCLIB, AudD or any music service.

- **Recognition** uses Shazam's public-facing but undocumented endpoint, the
  same way [SongRec](https://github.com/marin-m/SongRec) does. It is not an
  official API: it can be rate-limited, changed or blocked at any time, and
  you use it at your own discretion. An optional AudD backup (your own paid
  key) can be enabled in the settings file.
- **Lyrics** come from LRCLIB's community uploads. Lyrics are the copyright of
  their authors and publishers; Cadence fetches and displays them for personal
  use and does not host or redistribute them.
- Provided as is, without warranty (see the license).

## Building

See [docs/DEVELOPING.md](docs/DEVELOPING.md) and
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Recognizers and lyrics sources
sit behind small traits, so a licensed provider can replace the free ones.

Bug reports and pull requests are welcome. If a song shows the wrong lyrics
or timing, include the song, the player, and `cadence.log` (see above).

## License

[GPL-3.0-or-later](LICENSE). The Shazam fingerprinting in
`crates/cadence-shazam` is adapted from
[SongRec](https://github.com/marin-m/SongRec) by Marin M. (GPL-3.0).
