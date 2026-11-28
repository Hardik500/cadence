# Week-one spikes (28 Nov 2026)

The plan's M0 asked whether capture, recognition offsets and the sync clock
were good enough before building UI. They are.

## 1. Recognition offset accuracy

`cadence-cli offset-test` cut 8 s clips at 0:15, 0:50, 1:35 and 2:20 from nine
FLAC tracks (Glass Animals, *I Love You So F***ing Much*) and compared
Shazam's position with the true one.

| | Result |
| --- | --- |
| Clips matched | 28 of 36 (the other 8 hit Shazam's rate limit, not a miss) |
| Wrong song | 0 |
| Offset error | median 4 ms, p90 5 ms, max 6 ms |
| Within 200 ms (plan's bar) | 28 of 28 matches |
| Request time | median 429 ms |

Findings: Shazam's `matches[0].offset` is the position at the **start** of the
clip. Its response has no track duration (LRCLIB's is used). The free endpoint
answers 429 after ~20 requests in about a minute, so the engine backs off 20 s
on 429; normal use is about one request per 45 s.

AudD was not measured: it needs an account and API token, and the point of the
$0 setup is not to have one yet. It's wired, unit-tested against its documented
response format, and off by default.

## 2. Sync clock

`cadence-cli sync-test` replays a file into the engine in real time, as if
captured, and compares the engine's position to the truth four times a second.
Run: start at 0:30, re-check every 20 s, seek 1:15 → 2:30 at 45 s, 6 s pause at 72 s.

| | Result |
| --- | --- |
| Time to first sync | 8.5 s (8 s of audio + one request) |
| Steady-state error | median 2 ms, p90 3 ms |
| Seek | detected and corrected at the next re-check |
| Pause | clock frozen at silence start; after resume error back to 1 ms |

A real speaker adds output latency (10–40 ms wired, 150–250 ms Bluetooth),
which is what `output_latency_ms` and the `[`/`]` nudge are for. Measuring
that needs ears on real hardware; see the Windows test guide.

## 3. System audio capture on Windows

The Windows build of `cadence-cli` ran on the maintainer's PC (Windows 11,
default output "Headphones (Bedroom speaker)", Bluetooth):

- `capture` recorded 6 s of loopback audio at 16 kHz mono (rms 0.33).
- That recording was recognised by Shazam (sombr, "undressed", at 1:09).
- With nothing playing, WASAPI loopback delivers no packets at all, which the
  engine reads as silence.
- cpal reports buffer glitches as stream errors; they're logged, not shown.

macOS and Linux capture use the same code path (cpal loopback on macOS 14.6+,
Pulse monitor on Linux) but couldn't be run from this machine.

## 4. Lyrics

LRCLIB had line-synced lyrics for the tracks tried (e.g. "Creatures in
Heaven": 69 lines, duration 217 s).
