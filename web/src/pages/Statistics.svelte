<script>
  // The library in numbers: GET /api/v1/stats/library. Sizes and codecs cover the files whose details the
  // upkeep pass has read; the page says so while it is not done.
  import { onMount } from "svelte";
  import { get, post } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import { hours } from "../lib/format.js";
  import { bytes, codecName } from "../lib/mediainfo.js";

  let s = $state(null);
  let error = $state("");
  onMount(async () => {
    try {
      s = await get("/stats/library");
    } catch (e) {
      error = e.message;
    }
  });
  const pct = (a, b) => (b ? Math.round((a / b) * 100) : 0);
  const share = (a, b) => (b ? `${pct(a, b)} %` : "–");
  const withFile = $derived(s ? s.videos - s.without_file : 0);

  // Big files (administrators): kept files above a resolution, downloaded again smaller; only the media file changes.
  let big = $state(null);
  let crit = $state({ above: 1080, min_gib: 2, min_minutes: 0 });
  let bigMsg = $state(null);
  const query = () => `above=${crit.above}&min_gib=${crit.min_gib}&min_minutes=${crit.min_minutes}`;
  async function findBig() {
    try {
      big = await get(`/files/big?${query()}`);
      bigMsg = null;
    } catch (e) {
      bigMsg = { text: e.message, bad: true };
    }
  }
  async function queueBig() {
    const n = big.files.filter((f) => !f.queued).length;
    if (!confirm(`Download ${n} videos again at most ${big.above}p? Each new file takes the old one's place once it is in; subtitles, comments and history stay.`)) return;
    try {
      const r = await post(`/files/big?${query()}`);
      bigMsg = { text: `${r.queued} queued: they download one at a time, at the queue's usual pace (Downloads).`, bad: false };
      await findBig();
    } catch (e) {
      bigMsg = { text: e.message, bad: true };
    }
  }
  onMount(() => {
    if (session.me?.admin) findBig();
  });
</script>

