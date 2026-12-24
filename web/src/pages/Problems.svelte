<script>
  // What went wrong outside a page (refresh, notifications, backups, yt-dlp, Jellyfin), newest first; what is
  // known to work again says so. Opening the page marks them seen (the top bar's badge counts the unseen). Admins only.
  import { onMount } from "svelte";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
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
  const open = $derived(list?.filter((p) => !p.solved_at).length ?? 0);
  const when = (at) => ago(new Date(at * 1000).toISOString());
</script>

<Head title="Problems" n={open || null}><button class="tk-btn" onclick={load}><Icon name="refresh" size={16} />Reload</button></Head>
<p class="tk-hint">What failed in the background, the newest 200: downloads stopped by YouTube, refreshes, notifications, backups,
  Jellyfin, subtitles. The server's log has the same lines.</p>

{#if error}
  <p class="tk-error">The list could not be loaded: {error}</p>
{:else if list === null}
  <p class="tk-empty">Loading…</p>
{:else if !list.length}
  <p class="tk-empty"><Icon name="check" size={34} />Nothing has gone wrong.</p>
{:else}
  <ul class="tk-problems">
    {#each list as p (p.seq)}
      <li>
        <div class="tk-job-head"><span class="tk-pill">{p.source}</span>{#if p.solved_at}<span class="tk-pill ok" title={new Date(p.solved_at * 1000).toLocaleString()}><Icon name="check" size={14} />Solved {when(p.solved_at)}</span>{/if}{#if p.count > 1}<span class="tk-sub" title={`first ${new Date(p.first_at * 1000).toLocaleString()}`}>×{p.count} since {when(p.first_at)}</span>{/if}<time class="tk-sub" title={new Date(p.at * 1000).toLocaleString()}>{when(p.at)}</time></div>
        <div class="text">{p.text}</div>
        {#if p.detail.length}
          <details><summary>{p.detail.length} more {p.detail.length === 1 ? "line" : "lines"}</summary><pre>{p.detail.join("\n")}</pre></details>
        {/if}
      </li>
    {/each}
  </ul>
{/if}
