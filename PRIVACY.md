# Privacy

Cadence is a desktop app with no accounts, no telemetry, no analytics and no
ads. It has no server of its own. This page lists everything it sends, and
where.

## What leaves your computer

| When | Sent to | What |
| --- | --- | --- |
| Always, once per song | [LRCLIB](https://lrclib.net) | The song's title and artist (and its length, when known), to look up lyrics. |
| Only in *Listen + SongRec* mode | Shazam's servers (unofficial API) | An audio fingerprint of a few seconds of what's playing, made on your computer. Not the audio itself. |
| Only in *Listen + SongRec* mode | Apple's public lookup (`itunes.apple.com`) and cover-art servers | The matched song's Apple Music id, to get its length; the cover image is downloaded for the window's colours. |
| Only in *Listen + AudD* mode | [AudD](https://audd.io) | A few seconds of audio, with your own API key. |

In the default *Media session only* mode, Cadence opens no audio stream at
all: nothing is recorded, and nothing goes to Shazam, Apple or AudD.

Each service has its own privacy policy and, like any web service, sees your
IP address. Cadence sends nothing beyond the above: requests to LRCLIB and
AudD identify themselves as `Cadence/<version>`; requests to Shazam carry a
fixed placeholder location and time zone and random request ids (the same as
SongRec), not yours.

## What stays on your computer

- **Settings:** `settings.toml` (Windows `%APPDATA%\Cadence\Cadence\config`,
  macOS `~/Library/Application Support/app.Cadence.Cadence`, Linux
  `~/.config/cadence`). An AudD key, if you add one, is stored here in plain
  text.
- **Lyrics cache:** `lyrics` folder (Windows
  `%LOCALAPPDATA%\Cadence\Cadence\cache`, macOS
  `~/Library/Caches/app.Cadence.Cadence`, Linux `~/.cache/cadence`).
- **Logs:** `cadence.log` and `cadence.old.log` next to the cache. They name
  the songs played and never leave your computer unless you attach them to a
  bug report.

Audio is held in memory for a few seconds while listening and is never
written to disk. Delete the folders above to remove everything Cadence kept.

## Changes

Changes to this page are tracked in the repository's history.
