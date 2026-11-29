<script>
  // The screen for a song with no lyrics: soft blobs in the cover's colours
  // that swell with the music, and a silly line that changes now and then.
  // Self-contained: it asks the shell for a fast loudness feed only while it
  // is on screen, playing, visible and motion is allowed.
  import { onMount, untrack } from "svelte";
  import { invoke, onLevel } from "./lib/bridge.js";

  let { track = null, instrumental = false, paused = false, compact = false, level = 0 } = $props();

  const ANY = [
    "No words, just vibes.",
    "Lyrics took the day off.",
    "Hum along. Nobody's judging.",
    "Make up your own words. They're probably better.",
    "Interpretive dance is encouraged.",
    "Just nod like you know this one.",
    "Vibe check: passing.",
    "Mouth the words with confidence. Any words.",
  ];
  const INSTRUMENTAL = [
    "Instrumental break. Air guitar recommended.",
    "No singer. Just feelings.",
    "The band is doing all the talking.",
    "Air drums: fully authorised.",
    "Conduct the orchestra from your chair.",
  ];
  const UNKNOWN = [
    "Lyrics not found. Freestyle mode unlocked.",
    "Nobody wrote these down yet. Be the first to sing them wrong.",
    "Words unknown. Confidence required.",
    "The lyrics are out there somewhere.",
  ];
  const ROTATE_MS = 14000;

  // Compact has room for one short line, so long ones sit that out.
  const pool = $derived(
    (instrumental ? [...INSTRUMENTAL, ...ANY] : [...UNKNOWN, ...ANY]).filter((q) => !compact || q.length <= 30),
  );
  let bag = [];
  let quip = $state("");
  let fading = $state(false);

  // Shuffle-bag: every line once before any repeats, and never the same twice in a row.
  function next() {
    if (!bag.length) {
      bag = [...pool].sort(() => Math.random() - 0.5);
      if (bag[bag.length - 1] === quip && bag.length > 1) bag.unshift(bag.pop());
    }
    return bag.pop();
  }
  // A new song starts a fresh line straight away.
  $effect(() => {
    void track?.title;
    void pool;
    untrack(() => {
      bag = [];
      quip = next();
    });
  });

  let reduce = $state(false);
  let hidden = $state(typeof document !== "undefined" && document.hidden);
  const live = $derived(!paused && !reduce && !hidden);

  $effect(() => {
    if (paused || hidden) return;
    const id = setInterval(() => {
      fading = true;
      setTimeout(() => {
        quip = next();
        fading = false;
      }, 450);
    }, ROTATE_MS);
    return () => clearInterval(id);
  });

  // Loudness → pulse. Auto-gain against a slowly falling peak so a quiet mic
  // and a loud loopback both move; fast attack, slower release.
  let field;
  let peak = 0.004;
  let smooth = 0;
  let lastFast = 0;
  function feed(raw) {
    if (!field) return;
    peak = Math.max(raw, peak * 0.985, 0.004);
    const v = raw < 0.0008 ? 0 : Math.min(1, raw / peak) ** 2;
    smooth = v > smooth ? v : smooth * 0.72 + v * 0.28;
    field.style.setProperty("--p", smooth.toFixed(3));
  }

  $effect(() => {
    invoke("set_vibe", { on: live });
    if (!live && field) {
      smooth = 0;
      field.style.setProperty("--p", "0");
    }
  });
  // Fallback when the fast feed is silent (e.g. capture failed): the 4 Hz snapshot level.
  $effect(() => {
    const l = level;
    if (live && performance.now() - lastFast > 600) feed(l);
  });

  onMount(() => {
    const mq = matchMedia("(prefers-reduced-motion: reduce)");
    reduce = mq.matches;
    const onMq = (e) => (reduce = e.matches);
    mq.addEventListener("change", onMq);
    const onVis = () => (hidden = document.hidden);
    document.addEventListener("visibilitychange", onVis);
    let un;
    let gone = false;
    onLevel((l) => {
      lastFast = performance.now();
      if (live) feed(l);
    }).then((u) => (gone ? u() : (un = u)));
    return () => {
      gone = true;
      un?.();
      mq.removeEventListener("change", onMq);
      document.removeEventListener("visibilitychange", onVis);
      invoke("set_vibe", { on: false });
    };
  });
</script>

<div class="vibes" class:compact class:still={!live}>
  <div class="field" bind:this={field} aria-hidden="true">
    <span class="b b1"><i></i></span>
    <span class="b b2"><i></i></span>
    <span class="b b3"><i></i></span>
  </div>
  <div class="words">
    <p class="lead" class:fading aria-live="polite">{quip}</p>
    <p class="sub">
      {#if compact && track}{track.title} by {track.artist}{:else}{instrumental ? "It's an instrumental." : "No lyrics for this one yet."}{/if}
    </p>
  </div>
</div>

<style>
  .vibes { position: relative; height: 100%; }

  /* Radial gradients instead of a blur filter, and only transform/opacity
     change, so the compositor does the work. */
  .field { position: absolute; inset: 0; pointer-events: none; --p: 0; }
  .b { position: absolute; width: 62%; aspect-ratio: 1; animation: float 24s ease-in-out infinite alternate; will-change: transform; }
  .b i {
    position: absolute; inset: 0; border-radius: 50%;
    background: radial-gradient(circle, color-mix(in srgb, var(--blob) 80%, transparent) 0%, color-mix(in srgb, var(--blob) 30%, transparent) 42%, transparent 70%);
    opacity: calc(0.5 + var(--p) * 0.35);
    transform: scale(calc(0.9 + var(--p) * var(--amp)));
    transition: transform 80ms linear, opacity 80ms linear;
    will-change: transform, opacity;
  }
  .b1 { --blob: var(--c1); --amp: 0.42; left: 38%; top: 2%; }
  .b2 { --blob: var(--c2); --amp: 0.3; left: 4%; top: 34%; width: 70%; animation-duration: 31s; animation-delay: -9s; }
  .b3 { --blob: var(--c3); --amp: 0.55; left: 46%; top: 44%; width: 44%; animation-duration: 19s; animation-delay: -4s; }
  @keyframes float {
    0% { transform: translate(0, 0); }
    50% { transform: translate(-8%, 6%); }
    100% { transform: translate(6%, -5%); }
  }
  .still .b { animation-play-state: paused; }

  .words { position: relative; height: 100%; display: flex; flex-direction: column; justify-content: center; padding: 0 32px 64px; gap: 6px; }
  .lead { margin: 14px 0 0; font-size: 26px; font-weight: 700; letter-spacing: -0.01em; line-height: 1.2; max-width: 16ch; text-wrap: balance; text-shadow: 0 2px 18px rgba(0, 0, 0, 0.25); transition: opacity 0.45s ease, transform 0.45s ease; }
  .lead.fading { opacity: 0; transform: translateY(4px); }
  .sub { margin: 0; font-size: 14px; color: var(--ink-2); max-width: 30ch; line-height: 1.45; }

  .compact .b { width: auto; height: 190%; top: -45%; }
  .compact .b1 { left: 40%; }
  .compact .b2 { left: -6%; }
  .compact .b3 { left: 62%; height: 140%; top: -20%; }
  .compact .words { padding: 0 154px 0 24px; gap: 2px; }
  .compact .lead, .compact .sub { max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact .lead { margin: 0; font-size: 19px; }
  .compact .sub { font-size: 13px; }

  @media (prefers-reduced-motion: reduce) {
    .b { animation: none; }
    .b i { transition: none; }
    .lead { transition: opacity 0.45s ease; }
    .lead.fading { transform: none; }
  }
</style>
