<script>
  import { etaText } from "../lib/refresh.js";
  // Everything the server does on its own: the runner (downloads, refreshes, scans) and the background jobs (the
  // transcript index, the small pictures, the file updates), what each does now, how far it is and what failed.
  import { onMount } from "svelte";
  import Head from "../lib/Head.svelte";
  import { get } from "../lib/api.js";
  import { ago } from "../lib/format.js";
  import { tasks } from "../lib/tasks.svelte.js";
  import Schedule from "../lib/Schedule.svelte";

  let jobs = $state(null);
  let error = $state(null);
  async function load() {
    try {
      jobs = await get("/background");
      error = null;
    } catch (e) {
      error = e.message;
    }
  }
  onMount(() => {
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  });

  const STATES = { running: "Working", waiting: "Waiting", resting: "Resting", paused: "Paused", idle: "Done for now", off: "Off" };
  const until = (t) => {
    const s = Math.round((new Date(t) - Date.now()) / 1000);
    if (s <= 0) return "now";
    return s < 90 ? `in ${s} s` : s < 5400 ? `in ${Math.round(s / 60)} min` : `in ${Math.round(s / 3600)} h`;
  };
  const runner = $derived(tasks.status?.running);
  const pct = (j) => (j.total ? Math.min(100, Math.round(((j.done ?? 0) / j.total) * 100)) : null);
</script>

<Head title="Background" />
<p class="tk-hint">What the server is doing on its own. This page follows along by itself.</p>

<ul class="tk-jobs">
  <li>
    <div class="tk-job-head"><b>Runner</b><span class="tk-pill" class:accent={runner}>{runner ? "Working" : "Done for now"}</span></div>
    <div class="detail">{runner ? `A ${runner} is running.` : "Nothing running."} <a class="tk-link" href="/downloads">Downloads</a></div>
  </li>
  <li><Schedule /></li>
  {#if error}
    <li><p class="tk-error">The background jobs could not be loaded: {error}</p></li>
  {:else if jobs === null}
    <li class="tk-sub">Loading…</li>
  {:else}
    {#each jobs as j (j.id)}
      <li>
        <div class="tk-job-head"><b>{j.name}</b><span class="tk-pill" class:accent={j.state === "running"} class:warn={j.state === "paused"}>{STATES[j.state] ?? j.state}{j.until && ["resting", "paused"].includes(j.state) ? ` · goes on ${until(j.until)}` : ""}</span>
          <time class="tk-sub" title={new Date(j.updated_at).toLocaleString()}>{ago(j.updated_at)}</time></div>
        {#if j.detail}<div class="detail">{j.detail}</div>{/if}
        {#if pct(j) !== null}
          <div class="tk-bar" role="progressbar" aria-valuenow={pct(j)} aria-valuemin="0" aria-valuemax="100"><i style:width={`${pct(j)}%`}></i></div>
          <div class="nums">{(j.done ?? 0).toLocaleString()} of {j.total.toLocaleString()} up to date{j.failed ? ` · ${j.failed} waiting for a retry` : ""}{etaText(j) ? ` · ${etaText(j)}` : ""}</div>
        {:else if j.failed}
          <div class="nums">{j.failed} failed</div>
        {/if}
        {#if j.last_error}<div class="tk-error">Last problem: {j.last_error}</div>{/if}
      </li>
    {/each}
    {#if !jobs.length}<li class="tk-sub">No background job has started yet (they start a minute after the server).</li>{/if}
  {/if}
</ul>
