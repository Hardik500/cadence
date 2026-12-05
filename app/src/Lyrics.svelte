<script>
  // Synced lyrics: the current line sits at ~40% height and the list glides
  // to it. Lines further from the current one are dimmer and softer. Long
  // instrumental gaps show three filling dots on their own row, in the flow
  // of the lyrics, so they never sit on top of a line. The music visual is
  // only for songs without lyrics: drawn behind lyrics it read as two
  // screens at once.
  let { lines, pos, compact = false } = $props();

  let viewport = $state();
  let track = $state();
  let height = $state(0);
  let offsets = $state({});

  const index = $derived.by(() => {
    let lo = 0, hi = lines.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (lines[mid].time <= pos) lo = mid + 1;
      else hi = mid;
    }
    return lo - 1; // -1 before the first line
  });

  const blank = (i) => !lines[i] || lines[i].text.trim() === "";

  // A gap worth showing as dots: before the first line, an empty line, or a
  // long instrumental break after a sung line.
  const gap = $derived.by(() => {
    const cur = lines[index];
    const next = lines[index + 1];
    if (index < 0) return lines[0] && lines[0].time - pos > 1.5 ? { from: 0, to: lines[0].time, at: -1 } : null;
    if (!next) return null;
    if (blank(index) && next.time - cur.time > 3) return { from: cur.time, to: next.time, at: index, inline: true };
    if (next.time - cur.time > 10 && pos - cur.time > 6) return { from: cur.time + 6, to: next.time, at: index };
    return null;
  });
  const progress = $derived(gap ? Math.min(1, Math.max(0, (pos - gap.from) / (gap.to - gap.from))) : 0);
  // Every long gap keeps its dots row for the whole song, so nothing appears
  // or vanishes when a gap starts or ends and the lyrics never jump. Only the
  // active row is lit; the others stay dim like the lines around them.
  // Compact shows two lines, so there only the active row is drawn.
  const slots = $derived.by(() => {
    const out = new Set();
    if (lines[0] && lines[0].time > 1.5) out.add(-1);
    for (let i = 0; i + 1 < lines.length; i++) {
      if (!blank(i) && lines[i + 1].time - lines[i].time > 10) out.add(i);
    }
    return out;
  });
  const rowOn = (at) => !!gap && !gap.inline && gap.at === at;
  // Past gaps show full, gaps still to come show empty.
  const rowProgress = (at) => (rowOn(at) ? progress : at < index ? 1 : 0);
  // Which row to centre: the dots row while waiting, otherwise the current line.
  const anchorKey = $derived(gap && !gap.inline ? `g${gap.at}` : `l${Math.max(index, 0)}`);

  function measure() {
    if (!track) return;
    const o = {};
    for (const el of track.querySelectorAll("[data-k]")) o[el.dataset.k] = el.offsetTop + el.offsetHeight / 2;
    offsets = o;
    height = viewport?.clientHeight ?? 0;
  }
  $effect(() => {
    lines;
    compact;
    anchorKey;
    requestAnimationFrame(measure);
  });

  const anchor = $derived(compact ? 0.5 : 0.4);
  const shift = $derived(height * anchor - (offsets[anchorKey] ?? 0));
</script>

<svelte:window onresize={measure} />

