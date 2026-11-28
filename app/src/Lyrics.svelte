<script>
  // Synced lyrics: the current line sits at ~40% height and the list glides
  // to it. Lines further from the current one are dimmer and softer.
  let { lines, pos, compact = false } = $props();

  let viewport = $state();
  let track = $state();
  let height = $state(0);
  let offsets = $state([]);

  const index = $derived.by(() => {
    let lo = 0, hi = lines.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (lines[mid].time <= pos) lo = mid + 1;
      else hi = mid;
    }
    return lo - 1; // -1 before the first line
  });

  // A gap worth showing as dots: before the first line, an empty line, or a
  // long instrumental break.
  const gap = $derived.by(() => {
    const cur = lines[index];
    const next = lines[index + 1];
    if (index < 0) return lines[0] && lines[0].time - pos > 1.5 ? { from: 0, to: lines[0].time } : null;
    if (!next) return null;
    if (cur.text.trim() === "" && next.time - cur.time > 3) return { from: cur.time, to: next.time };
    if (next.time - cur.time > 10 && pos - cur.time > 6) return { from: cur.time + 6, to: next.time };
    return null;
  });
  const gapProgress = $derived(gap ? Math.min(1, Math.max(0, (pos - gap.from) / (gap.to - gap.from))) : 0);

  function measure() {
    if (!track) return;
    offsets = [...track.children].filter((c) => c.dataset.i).map((c) => c.offsetTop + c.offsetHeight / 2);
    height = viewport?.clientHeight ?? 0;
  }
  $effect(() => {
    lines;
    compact;
    queueMicrotask(measure);
  });

  const anchor = $derived(compact ? 0.5 : 0.4);
  const shift = $derived(offsets.length ? height * anchor - (offsets[Math.max(0, index)] ?? 0) : height * anchor);
</script>

<svelte:window onresize={measure} />

<div class="viewport" class:compact bind:this={viewport}>
  <div class="track" bind:this={track} style="transform: translateY({shift}px)">
    {#each lines as l, i (i)}
      {@const d = Math.abs(i - Math.max(index, 0))}
      <p
        data-i={i + 1}
        class:on={i === index && !gap}
        class:past={i < index}
        class:hidden={compact && (i < index || i > index + 1)}
        style="--d:{Math.min(d, 5)}"
      >
        {#if l.text.trim() === ""}
          <span class="dots" class:show={gap && (i === index || (index < 0 && i === 0))} style="--p:{gapProgress}"><i></i><i></i><i></i></span>
        {:else}
          {l.text}
        {/if}
      </p>
    {/each}
  </div>
  {#if gap && index < 0}
    <span class="dots intro show" style="--p:{gapProgress}"><i></i><i></i><i></i></span>
  {/if}
  {#if gap && index >= 0 && lines[index].text.trim() !== ""}
    <span class="dots after show" style="--p:{gapProgress}"><i></i><i></i><i></i></span>
  {/if}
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
    color: rgba(255, 255, 255, calc(0.42 - var(--d) * 0.05));
    filter: blur(calc(var(--d) * 0.45px));
    transform-origin: left center;
    transition: color 0.45s ease, filter 0.45s ease, transform 0.45s cubic-bezier(0.22, 1, 0.36, 1), text-shadow 0.45s ease;
  }
  p.past { color: rgba(255, 255, 255, calc(0.3 - var(--d) * 0.04)); }
  p.on {
    color: #fff;
    filter: none;
    transform: scale(1.025);
    text-shadow: 0 0 24px rgba(255, 255, 255, 0.28);
  }
  .compact p { font-size: 19px; padding: 3px 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact p.hidden { visibility: hidden; }
  .compact .track { padding: 0 110px 0 24px; }
  .compact { -webkit-mask: none; mask: none; }

  .dots { display: inline-flex; gap: 9px; height: 1.2em; align-items: center; opacity: 0; transition: opacity 0.4s; }
  .dots.show { opacity: 1; }
  .dots i { width: 11px; height: 11px; border-radius: 50%; background: #fff; opacity: 0.3; animation: breath 2.4s ease-in-out infinite; }
  .dots i:nth-child(1) { opacity: calc(0.3 + 0.7 * min(1, var(--p) * 3)); }
  .dots i:nth-child(2) { opacity: calc(0.3 + 0.7 * clamp(0, var(--p) * 3 - 1, 1)); }
  .dots i:nth-child(3) { opacity: calc(0.3 + 0.7 * clamp(0, var(--p) * 3 - 2, 1)); }
  .dots.intro, .dots.after { position: absolute; left: 32px; top: calc(40% + 34px); }
  .dots.intro { top: 40%; transform: translateY(-50%); }
  @keyframes breath { 50% { transform: scale(1.18); } }
  @media (prefers-reduced-motion: reduce) {
    .track, p { transition: none; }
    .dots i { animation: none; }
  }
</style>
