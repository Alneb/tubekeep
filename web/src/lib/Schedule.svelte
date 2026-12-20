<script>
  // What runs next (scan, refresh, backup) and the refresh in numbers: the one running now, or the last one,
  // what a refresh would take now, and how much the library still lacks. GET /api/v1/schedule every 30 s; the
  // running refresh's numbers come live with the status (`refresh_report` events).
  import { onMount } from "svelte";
  import { get } from "./api.js";
  import { ago } from "./format.js";
  import { tasks } from "./tasks.svelte.js";
  import { doneText, endText, groupTotal, groupsText, whenText } from "./refresh.js";

  let { compact = false } = $props();
  let s = $state(null);
  let error = $state(null);
  async function load() {
    try {
      s = await get("/schedule");
      error = null;
    } catch (e) {
      error = e.message;
    }
  }
  onMount(() => {
    load();
    const t = setInterval(load, 30000);
    return () => clearInterval(t);
  });

  const report = $derived(tasks.status?.refresh ?? s?.last_refresh ?? null);
  const running = $derived(tasks.status?.running === "refresh" && report && !report.end);
  const pct = $derived(report && groupTotal(report.due) ? Math.round((groupTotal(report.looked_at) / groupTotal(report.due)) * 100) : null);
  const next = $derived(
    s
      ? [
          ["Subscription scan", s.upcoming.scan_at],
          ["Refresh", s.upcoming.refresh_at],
          ["Index backup", s.upcoming.backup_at],
        ].filter(([, at]) => at != null)
      : [],
  );
</script>

{#if error}
  <p class="tk-error">The schedule could not be loaded: {error}</p>
{:else if s}
  {#snippet coming()}
    {#if next.length}
      <div class="tk-sub">Coming up: {next.map(([what, at]) => `${what} ${whenText(at)}`).join(" · ")}</div>
    {:else}
      <div class="tk-sub">Nothing scheduled (Settings → Schedule).</div>
    {/if}
  {/snippet}
  {#if compact}
    {@render coming()}
  {:else}
    <div class="refresh">
      <div class="head"><b>Refresh</b>
        <span class="state" data-state={running ? "running" : "idle"}>{running ? "Working" : "Done for now"}</span>
        {#if report?.finished_at}<time title={new Date(report.finished_at * 1000).toLocaleString()}>{ago(new Date(report.finished_at * 1000).toISOString())}</time>{/if}
      </div>
      {#if report}
        <div class="detail">{running ? "Now" : "Last run"}: {doneText(report)}{running ? "" : ` · ${endText(report.end, report.subtitles_refused)}`}.</div>
        <div class="nums">Took: {groupsText(report.due)} · {report.subtitle_fetches} of {s.subtitles_per_night} subtitle fetches used</div>
        {#if running && pct !== null}<div class="bar" role="progressbar" aria-valuenow={pct} aria-valuemin="0" aria-valuemax="100"><i style:width={`${pct}%`}></i></div>{/if}
      {:else}
        <div class="detail">No refresh has run since this was added.</div>
      {/if}
      <div class="nums">Due if it ran now: {groupsText(s.due_now)}</div>
      <div class="nums">
        {#if s.missing.videos}
          Still missing: {s.missing.tracks.toLocaleString()} subtitle tracks in {s.missing.videos.toLocaleString()} videos{s.missing.videos_without_comments ? `, comments of ${s.missing.videos_without_comments.toLocaleString()}` : ""}.
          {#if s.missing.slow}{s.missing.slow.toLocaleString()} of these videos are older ones that never had those tracks: they come slowly, {s.slow_per_night} a night.{/if}
          The rest come a few at a time: at most {s.subtitles_per_night} subtitle fetches and {s.comment_passes_per_night} comment passes a night, so YouTube is not hurried
          (<a href="/settings#schedule">Settings → Schedule</a>).
        {:else}
          Nothing missing: every video has the subtitles and comments the settings want (that YouTube offers).
        {/if}
      </div>
      <div class="coming">{@render coming()}</div>
    </div>
  {/if}
{/if}

<style>
  .coming { margin-top: 6px; }
  .head { display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; }
  .state { font-size: 12px; padding: 1px 8px; border-radius: 99px; background: var(--bg-alt); color: var(--txt-dim); }
  .state[data-state="running"] { background: var(--accent-soft); color: var(--heading); }
  time { margin-left: auto; font-size: 12px; color: var(--txt-faint); }
  .detail { margin-top: 4px; color: var(--txt-dim); overflow-wrap: anywhere; }
  .nums { margin-top: 4px; font-size: 12px; color: var(--txt-dim); }
  .bar { margin-top: 8px; height: 6px; border-radius: 3px; background: var(--bg-alt); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--accent); }
</style>