{#snippet dots(p = progress)}
  <span class="dots" style="--p:{p}"><i></i><i></i><i></i></span>
{/snippet}

{#snippet gaprow(at)}
  <div
    class="gaprow"
    class:on={rowOn(at)}
    class:past={at < index && !rowOn(at)}
    data-k={`g${at}`}
    style="--d:{Math.min(Math.abs(at + 0.5 - Math.max(index, 0)), 5)}"
  >
    {@render dots(rowProgress(at))}
  </div>
{/snippet}

<div class="viewport" class:compact bind:this={viewport}>
  <div class="track" bind:this={track} style="transform: translateY({shift}px)">
    {#if slots.has(-1) && (!compact || rowOn(-1))}{@render gaprow(-1)}{/if}
    {#each lines as l, i (i)}
      {@const d = Math.abs(i - Math.max(index, 0))}
      <p
        data-k={`l${i}`}
        class:on={i === index && !(gap && gap.inline)}
        class:past={i < index}
        class:hidden={compact && (i < index || i > index + 1)}
        class:gapline={gap && gap.inline && gap.at === i}
        style="--d:{Math.min(d, 5)}"
      >
        {#if blank(i)}
          {#if gap && gap.inline && gap.at === i}{@render dots()}{:else}&nbsp;{/if}
        {:else}
          {l.text}
        {/if}
      </p>
      {#if slots.has(i) && (!compact || rowOn(i))}{@render gaprow(i)}{/if}
    {/each}
  </div>
</div>

<style>
  .viewport {
    position: absolute;
    inset: 0;
    overflow: hidden;
    -webkit-mask: linear-gradient(transparent, #000 14%, #000 72%, transparent);
    mask: linear-gradient(transparent, #000 14%, #000 72%, transparent);
  }
  .track {
    padding: 0 32px;
    transition: transform 0.75s cubic-bezier(0.22, 1, 0.36, 1);
    will-change: transform;
  }
  p {
    margin: 0;
    padding: 9px 0;
    font-size: clamp(22px, 6.4vw, 32px);
    line-height: 1.2;
    font-weight: 700;
    letter-spacing: -0.012em;
    /* Dimmed with opacity, not a translucent colour: glyphs that overlap
       (Devanagari's headline, Arabic joins) would each be painted at that
       alpha and show lighter seams where they meet. */
    color: #fff;
    opacity: calc(0.42 - var(--d) * 0.05);
    filter: blur(calc(var(--d) * 0.45px));
    transform-origin: left center;
    transition: opacity 0.45s ease, filter 0.45s ease, transform 0.45s cubic-bezier(0.22, 1, 0.36, 1), text-shadow 0.45s ease;
  }
  p.past { opacity: calc(0.3 - var(--d) * 0.04); }
  p.gapline { opacity: 1; }
  p.on {
    opacity: 1;
    filter: none;
    transform: scale(1.025);
    text-shadow: 0 0 24px rgba(255, 255, 255, 0.28);
  }
  .gaprow { opacity: calc(0.42 - var(--d) * 0.05); transition: opacity 0.45s ease; }
  .gaprow.past { opacity: calc(0.3 - var(--d) * 0.04); }
  .gaprow.on { opacity: 1; }
  .gaprow { padding: 9px 0; height: calc(1.2em + 18px); font-size: clamp(22px, 6.4vw, 32px); display: flex; align-items: center; }
  .compact p { font-size: 19px; padding: 3px 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact .gaprow { font-size: 19px; padding: 3px 0; height: calc(1.2em + 6px); }
  .compact p.hidden { visibility: hidden; }
  .compact .track { padding: 0 148px 0 24px; }
  .compact { -webkit-mask: none; mask: none; }

  /* Inline padding: the dots breathe up to 1.18x, and compact rows clip overflow. */
  .dots { display: inline-flex; padding: 0 2px; gap: 9px; height: 1.2em; align-items: center; animation: appear 0.4s ease both; }
  .dots i { width: 11px; height: 11px; border-radius: 50%; background: #fff; animation: breath 2.4s ease-in-out infinite; }
  .dots i:nth-child(1) { opacity: calc(0.3 + 0.7 * min(1, var(--p) * 3)); }
  .dots i:nth-child(2) { opacity: calc(0.3 + 0.7 * clamp(0, var(--p) * 3 - 1, 1)); }
  .dots i:nth-child(3) { opacity: calc(0.3 + 0.7 * clamp(0, var(--p) * 3 - 2, 1)); }
  @keyframes breath { 50% { transform: scale(1.18); } }
  @keyframes appear { from { opacity: 0; } }
  @media (prefers-reduced-motion: reduce) {
    .track, p { transition: none; }
    .dots i, .dots { animation: none; }
  }
</style>
