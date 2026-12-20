<script>
  // The refresh in numbers (the running one or the last one, what it would take now, what the library still
  // lacks) and what runs next. GET /api/v1/schedule every 30 s; a running refresh's numbers come live with the
  // status (`refresh_report` events). Numbers and labels, no sentences: the full wording is in the tooltips.
  import { onMount } from "svelte";
  import { get } from "./api.js";
  import { ago } from "./format.js";
  import { tasks } from "./tasks.svelte.js";
  import { GROUPS, endBadge, endText, groupTotal, whenText } from "./refresh.js";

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

  const n = (x) => (x ?? 0).toLocaleString();
  const report = $derived(tasks.status?.refresh ?? s?.last_refresh ?? null);
  const running = $derived(tasks.status?.running === "refresh" && report && !report.end);
  const pct = $derived(report && groupTotal(report.due) ? Math.round((groupTotal(report.looked_at) / groupTotal(report.due)) * 100) : null);
  const next = $derived(
    s
      ? [
          ["Scan", s.upcoming.scan_at],
          ["Refresh", s.upcoming.refresh_at],
          ["Backup", s.upcoming.backup_at],
        ].filter(([, at]) => at != null)
      : [],
  );
  // One row per group that has anything, now or in the last run.
  const rows = $derived(
    s ? GROUPS.filter(([k]) => s.due_now?.[k] || report?.due?.[k]).map(([k, long, short]) => ({ k, long, short })) : [],
  );
  // What the last run did: only the numbers that are not zero.
  const did = $derived(
    report
      ? [
          ["Changed on YouTube", report.changed],
          ["Tracks added", report.tracks_added],
          ["Tracks replaced", report.tracks_changed],
          ["Comment passes", report.comment_passes],
          ["Videos completed", report.gaps_filled],
          ["“Gone”, to recheck", report.suspects],
          ["No answer", report.skipped],
        ].filter(([, v]) => v)
      : [],
  );
</script>

{#if error}
  <p class="tk-error">The schedule could not be loaded: {error}</p>
{:else if s}
  {#if compact}
    <div class="tk-sub">{#each next as [what, at], i}{i ? " · " : ""}{what} {whenText(at)}{:else}Nothing scheduled{/each}</div>
  {:else}
    <div class="refresh">
      <div class="head">
        <b>Refresh</b>
        {#if report}
          <span class="state" data-state={running ? "running" : "idle"} title={endText(report.end, report.subtitles_refused)}>{endBadge(report.end)}</span>
          {#if report.subtitles_refused}<span class="state warn" title="YouTube refused caption files; the rest wait for the next night">Captions refused</span>{/if}
        {/if}
        {#if report?.finished_at}<time title={new Date(report.finished_at * 1000).toLocaleString()}>{ago(new Date(report.finished_at * 1000).toISOString())}</time>{/if}
      </div>
      {#if running && pct !== null}<div class="bar" role="progressbar" aria-valuenow={pct} aria-valuemin="0" aria-valuemax="100"><i style:width={`${pct}%`}></i></div>{/if}

      <div class="tk-stats">
        <div><b>{n(groupTotal(s.due_now))}</b>Due now</div>
        {#if report}
          <div><b>{n(groupTotal(report.looked_at))} / {n(groupTotal(report.due))}</b>{running ? "Looked at" : "Last run"}</div>
          <div><b>{n(report.subtitle_fetches)} / {n(s.subtitles_per_night)}</b>Subtitle fetches</div>
        {/if}
        <div title={`${n(s.missing.videos)} videos; at most ${s.subtitles_per_night} subtitle fetches and ${s.comment_passes_per_night} comment passes a night`}><b>{n(s.missing.tracks)}</b>Tracks missing</div>
        {#if s.missing.videos_without_comments}<div><b>{n(s.missing.videos_without_comments)}</b>Without comments</div>{/if}
        {#if s.missing.slow}<div title={`${s.slow_per_night} a night`}><b>{n(s.missing.slow)}</b>Slow lane</div>{/if}
        {#each did as [label, v]}<div><b>{n(v)}</b>{label}</div>{/each}
      </div>

      {#if rows.length}
        <table class="groups">
          <thead><tr><th>Group</th><th>Due now</th>{#if report}<th>Last run</th>{/if}</tr></thead>
          <tbody>
            {#each rows as r (r.k)}
              <tr title={r.long}>
                <td>{r.short}</td>
                <td>{n(s.due_now[r.k])}</td>
                {#if report}<td>{n(report.looked_at?.[r.k])} / {n(report.due?.[r.k])}</td>{/if}
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      <div class="tk-stats next">
        {#each next as [what, at]}<div title={new Date(at * 1000).toLocaleString()}><b>{whenText(at)}</b>{what}</div>{:else}<div><b>—</b><a href="/settings#schedule">Nothing scheduled</a></div>{/each}
      </div>
    </div>
  {/if}
{/if}

<style>
  .head { display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; margin-bottom: 8px; }
  .state { font-size: 12px; padding: 1px 8px; border-radius: 99px; background: var(--bg-alt); color: var(--txt-dim); }
  .state[data-state="running"] { background: var(--accent-soft); color: var(--heading); }
  .state.warn { color: var(--warn, #b26a00); }
  time { margin-left: auto; font-size: 12px; color: var(--txt-faint); }
  .bar { margin: 0 0 8px; height: 6px; border-radius: 3px; background: var(--bg-alt); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--accent); }
  .groups { margin-top: 10px; border-collapse: collapse; font-size: 13px; width: 100%; max-width: 32rem; }
  .groups th { text-align: left; font-weight: 500; color: var(--txt-faint); font-size: 12px; padding: 2px 12px 2px 0; }
  .groups td { padding: 2px 12px 2px 0; color: var(--txt-dim); }
  .groups th:not(:first-child), .groups td:not(:first-child) { text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .next { margin-top: 10px; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); }
  .next b { white-space: nowrap; }
  .next b { font-size: 1rem; }
</style>
