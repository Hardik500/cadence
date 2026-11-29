<script>
  // A calm visual that moves with the music, in the cover's colours. Shown
  // for songs without lyrics and during long instrumental stretches (intro,
  // breaks, outro) of songs with lyrics. One of a few scenes is picked at
  // random per song and swapped now and then with a slow crossfade.
  //
  // Cheap on purpose: only transform and opacity change, driven by one CSS
  // variable (--p, loudness 0..1) that is set ~15 times a second, and the
  // shell only sends that feed while this is visible and playing.
  import { onMount } from "svelte";
  import { fade } from "svelte/transition";
  import { invoke, onLevel, isPreview } from "./lib/bridge.js";

  let { active = false, paused = false, compact = false, level = 0, song = "" } = $props();

  const SCENES = ["lava", "ripples", "aurora", "orbit", "bars"];
  const SWAP_MS = 60000;

  // Preview only: ?scene=bars pins a scene for screenshots.
  const pinned = isPreview ? new URLSearchParams(location.search).get("scene") : null;
  let scene = $state(pinned ?? SCENES[Math.floor(Math.random() * SCENES.length)]);
  function another() {
    if (pinned) return;
    const rest = SCENES.filter((s) => s !== scene);
    scene = rest[Math.floor(Math.random() * rest.length)];
  }
  // A new song gets a new scene.
  let lastSong = song;
  $effect(() => {
    if (song !== lastSong) {
      lastSong = song;
      another();
    }
  });

  let reduce = $state(false);
  let hidden = $state(typeof document !== "undefined" && document.hidden);
  const live = $derived(active && !paused && !reduce && !hidden);

  $effect(() => {
    if (!live) return;
    const id = setInterval(another, SWAP_MS);
    return () => clearInterval(id);
  });

  // Loudness → --p. Auto-gain against a slowly falling peak so a quiet mic
  // and a loud loopback both move; fast attack, slower release.
  let root;
  let ripples;
  let peak = 0.004;
  let smooth = 0;
  let lastFast = 0;
  let lastBeat = 0;
  function feed(raw) {
    if (!root) return;
    peak = Math.max(raw, peak * 0.985, 0.004);
    const v = raw < 0.0008 ? 0 : Math.min(1, raw / peak) ** 2;
    // A sudden jump is a beat: ripples spawn a ring on it.
    const now = performance.now();
    if (v > 0.6 && v - smooth > 0.3 && now - lastBeat > 420) {
      lastBeat = now;
      if (ripples) ring();
    }
    smooth = v > smooth ? v : smooth * 0.72 + v * 0.28;
    root.style.setProperty("--p", smooth.toFixed(3));
  }
  let flip = 0;
  function ring() {
    if (ripples.childElementCount >= 5) return;
    const el = document.createElement("i");
    el.style.setProperty("--c", `var(--c${(flip++ % 3) + 1})`);
    el.addEventListener("animationend", () => el.remove(), { once: true });
    ripples.appendChild(el);
  }

  $effect(() => {
    invoke("set_vibe", { on: live });
    if (!live && root) {
      smooth = 0;
      root.style.setProperty("--p", "0");
    }
  });
  // Fallback when the fast feed is quiet (e.g. capture failed): the 4 Hz snapshot level.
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

  const BARS = [0.55, 0.8, 0.65, 1, 0.75, 0.9, 0.6, 0.85, 0.5];
</script>

