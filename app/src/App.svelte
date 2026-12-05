<script>
  import { onMount } from "svelte";
  import { invoke, onState, onOpenSettings, windowAction, isPreview } from "./lib/bridge.js";
  import Lyrics from "./Lyrics.svelte";
  import Vibes from "./Vibes.svelte";
  import Ambient from "./Ambient.svelte";
  import Settings from "./Settings.svelte";

  let s = $state(null);
  // Local clock: the last reported position and when we got it.
  let base = { pos: 0, t: 0, rate: 0 };
  let pos = $state(0);
  let hover = $state(false);
  let hideTimer;
  let settingsOpen = $state(false);

  onMount(() => {
    let un;
    onState((next) => {
      s = next;
      if (next.position != null) base = { pos: next.position, t: performance.now(), rate: next.rate };
      const c = next.palette?.colors;
      const root = document.documentElement.style;
      if (c?.length >= 3) {
        root.setProperty("--c1", c[0]);
        root.setProperty("--c2", c[1]);
        root.setProperty("--c3", c[2]);
      }
    }).then((u) => (un = u));
    let unSettings;
    onOpenSettings(openSettings).then((u) => (unSettings = u));
    let raf;
    const frame = (now) => {
      pos = base.pos + (base.rate * (now - base.t)) / 1000;
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(raf);
      un?.();
      unSettings?.();
    };
  });

  const phase = $derived(s?.phase ?? "listening");
  const lines = $derived(s?.lyrics?.synced ?? []);
  const synced = $derived(lines.length > 0);
  const compact = $derived(!!s?.compact);
  const mac = $derived(s?.platform === "macos");
  // A song is on screen, so "listen again" has something to replace.
  const hasSong = $derived((phase === "synced" || phase === "paused") && !!s?.track);
  const noLyrics = $derived(hasSong && !synced && !s?.lyrics?.plain && !s?.lyricsLoading);
  // True during a long instrumental stretch of synced lyrics (set by Lyrics).
  let lyricsQuiet = $state(false);
  // Media-session-only mode: nothing is heard, the player alone names the song.
  const listens = $derived((s?.detection ?? "auto") !== "media-session");
  const permissionProblem = $derived(/allowed|permission/i.test(s?.problem ?? ""));

  function openSettings() {
    // The sheet needs the full window.
    if (s?.compact) invoke("set_compact", { compact: false });
    settingsOpen = true;
  }
  function nudge(d) {
    invoke("nudge", { deltaMs: d });
  }
  function keydown(e) {
    if (e.key === "[") nudge(-50);
    if (e.key === "]") nudge(50);
    if (settingsOpen) return;
    if ((e.key === "r" || e.key === "R") && hasSong && listens && !e.ctrlKey && !e.metaKey && !e.altKey) invoke("retry");
  }
  function wake() {
    hover = true;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => (hover = false), 2200);
  }
  const fmtNudge = (ms) => (ms === 0 ? "In time" : `${ms > 0 ? "+" : "−"}${(Math.abs(ms) / 1000).toFixed(2)} s`);
</script>

<svelte:window onkeydown={keydown} />

<!-- The window itself is the drag surface in compact mode, and hovering it reveals the controls. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<main
  class:compact
  class:mac
  class:awake={hover}
  class:still={phase === "paused"}
  onmousemove={wake}
  onmousedown={(e) => compact && e.button === 0 && !e.target.closest("button") && windowAction("drag")}
  onmouseleave={() => (hover = false)}