{#snippet table(title, rows, total, name = (k) => k)}
  <section class="tk-card-box">
    <h3>{title}</h3>
    <table class="tk-ntable">
      <thead><tr><th></th><th>Videos</th><th>Size</th><th>Hours</th><th class="w"></th></tr></thead>
      <tbody>
        {#each rows as r (r.key)}
          <tr><td>{name(r.key)}</td><td>{r.videos.toLocaleString()}</td><td>{bytes(r.bytes)}</td><td>{hours(r.seconds)}</td>
            <td class="w"><div class="bar" title={share(r.bytes, total)}><i style:width={`${pct(r.bytes, total)}%`}></i></div></td></tr>
        {/each}
      </tbody>
    </table>
  </section>
{/snippet}

<div class="tk-section-head"><h2>Statistics</h2></div>
{#if error}
  <p class="tk-error">The numbers could not be loaded: {error}</p>
{:else if !s}
  <p class="tk-empty">Loading…</p>
{:else}
  <div class="tk-tiles">
    <div><b>{s.videos.toLocaleString()}</b><span>videos</span></div>
    <div><b>{hours(s.seconds)}</b><span>to watch</span></div>
    <div><b>{bytes(s.bytes)}</b><span>on disk{s.files_read < withFile ? " so far" : ""}</span></div>
    <div><b>{share(s.with_subtitles, s.videos)}</b><span>with subtitles</span></div>
    <div><b>{share(s.with_comments, s.videos)}</b><span>with comments</span></div>
  </div>
  {#if s.files_read < withFile}
    <p class="tk-hint">Sizes and codecs cover {s.files_read.toLocaleString()} of {withFile.toLocaleString()} files so far: the background job “File details” is still reading them (<a href="/background">Background</a>).</p>
  {/if}
  {#if s.without_file}<p class="tk-hint">{s.without_file.toLocaleString()} videos have no media file (only their metadata is kept).</p>{/if}

  <div class="tk-stats-grid">
    {@render table("Video codec", s.video_codecs, s.bytes, codecName)}
    {@render table("Resolution", s.resolutions, s.bytes)}
    {@render table("Audio codec", s.audio_codecs, s.bytes, codecName)}
    {@render table("Container", s.containers, s.bytes, (k) => k.toUpperCase())}
    {@render table("Uploaded in", s.years, s.bytes)}
    <section class="tk-card-box">
      <h3>Biggest channels</h3>
      <table class="tk-ntable">
        <thead><tr><th></th><th>Videos</th><th>Size</th><th>Hours</th><th class="w"></th></tr></thead>
        <tbody>
          {#each s.channels as c (c.id)}
            <tr><td><a href={`/channel/${c.id}`}>{c.name}</a></td><td>{c.videos.toLocaleString()}</td><td>{bytes(c.bytes)}</td><td>{hours(c.seconds)}</td>
              <td class="w"><div class="bar" title={share(c.bytes, s.bytes)}><i style:width={`${pct(c.bytes, s.bytes)}%`}></i></div></td></tr>
          {/each}
        </tbody>
      </table>
    </section>
    <section class="tk-card-box">
      <h3>Subtitles</h3>
      <p class="tk-sub">{s.with_subtitles.toLocaleString()} videos have subtitles ({s.with_manual_subtitles.toLocaleString()} written by people), {s.subtitle_tracks.toLocaleString()} tracks in all.
        {#if s.missing.videos}{s.missing.videos.toLocaleString()} videos still lack {s.missing.tracks.toLocaleString()} tracks the settings want{s.missing.slow ? ` (${s.missing.slow.toLocaleString()} older ones in the slow lane)` : ""}; the nightly refresh brings them.{/if}</p>
      <table class="tk-ntable">
        <thead><tr><th>Language</th><th>By people</th><th>Automatic</th><th class="w"></th></tr></thead>
        <tbody>
          {#each s.languages as l (l.lang)}
            <tr><td>{l.lang}</td><td>{l.manual.toLocaleString()}</td><td>{l.auto.toLocaleString()}</td>
              <td class="w"><div class="bar" title={share(l.manual + l.auto, s.videos)}><i style:width={`${pct(l.manual + l.auto, s.videos)}%`}></i></div></td></tr>
          {/each}
        </tbody>
      </table>
    </section>
    {#if session.me?.admin}
      <section class="tk-card-box tk-big">
        <h3>Big files</h3>
        <p class="tk-sub">Kept files above a resolution, downloaded again smaller: only the media file changes (the smaller side counts, so a portrait 1080×1920 video is 1080p).</p>
        <form class="tk-inline" onsubmit={(e) => (e.preventDefault(), findBig())}>
          <label>above <select class="tk-input" bind:value={crit.above}>{#each [720, 1080, 1440] as h}<option value={h}>{h}p</option>{/each}</select></label>
          <label>bigger than <input class="tk-input tk-num" type="number" min="0" step="0.5" bind:value={crit.min_gib} /> GiB</label>
          <label>at least <input class="tk-input tk-num" type="number" min="0" bind:value={crit.min_minutes} /> min</label>
          <button class="tk-btn">Find</button>
        </form>
        {#if big}
          <p class="tk-sub">{big.files.length.toLocaleString()} files, {bytes(big.bytes)}{big.unread ? ` (${big.unread.toLocaleString()} files not read yet are not counted)` : ""}.</p>
          {#if big.files.length}
            <table class="tk-ntable">
              <tbody>
                {#each big.files.slice(0, 12) as f (f.id)}
                  <tr><td><a href={`/watch/${f.id}`}>{f.title}</a> <span class="tk-sub">{f.channel_name}</span></td><td>{f.res}p</td><td>{hours(f.seconds)}</td><td>{bytes(f.bytes)}</td><td>{f.queued ? "queued" : ""}</td></tr>
                {/each}
              </tbody>
            </table>
            {#if big.files.length > 12}<p class="tk-sub">… and {(big.files.length - 12).toLocaleString()} more.</p>{/if}
            <button class="tk-btn primary" disabled={!big.files.some((f) => !f.queued)} onclick={queueBig}>Download them again at most {big.above}p</button>
          {/if}
        {/if}
        {#if bigMsg}<p class={bigMsg.bad ? "tk-error" : "tk-ok"}>{bigMsg.text}</p>{/if}
      </section>
    {/if}
    <section class="tk-card-box">
      <h3>Comments and chat</h3>
      <p class="tk-sub">{s.with_comments.toLocaleString()} videos with kept comments{s.missing.videos_without_comments ? `; ${s.missing.videos_without_comments.toLocaleString()} more show comments on YouTube that are not kept yet` : ""}. {s.with_live_chat.toLocaleString()} streams with their live chat.</p>
    </section>
  </div>
{/if}

<style>
  .tk-tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(9rem, 1fr)); gap: 8px; margin-bottom: 12px; max-width: 60rem; }
  .tk-tiles div { background: var(--card-bg); border-radius: 10px; padding: 12px 14px; display: grid; }
  .tk-tiles b { font-size: 1.4rem; color: var(--heading); font-weight: 600; }
  .tk-tiles span { font-size: 12px; color: var(--txt-dim); }
  .tk-stats-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(24rem, 1fr)); gap: 8px; max-width: 80rem; }
  .tk-stats-grid section { margin: 0; }
  .tk-ntable { width: 100%; border-collapse: collapse; font-size: 13px; }
  .tk-ntable th { text-align: right; font-weight: 500; color: var(--txt-dim); font-size: 12px; padding: 2px 6px; }
  .tk-ntable td { text-align: right; padding: 3px 6px; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .tk-ntable td:first-child, .tk-ntable th:first-child { text-align: left; white-space: normal; overflow-wrap: break-word; min-width: 7rem; width: 40%; }
  .tk-ntable .w { width: 22%; min-width: 3rem; }
  .bar { height: 6px; border-radius: 3px; background: var(--bg-alt); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--accent); }
  .tk-big form { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 6px 0; }
  .tk-big .tk-num { width: 5rem; }
  .tk-big { grid-column: 1 / -1; }
  .tk-big td:first-child { max-width: 32rem; }
  @media (max-width: 600px) { .tk-stats-grid { grid-template-columns: 1fr; } }
</style>
