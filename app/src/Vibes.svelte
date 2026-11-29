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
  {#key quip}<p class="lead">{quip}</p>{/key}
  <p class="sub">
    {#if compact && track}{track.title} by {track.artist}{:else}{instrumental ? "It's an instrumental." : "No lyrics for this one yet."}{/if}
  </p>
</div>

<style>
  .words { position: relative; height: 100%; display: flex; flex-direction: column; justify-content: center; padding: 0 32px 64px; gap: 6px; }
  .lead { margin: 14px 0 0; font-size: 26px; font-weight: 700; letter-spacing: -0.01em; line-height: 1.2; max-width: 16ch; text-wrap: balance; text-shadow: 0 2px 18px rgba(0, 0, 0, 0.25); animation: in 0.8s ease both; }
  @keyframes in { from { opacity: 0; } }
  .sub { margin: 0; font-size: 14px; color: var(--ink-2); max-width: 30ch; line-height: 1.45; }

  .compact { padding: 0 154px 0 24px; gap: 2px; }
  .compact .lead, .compact .sub { max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact .lead { margin: 0; font-size: 19px; }
  .compact .sub { font-size: 13px; }
</style>
