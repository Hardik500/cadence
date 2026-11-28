# Cadence

Cadence listens to what your computer is playing, recognises the song, and
scrolls its lyrics in time, like the lyrics view in Apple Music but for
anything: Spotify, YouTube in a browser, a game, a local file. It needs no
sign-in to any music service.

- **Recognition:** Shazam, through the free (unofficial) endpoint SongRec uses.
  AudD is built in as a paid backup and is off unless you turn it on.
- **Lyrics:** [LRCLIB](https://lrclib.net), free and open, cached on disk.
- **Sync:** a local clock anchored to the position Shazam returns, re-checked
  every 45 s, frozen on silence, with a manual nudge.

It's a personal app for a few friends and costs nothing to run. The build
isn't code-signed, so each OS asks once before the first launch (see below).

## Install

Download the installer for your OS from the Releases page (or the latest
**Installers** workflow run under Actions).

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
output_latency_ms = 30           # raise to ~200 for Bluetooth speakers
nudge_ms = 0                     # what [ and ] change
recheck_secs = 45
```

Locations: Windows `%APPDATA%\Cadence\Cadence\config\settings.toml`, macOS
`~/Library/Application Support/app.Cadence.Cadence/settings.toml`, Linux
`~/.config/cadence/settings.toml`.

## Privacy

Audio is fingerprinted on your computer. Only the fingerprint goes to Shazam
(or a short clip to AudD, if you enabled it), and only the song's title and
artist go to LRCLIB. Nothing else leaves the machine.

## Building

See [docs/DEVELOPING.md](docs/DEVELOPING.md). The architecture, and how a
public release would swap in licensed providers, is in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

GPL-3.0-or-later. The Shazam fingerprinting in `crates/cadence-shazam` is
adapted from [SongRec](https://github.com/marin-m/SongRec) (GPL-3.0). If you
share builds, share the source with them.