>
  <div class="glow" aria-hidden="true"><i></i><i></i><i></i></div>

  <header data-tauri-drag-region>
    {#if s?.track}
      <div class="now" data-tauri-drag-region>
        {#if s.track.coverUrl}<img src={s.track.coverUrl} alt="" />{/if}
        <div data-tauri-drag-region>
          <div class="title" data-tauri-drag-region>{s.track.title}</div>
          <div class="artist" data-tauri-drag-region>{s.track.artist}</div>
        </div>
      </div>
    {/if}
    {#if !mac}
      <div class="caption">
        <button onclick={() => windowAction("minimize")} aria-label="Minimise">
          <svg viewBox="0 0 10 10"><path d="M1 5h8" /></svg>
        </button>
        <button onclick={() => windowAction("close")} aria-label="Hide window">
          <svg viewBox="0 0 10 10"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" /></svg>
        </button>
      </div>
    {/if}
  </header>

  <section class="stage">
    {#if hasSong}
      <Ambient active={noLyrics || (synced && lyricsQuiet)} paused={phase === "paused"} {compact} level={s?.level ?? 0} song={s.track.title} />
    {/if}
    {#if (phase === "synced" || phase === "paused") && synced}
      <Lyrics {lines} {pos} {compact} bind:ambient={lyricsQuiet} />
    {:else if (phase === "synced" || phase === "paused") && s?.lyrics?.plain}
      <div class="plain">
        <p class="note">These lyrics aren't timed, so they won't scroll by themselves.</p>
        {#each s.lyrics.plain.split("\n") as l}<p>{l || " "}</p>{/each}
      </div>
    {:else if (phase === "synced" || phase === "paused") && s?.lyricsLoading}
      <div class="center"><div class="wave busy"><i></i><i></i><i></i><i></i><i></i></div></div>
    {:else if phase === "synced" || phase === "paused"}
      <Vibes track={s?.track} instrumental={!!s?.lyrics?.instrumental} {compact} />
    {:else if phase === "notFound"}
      <div class="center">
        <p class="lead">Couldn't find this song</p>
        <p class="sub why">It may be too new, too rare, or too quiet to recognise.</p>
        <button class="pill" onclick={() => invoke("retry")}>Try again</button>
      </div>
    {:else}
      <div class="center">
        <div class="wave" class:busy={phase === "identifying"} style="--lvl:{Math.min(1, (s?.level ?? 0) * 8)}">
          <i></i><i></i><i></i><i></i><i></i>
        </div>
        <p class="lead">{phase === "identifying" ? "Listening closely…" : "Play something"}</p>
        {#if !listens && mac}
          <p class="sub">macOS doesn't tell apps what's playing. Choose Automatic to use Cadence here.</p>
          <button class="pill" onclick={openSettings}>Song detection…</button>
        {:else if !listens}
          <p class="sub">Cadence follows what your music player reports.</p>
        {:else}
          <p class="sub">
            {s?.input === "microphone" ? "Listening to the music around you." : "Cadence follows whatever this computer is playing."}
          </p>
        {/if}
      </div>
    {/if}
  </section>

  {#if s?.listenNotice && !settingsOpen}
    <div class="problem notice">
      <span class="msg">If your player doesn't say what's playing, Cadence can listen and identify the song with SongRec, an unofficial Shazam client. Change this anytime.</span>
      <span class="row">
        <button class="link" onclick={() => invoke("set_detection", { mode: "media-session", auddToken: null })}>Player only</button>
        <button class="link" onclick={() => invoke("dismiss_notice")}>Got it</button>
      </span>
    </div>
  {/if}

  {#if s?.problem}
    <div class="problem" title={s.problem}>
      {s.problem}
      {#if permissionProblem}<button class="link" onclick={() => invoke("open_privacy_settings")}>Open privacy settings</button>{/if}
    </div>
  {/if}

  <footer class="controls">
    {#if synced && !compact}
      <div class="nudge" title="Shift timing ([ and ] keys)">
        <button onclick={() => nudge(-50)} aria-label="Lyrics later">−</button>
        <span>{fmtNudge(s?.nudgeMs ?? 0)}</span>
        <button onclick={() => nudge(50)} aria-label="Lyrics earlier">+</button>
      </div>
    {/if}
    {#if hasSong && listens}
      <button class="icon" onclick={() => invoke("retry")} aria-label="Listen again" title="Wrong song or out of sync? Listen again (R)">
        <svg viewBox="0 0 16 16"><path d="M13.5 8A5.5 5.5 0 1 1 11.9 4.1M13.5 1.8v2.8h-2.8" /></svg>
      </button>
    {/if}
    {#if !compact}
      <button class="icon" onclick={openSettings} aria-label="Song detection" title="Song detection">
        <svg viewBox="0 0 16 16"><path d="M2 4.5h7M12 4.5h2M2 11.5h2M7 11.5h7" /><circle cx="10.5" cy="4.5" r="1.5" /><circle cx="5.5" cy="11.5" r="1.5" /></svg>
      </button>
    {/if}
    <button class="icon" class:on={s?.pinned} onclick={() => invoke("set_pinned", { pinned: !s?.pinned })} aria-label="Keep on top" title="Keep on top">
      <svg viewBox="0 0 16 16"><path d="M10 2l4 4-3 1-2.5 2.5L9 13l-6-6 3.5-.5L9 4z M3 13l3-3" /></svg>
    </button>
    <button class="icon" class:on={compact} onclick={() => invoke("set_compact", { compact: !compact })} aria-label={compact ? "Full window" : "Compact"} title={compact ? "Full window" : "Compact"}>
      {#if compact}
        <svg viewBox="0 0 16 16"><path d="M3 6V3h3M13 10v3h-3M3 3l4 4M13 13l-4-4" /></svg>
      {:else}
        <svg viewBox="0 0 16 16"><path d="M7 3v4H3M9 13V9h4M7 7L3 3M9 9l4 4" /></svg>
      {/if}
    </button>
  </footer>
  {#if settingsOpen}<Settings {s} onclose={() => (settingsOpen = false)} />{/if}
  {#if isPreview && !new URLSearchParams(location.search).has("shot")}<div class="previewtag">Preview</div>{/if}
</main>

<style>
  main {
    position: relative;
    height: 100%;
    overflow: hidden;
    border-radius: 12px;
    background: color-mix(in srgb, var(--base) 88%, transparent);
    display: flex;
    flex-direction: column;
  }
  main.mac { border-radius: 0; }

  /* The one bold thing: a slow, blurred field of the cover's colours. */
  .glow { position: absolute; inset: -30%; filter: blur(70px) saturate(1.25); opacity: 0.8; pointer-events: none; }
  .glow i { position: absolute; width: 70%; height: 70%; border-radius: 50%; mix-blend-mode: screen; transition: background 2.5s ease; }
  .glow i:nth-child(1) { background: var(--c1); left: 0; top: 5%; animation: drift1 38s ease-in-out infinite alternate; }
  .glow i:nth-child(2) { background: var(--c2); right: 0; bottom: 0; animation: drift2 46s ease-in-out infinite alternate; }
  .glow i:nth-child(3) { background: var(--c3); left: 30%; top: 35%; width: 45%; height: 45%; opacity: 0.55; animation: drift3 52s ease-in-out infinite alternate; }
  main::after { content: ""; position: absolute; inset: 0; background: linear-gradient(180deg, rgba(10, 4, 12, 0.25), rgba(10, 4, 12, 0.5)); pointer-events: none; }
  @keyframes drift1 { to { transform: translate(18%, 14%) scale(1.1); } }
  @keyframes drift2 { to { transform: translate(-16%, -10%) scale(0.9); } }
  @keyframes drift3 { to { transform: translate(-20%, 18%) scale(1.2); } }
  .still .glow i { animation-play-state: paused; }

  header { position: relative; z-index: 2; display: flex; align-items: center; min-height: 64px; padding: 18px 24px 6px 32px; }
  .mac header { padding-left: 32px; padding-top: 34px; }
  .now { display: flex; align-items: center; gap: 12px; min-width: 0; animation: rise 0.6s ease both; }
  .now img { width: 40px; height: 40px; border-radius: 6px; box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35); }
  .title { font-size: 14px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .artist { font-size: 13px; color: var(--ink-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  @keyframes rise { from { opacity: 0; transform: translateY(4px); } }

  .caption { margin-left: auto; display: flex; gap: 2px; opacity: 0; transition: opacity 0.2s; }
  .awake .caption, .caption:focus-within { opacity: 1; }
  .caption button { width: 30px; height: 26px; border: 0; border-radius: 6px; background: transparent; display: grid; place-items: center; cursor: default; }
  .caption button:hover { background: rgba(255, 255, 255, 0.14); }
  .caption svg { width: 10px; height: 10px; stroke: currentColor; stroke-width: 1.1; fill: none; }

  .stage { position: relative; z-index: 1; flex: 1; min-height: 0; }
  .center { height: 100%; display: flex; flex-direction: column; align-items: flex-start; justify-content: center; padding: 0 32px 64px; gap: 6px; }
  .lead { margin: 14px 0 0; font-size: 26px; font-weight: 700; letter-spacing: -0.01em; }
  .sub { margin: 0; font-size: 14px; color: var(--ink-2); max-width: 30ch; line-height: 1.45; }
  .pill { margin-top: 16px; padding: 8px 18px; border: 0; border-radius: 999px; background: rgba(255, 255, 255, 0.18); font-size: 14px; font-weight: 600; cursor: pointer; }
  .pill:hover { background: rgba(255, 255, 255, 0.26); }

  .wave { display: flex; align-items: center; gap: 5px; height: 36px; }
  .wave i { width: 5px; border-radius: 3px; background: var(--ink); height: calc(8px + var(--lvl, 0) * 26px); opacity: 0.85; animation: breathe 2.6s ease-in-out infinite; transition: height 0.2s; }
  .wave i:nth-child(2) { animation-delay: 0.2s; } .wave i:nth-child(3) { animation-delay: 0.4s; }
  .wave i:nth-child(4) { animation-delay: 0.6s; } .wave i:nth-child(5) { animation-delay: 0.8s; }
  .wave.busy i { animation: pulse 0.9s ease-in-out infinite; }
  @keyframes breathe { 50% { transform: scaleY(1.5); opacity: 0.55; } }
  @keyframes pulse { 0%, 100% { transform: scaleY(0.6); } 50% { transform: scaleY(2.4); } }

  .plain { height: 100%; overflow-y: auto; padding: 8px 32px 64px; user-select: text; -webkit-mask: linear-gradient(transparent, #000 4%, #000 88%, transparent); mask: linear-gradient(transparent, #000 4%, #000 88%, transparent); }
  .plain p { margin: 0 0 8px; font-size: 22px; font-weight: 700; line-height: 1.22; color: rgba(255, 255, 255, 0.86); }
  .plain .note { font-size: 13px; font-weight: 500; color: var(--ink-2); margin: 4px 0 18px; }

  .problem { position: relative; z-index: 3; margin: 0 20px 8px; padding: 10px 14px; border-radius: 10px; background: rgba(0, 0, 0, 0.35); font-size: 13px; line-height: 1.4; }
  /* Clear of the controls, which appear on hover. */
  main:not(.compact) .notice { margin-bottom: 54px; }
  .notice .row { display: flex; gap: 14px; margin-top: 6px; }
  .notice .link { padding: 0; }
  /* Compact: the message clamps to the banner's two lines, the buttons sit beside it. */
  .compact .problem.notice { display: flex; gap: 10px; align-items: center; -webkit-line-clamp: unset; line-clamp: unset; }
  .compact .notice .msg { flex: 1; min-width: 0; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; overflow: hidden; }
  .compact .notice .row { flex-direction: column; gap: 0; margin: 0; white-space: nowrap; }
  .link { border: 0; background: none; padding: 0 0 0 6px; text-decoration: underline; cursor: pointer; font-size: 13px; }

  .controls { position: absolute; z-index: 3; right: 14px; bottom: 14px; display: flex; gap: 6px; align-items: center; opacity: 0; transform: translateY(4px); transition: opacity 0.25s, transform 0.25s; }
  .awake .controls, .controls:focus-within { opacity: 1; transform: none; }
  .icon { width: 32px; height: 32px; border: 0; border-radius: 50%; background: rgba(0, 0, 0, 0.3); display: grid; place-items: center; cursor: pointer; }
  .icon:hover { background: rgba(0, 0, 0, 0.45); }
  .icon.on { background: rgba(255, 255, 255, 0.9); color: #1b1b1f; }
  .icon svg { width: 15px; height: 15px; fill: none; stroke: currentColor; stroke-width: 1.4; stroke-linecap: round; stroke-linejoin: round; }
  .nudge { display: flex; align-items: center; height: 32px; border-radius: 999px; background: rgba(0, 0, 0, 0.3); font-size: 12px; font-variant-numeric: tabular-nums; }
  .nudge span { min-width: 62px; text-align: center; color: var(--ink-2); }
  .nudge button { width: 30px; height: 32px; border: 0; background: none; font-size: 16px; cursor: pointer; border-radius: 999px; }
  .nudge button:hover { background: rgba(255, 255, 255, 0.12); }

  .compact header { display: none; }
  /* Compact: one short line of status, clear of the controls on the right. */
  .compact .center { justify-content: center; padding: 0 154px 0 24px; gap: 2px; }
  .compact .lead, .compact .sub { max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .compact .lead { margin: 0; font-size: 19px; }
  .compact .sub { font-size: 13px; }
  .compact .pill { margin-top: 6px; padding: 4px 12px; font-size: 12px; }
  .compact .wave { display: none; }
  .compact .plain { padding: 10px 154px 10px 24px; }
  .compact .plain p { font-size: 17px; margin-bottom: 4px; }
  .compact .plain .note { display: none; }
  .compact .why { display: none; }
  .compact .plain p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* Wraps to a second line rather than cutting the message off. */
  .compact .problem { position: absolute; left: 12px; right: 154px; top: 8px; margin: 0; padding: 3px 10px; font-size: 12px; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; line-clamp: 2; overflow: hidden; background: rgba(0, 0, 0, 0.45); }
  .compact .controls { bottom: 50%; transform: translateY(50%); }

  .previewtag { position: absolute; left: 12px; bottom: 10px; z-index: 4; font-size: 11px; color: var(--ink-3); }

  @media (prefers-reduced-motion: reduce) {
    .glow i, .wave i { animation: none !important; }
  }
</style>
