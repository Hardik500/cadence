# Testing Cadence on Windows

Development happens in WSL, which can't hear Windows audio, so real testing
happens on the Windows side.

## Get a build

**Quickest (already on your PC):** `%TEMP%\cadence-spike\cadence.exe` is a
current build. Double-click it (keep `WebView2Loader.dll` next to it). It's
portable, nothing is installed.

**Proper installer:** GitHub → Actions → **Installers** → *Run workflow* on
`main`. After about 20 minutes, download the `cadence-Windows` artifact and run
`Cadence_0.1.0_x64-setup.exe`. SmartScreen will say "Windows protected your
PC" because the build isn't signed: **More info → Run anyway**. The same
artifact has `cadence-cli.exe` for diagnostics.

## What to try (about 15 minutes)

1. **First song.** Play something with vocals in Spotify, YouTube or any player.
   Title and artist should appear within ~10 s, then the lyrics.
2. **Timing.** Watch a few lines. If they light up late, press `]`; if early,
   press `[` (50 ms per press, remembered). Note the number shown when hovering.
   On Bluetooth speakers expect to need about +150 to +250 ms.
3. **Pause and resume** in your player. Lyrics should freeze within ~1 s and
   carry on when the music does.
4. **Seek** forward a minute. Lyrics jump to the right place at the next
   re-check (within 45 s).
5. **Next track.** The new song should take over within one re-check.
6. **Tray icon.** Switch to *Listen to Music Around Me* and play music from a
   phone near the mic. Try Keep on Top and Compact.
7. **Shortcut.** `Ctrl+Alt+L` hides and shows the window from anywhere.
   Closing the window hides it; quit from the tray.

## If something's off

- **Stuck on "Play something" while music plays:** run
  `cadence-cli.exe capture --seconds 8 --recognize` in a terminal. It prints the
  device it's listening to and the level. A silent recording means the music
  is going to a different output device than the Windows default.
- **"Couldn't find this song":** rare tracks and live versions aren't always in
  Shazam. *Try again* retries now.
- **No lyrics:** LRCLIB has no entry for that song; it's community-run.

Tell me the song, what happened, and your nudge value, and I'll tune defaults.
