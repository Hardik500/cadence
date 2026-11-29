<script>
  // Words for a song with no lyrics: one light line per song, picked at
  // random and left alone (the visual behind it, Ambient, does the moving).
  let { track = null, instrumental = false, compact = false } = $props();

  const LINES = [
    "No words, just vibes.",
    "Lyrics took the day off.",
    "Hum along. Nobody's judging.",
    "Make up your own words.",
    "Air guitar recommended.",
    "Just nod like you know this one.",
    "The band is doing the talking.",
    "Freestyle mode unlocked.",
    "Air drums: fully authorised.",
  ];

  // Compact has room for one short line.
  const pick = () => {
    const fit = compact ? LINES.filter((l) => l.length <= 24) : LINES;
    return fit[Math.floor(Math.random() * fit.length)];
  };
  let quip = $state(pick());
  let lastSong = track?.title;
  $effect(() => {
    void compact;
    if (track?.title !== lastSong || (compact && quip.length > 24)) {
      lastSong = track?.title;
      quip = pick();
    }
  });
</script>

<div class="words" class:compact>
  <p class="tag"><span aria-hidden="true">♪</span> {instrumental ? "Instrumental" : "No lyrics"}</p>
  {#key quip}<p class="quip">{quip}</p>{/key}
  {#if compact && track}<p class="sub">{track.title} by {track.artist}</p>{/if}
</div>

<style>
  /* Reads as a status, not a lyric: a small label, then a light italic caption. */
  .words { position: relative; height: 100%; display: flex; flex-direction: column; justify-content: center; padding: 0 32px 64px; gap: 8px; }
  .tag { margin: 0; font-size: 12px; font-weight: 600; letter-spacing: 0.12em; text-transform: uppercase; color: var(--ink-3); }
  .tag span { letter-spacing: 0; margin-right: 2px; }
  .quip { margin: 0; font-size: 19px; font-weight: 500; font-style: italic; line-height: 1.35; color: var(--ink-2); max-width: 22ch; text-wrap: balance; animation: in 0.8s ease both; }
  @keyframes in { from { opacity: 0; } }
  .sub { margin: 0; font-size: 13px; color: var(--ink-3); }

  .compact { padding: 0 154px 0 24px; gap: 3px; }
  .compact p { max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact .tag { font-size: 11px; }
  .compact .quip { font-size: 16px; }
</style>