<div class="ambient" class:on={active} class:still={!live} class:compact class:reduce bind:this={root} aria-hidden="true">
  {#each [reduce ? "lava" : scene] as k (k)}
    <div class="scene {k}" transition:fade={{ duration: 2000 }}>
      {#if k === "lava"}
        <span class="blob b1"><i></i></span><span class="blob b2"><i></i></span><span class="blob b3"><i></i></span>
      {:else if k === "ripples"}
        <span class="core"></span>
        <div class="rings" bind:this={ripples}></div>
      {:else if k === "aurora"}
        <span class="band a1"><i></i></span><span class="band a2"><i></i></span><span class="band a3"><i></i></span>
      {:else if k === "orbit"}
        <span class="ring r1"><i></i><i></i></span><span class="ring r2"><i></i><i></i><i></i></span><span class="ring r3"><i></i></span>
      {:else}
        <div class="eq">
          {#each BARS as k2, i}<i style="--k:{k2};--t:{90 + ((i * 53) % 260)}ms;--c:var(--c{(i % 3) + 1})"></i>{/each}
        </div>
      {/if}
    </div>
  {/each}
</div>

<style>
  .ambient { position: absolute; inset: 0; pointer-events: none; overflow: hidden; --p: 0; opacity: 0; visibility: hidden; transition: opacity 1.4s ease, visibility 0s 1.4s; }
  .ambient.on { opacity: 1; visibility: visible; transition: opacity 1.4s ease, visibility 0s; }
  .scene { position: absolute; inset: 0; }
  .still *, .still :global(*) { animation-play-state: paused !important; }
  .scene :is(span, i, div) { will-change: transform, opacity; }
  /* Cover colour as a soft round glow, without a blur filter. */
  .blob i, .core, .ring i { background: radial-gradient(circle, color-mix(in srgb, var(--c) 80%, transparent) 0%, color-mix(in srgb, var(--c) 28%, transparent) 42%, transparent 70%); }

  /* Lava: big soft blobs that drift and swell. */
  .blob { position: absolute; width: 62%; aspect-ratio: 1; animation: float 26s ease-in-out infinite alternate; }
  .blob i { position: absolute; inset: 0; border-radius: 50%; opacity: calc(0.5 + var(--p) * 0.3); transform: scale(calc(0.9 + var(--p) * var(--amp))); transition: transform 90ms linear, opacity 90ms linear; }
  .b1 { --c: var(--c1); --amp: 0.35; left: 38%; top: 2%; }
  .b2 { --c: var(--c2); --amp: 0.25; left: 4%; top: 34%; width: 70%; animation-duration: 33s; animation-delay: -9s; }
  .b3 { --c: var(--c3); --amp: 0.45; left: 46%; top: 44%; width: 44%; animation-duration: 21s; animation-delay: -4s; }
  @keyframes float { 50% { transform: translate(-8%, 6%); } 100% { transform: translate(6%, -5%); } }

  /* Ripples: a breathing core; each beat sends out a ring. */
  .core { position: absolute; left: 62%; top: 52%; width: 34%; aspect-ratio: 1; translate: -50% -50%; --c: var(--c1); border-radius: 50%; opacity: calc(0.55 + var(--p) * 0.35); transform: scale(calc(0.85 + var(--p) * 0.3)); transition: transform 90ms linear, opacity 90ms linear; }
  .rings { position: absolute; left: 62%; top: 52%; width: 0; height: 0; }
  .rings :global(i) { position: absolute; left: 0; top: 0; width: 60px; height: 60px; margin: -30px 0 0 -30px; border-radius: 50%; border: 1.5px solid color-mix(in srgb, var(--c) 75%, white 10%); box-shadow: 0 0 18px color-mix(in srgb, var(--c) 50%, transparent); animation: ripple 3.4s cubic-bezier(0.2, 0.6, 0.3, 1) forwards; }
  @keyframes ripple { from { transform: scale(0.4); opacity: 0.8; } to { transform: scale(7); opacity: 0; } }

  /* Aurora: wide soft bands that sway slowly and brighten with the music. */
  .band { position: absolute; left: -20%; width: 140%; height: 38%; animation: sway 22s ease-in-out infinite alternate; }
  .band i { position: absolute; inset: 0; border-radius: 50%; background: radial-gradient(ellipse at center, color-mix(in srgb, var(--c) 70%, transparent) 0%, transparent 70%); opacity: calc(0.4 + var(--p) * 0.45); transform: scaleY(calc(0.8 + var(--p) * var(--amp))); transition: transform 120ms linear, opacity 120ms linear; }
  .a1 { --c: var(--c1); --amp: 0.5; top: 8%; rotate: -12deg; }
  .a2 { --c: var(--c2); --amp: 0.35; top: 34%; rotate: 8deg; animation-duration: 29s; animation-delay: -7s; }
  .a3 { --c: var(--c3); --amp: 0.6; top: 58%; rotate: -5deg; animation-duration: 17s; animation-delay: -3s; }
  @keyframes sway { to { transform: translateX(8%) translateY(-6%); } }

  /* Orbit: glowing dots circling slowly; they swell with the music. */
  .ring { position: absolute; left: 60%; top: 50%; aspect-ratio: 1; translate: -50% -50%; animation: spin 48s linear infinite; }
  .r1 { width: 40%; } .r2 { width: 70%; animation-duration: 74s; animation-direction: reverse; } .r3 { width: 100%; animation-duration: 110s; }
  .ring i { position: absolute; width: 16%; aspect-ratio: 1; left: 42%; top: -8%; border-radius: 50%; --c: var(--c1); opacity: calc(0.6 + var(--p) * 0.4); transform: scale(calc(0.8 + var(--p) * 0.9)); transition: transform 90ms linear, opacity 90ms linear; }
  .r2 i { --c: var(--c3); width: 10%; } .r3 i { --c: var(--c2); width: 8%; }
  .ring i:nth-child(2) { left: auto; right: -5%; top: 55%; } .ring i:nth-child(3) { left: 0; top: 70%; }
  @keyframes spin { to { rotate: 360deg; } }

  /* Bars: soft rounded bars; each follows the music at its own pace. */
  .eq { position: absolute; right: 8%; bottom: 14%; width: 48%; height: 46%; display: flex; align-items: flex-end; gap: 6%; opacity: 0.75; }
  .eq i { flex: 1; height: 100%; border-radius: 999px; background: linear-gradient(to top, color-mix(in srgb, var(--c) 85%, transparent), color-mix(in srgb, var(--c) 20%, transparent)); transform-origin: bottom; transform: scaleY(calc(0.08 + var(--p) * var(--k) * 0.92)); transition: transform var(--t) ease-out; }

  .compact .blob, .compact .core { width: auto; height: 170%; top: -35%; }
  .compact .core { top: 50%; height: 120%; }
  .compact .eq { height: 70%; bottom: 15%; right: 3%; width: 24%; gap: 5%; }
  .compact .ring { width: auto; } .compact .r1 { height: 80%; } .compact .r2 { height: 150%; } .compact .r3 { height: 220%; }
  .compact .band { height: 70%; }
  .compact .a1 { top: -15%; } .compact .a2 { top: 20%; } .compact .a3 { top: 50%; }

  .reduce .blob i, .reduce .blob { animation: none; transition: none; }
</style>
