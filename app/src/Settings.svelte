<script>
  import { invoke } from "./lib/bridge.js";

  let { s, onclose } = $props();

  const mac = $derived(s?.platform === "macos");
  const MODES = $derived([
    {
      id: "media-session",
      name: "Media session only",
      what: mac
        ? "Reads what your player reports to the system. Nothing is recorded. macOS doesn't share this with apps, so on a Mac this mode can't see what's playing."
        : "Reads the song and position your player reports to the system. Nothing is recorded or sent anywhere except the title and artist, to LRCLIB.",
    },
    {
      id: "shazam",
      name: "Listen + SongRec (unofficial Shazam)",
      what: "Sends a short audio fingerprint to Shazam's servers through an unofficial API, and the matched song's id to Apple's public lookup. May stop working at any time.",
    },
    {
      id: "audd",
      name: "Listen + AudD (your own API key)",
      what: "Sends a few seconds of audio to AudD, a paid service, with your key. The key stays on this computer.",
    },
  ]);

  let mode = $state(s?.detection ?? "media-session");
  let key = $state("");
  let error = $state("");
  let saving = $state(false);
  const needsKey = $derived(mode === "audd" && !s?.auddKey && !key.trim());

  async function save() {
    error = "";
    saving = true;
    try {
      await invoke("set_detection", { mode, auddToken: key.trim() ? key.trim() : null });
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }
  function keydown(e) {
    if (e.key === "Escape") onclose();
  }
</script>

<svelte:window onkeydown={keydown} />

<div class="sheet" role="dialog" aria-modal="true" aria-labelledby="detection-title">
  <h2 id="detection-title">Song detection</h2>
  <p class="intro">How Cadence finds out what's playing. Lyrics always come from LRCLIB.</p>

  <div class="modes" role="radiogroup" aria-labelledby="detection-title">
    {#each MODES as m}
      <label class="mode" class:on={mode === m.id}>
        <input type="radio" name="mode" value={m.id} bind:group={mode} />
        <span class="dot" aria-hidden="true"></span>
        <span class="text">
          <span class="name">{m.name}{#if m.id === "media-session"}<span class="tag">Default</span>{/if}</span>
          <span class="what">{m.what}</span>
          {#if m.id === "audd" && mode === "audd"}
            <input
              class="key"
              type="password"
              autocomplete="off"
              spellcheck="false"
              placeholder={s?.auddKey ? "Key saved · paste a new one to replace it" : "Paste your AudD API key"}
              bind:value={key}
            />
          {/if}
        </span>
      </label>
    {/each}
  </div>

  {#if error}<p class="error" role="alert">{error}</p>{/if}

  <div class="actions">
    <button class="ghost" onclick={onclose}>Cancel</button>
    <button class="pill" onclick={save} disabled={saving || needsKey}>Done</button>
  </div>
</div>

<style>
  .sheet {
    position: absolute;
    inset: 0;
    z-index: 10;
    display: flex;
    flex-direction: column;
    padding: 30px 26px 20px 32px;
    overflow-y: auto;
    background: rgba(14, 8, 16, 0.72);
    backdrop-filter: blur(24px) saturate(1.2);
    -webkit-backdrop-filter: blur(24px) saturate(1.2);
    animation: fade 0.2s ease both;
  }
  @keyframes fade { from { opacity: 0; } }
  h2 { margin: 0; font-size: 22px; font-weight: 700; letter-spacing: -0.01em; }
  .intro { margin: 6px 0 18px; font-size: 13px; color: var(--ink-2); line-height: 1.45; }

  .modes { display: flex; flex-direction: column; gap: 8px; }
  .mode { position: relative; display: flex; gap: 12px; padding: 12px 14px; border-radius: 12px; background: rgba(255, 255, 255, 0.06); cursor: pointer; transition: background 0.15s; }
  .mode:hover { background: rgba(255, 255, 255, 0.1); }
  .mode.on { background: rgba(255, 255, 255, 0.14); }
  .mode > input { position: absolute; opacity: 0; pointer-events: none; }
  .mode:has(> input:focus-visible) { outline: 2px solid rgba(255, 255, 255, 0.85); outline-offset: 2px; }
  .dot { flex: none; width: 16px; height: 16px; margin-top: 1px; border-radius: 50%; border: 1.5px solid var(--ink-3); transition: border 0.15s; }
  .on .dot { border: 5px solid #fff; }
  .text { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .name { font-size: 14px; font-weight: 600; }
  .tag { margin-left: 8px; padding: 1px 7px; border-radius: 999px; background: rgba(255, 255, 255, 0.14); font-size: 11px; font-weight: 500; color: var(--ink-2); vertical-align: 1px; }
  .what { font-size: 12.5px; line-height: 1.45; color: var(--ink-2); }
  .key { margin-top: 6px; padding: 7px 10px; border: 1px solid rgba(255, 255, 255, 0.18); border-radius: 8px; background: rgba(0, 0, 0, 0.3); color: var(--ink); font: inherit; font-size: 13px; user-select: text; }
  .key:focus { outline: none; border-color: rgba(255, 255, 255, 0.6); }

  .error { margin: 12px 0 0; font-size: 13px; color: #ffb4b4; }
  .actions { margin-top: auto; padding-top: 18px; display: flex; justify-content: flex-end; gap: 8px; }
  .pill, .ghost { padding: 8px 18px; border: 0; border-radius: 999px; font-size: 14px; font-weight: 600; cursor: pointer; }
  .pill { background: rgba(255, 255, 255, 0.9); color: #1b1b1f; }
  .pill:hover { background: #fff; }
  .pill:disabled { opacity: 0.45; cursor: default; }
  .ghost { background: transparent; color: var(--ink-2); }
  .ghost:hover { color: var(--ink); background: rgba(255, 255, 255, 0.08); }
</style>
