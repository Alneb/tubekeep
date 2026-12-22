<script>
  // What went wrong outside a page (refresh, notifications, backups, yt-dlp, Jellyfin) since the server started,
  // newest first. Opening the page marks them seen (the top bar's badge counts the unseen). Admins only.
  import { onMount } from "svelte";
  import { get } from "../lib/api.js";
  import { ago } from "../lib/format.js";
  import { markProblemsSeen } from "../lib/tasks.svelte.js";

  let list = $state(null);
  let error = $state(null);

  async function load() {
    try {
      list = await get("/problems");
      error = null;
      markProblemsSeen(list[0]?.seq ?? 0);
    } catch (e) {
      error = e.message;
    }
  }
  onMount(load);
  const when = (at) => ago(new Date(at * 1000).toISOString());
</script>

<div class="tk-section-head">
  <h2>Problems</h2>
  <button class="tk-btn" onclick={load}>Reload</button>
</div>
<p class="tk-hint">What failed in the background since the server last started: downloads stopped by YouTube, refreshes,
  notifications, backups, Jellyfin, subtitles. The server's log keeps the same lines for good.</p>

{#if error}
  <p class="tk-error">The list could not be loaded: {error}</p>
{:else if list === null}
  <p class="tk-empty">Loading…</p>
{:else if !list.length}
  <p class="tk-empty">Nothing has gone wrong since the server started.</p>
{:else}
  <ul class="tk-problems">
    {#each list as p (p.seq)}
      <li>
        <div class="head"><span class="src">{p.source}</span><time title={new Date(p.at * 1000).toLocaleString()}>{when(p.at)}</time>{#if p.count > 1}<span class="tk-sub" title={`first ${new Date(p.first_at * 1000).toLocaleString()}`}>×{p.count} since {when(p.first_at)}</span>{/if}</div>
        <div class="text">{p.text}</div>
        {#if p.detail.length}
          <details><summary>{p.detail.length} more {p.detail.length === 1 ? "line" : "lines"}</summary><pre>{p.detail.join("\n")}</pre></details>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .tk-problems { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; max-width: 980px; }
  .tk-problems li { background: var(--card-bg); border-radius: 10px; padding: 10px 14px; }
  .head { display: flex; gap: 10px; align-items: baseline; font-size: 12px; opacity: 0.75; }
  .src { font-weight: 600; text-transform: uppercase; letter-spacing: 0.04em; }
  .text { margin-top: 2px; overflow-wrap: anywhere; }
  details { margin-top: 6px; font-size: 12px; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; margin: 6px 0 0; opacity: 0.85; }
</style>
