<script>
  // Add videos, watch the runner, and work the queue. Everyone may add and look; administrators run, retry and remove.
  import { del, get, post } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import { tasks } from "../lib/tasks.svelte.js";
  import { route } from "../lib/router.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { ago, duration } from "../lib/format.js";

  let text = $state("");
  let later = $state(false); // also on the user's own Watch later list
  let audioOnly = $state(false);
  let first = $state(false);
  let result = $state(null);
  let error = $state(null);
  let queue = $state([]);
  let input = $state();
  const admin = $derived(!!session.me?.admin);

  async function load() {
    try {
      queue = await get("/queue");
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    tasks.changes;
    load();
  });
  $effect(() => {
    route.n;
    if (route.hash === "#add") input?.focus();
  });

  async function add(e) {
    e.preventDefault();
    const targets = text.split(/[\s,]+/).filter(Boolean);
    if (!targets.length) return;
    error = null;
    try {
      result = await post("/queue", { targets, later, priority: first, audio_only: audioOnly });
      if (result.queued.length) text = "";
      load();
    } catch (e) {
      error = e.message;
    }
  }

  async function act(fn) {
    error = null;
    try {
      await fn();
    } catch (e) {
      error = e.message;
    }
    load();
  }

  const st = $derived(tasks.status);
  const counts = $derived(queue.reduce((c, q) => ((c[q.state] = (c[q.state] || 0) + 1), c), {}));
  const stateText = { pending: "waiting", priority: "next", ignored: "ignored", failed: "failed" };
  const runningText = { download: "Downloading", refresh: "Refreshing", scan: "Scanning subscriptions" };
</script>

<div class="tk-section-head"><h2>Downloads</h2></div>

{#if session.me}
  <form class="tk-card-box tk-add" onsubmit={add}>
    <textarea class="tk-input" bind:this={input} bind:value={text} rows="3" placeholder="Paste YouTube links or video ids, one per line (channels and playlists: Subscriptions)"></textarea>
    <div class="tk-add-row">
      <label class="tk-check" title="Put them on your Watch later list; they show there once downloaded"><input type="checkbox" bind:checked={later} /> Add to my Watch later</label>
      <label class="tk-check"><input type="checkbox" bind:checked={first} /> Download first</label>
      <label class="tk-check" title="Only the sound: much smaller and faster to download (podcasts, music)"><input type="checkbox" bind:checked={audioOnly} /> Audio only</label>
      <button class="tk-btn primary"><Icon name="plus" size={16} />Add</button>
    </div>
    {#if result}
      <p class="tk-sub">
        {result.queued.length} queued{result.later ? ", on your Watch later list" : ""}.
        {#each result.skipped as s}<br />Skipped {s.target}: {s.reason}{/each}
        {#if result.run_refused}<br />Not started: {result.run_refused}{/if}
      </p>
    {/if}
  </form>
{/if}

{#if error}<p class="tk-error">{error}</p>{/if}

<section class="tk-card-box tk-runner">
  {#if st?.current}
    <div class="tk-now">
      <div><strong>{runningText[st.running] ?? "Working"}</strong> {st.current.title || st.current.id}
        <span class="tk-sub">{st.current.stage ?? ""}{st.current.speed ? ` · ${(st.current.speed / 1e6).toFixed(1)} MB/s` : ""}{st.current.eta_seconds ? ` · ${duration(st.current.eta_seconds)} left` : ""}</span></div>
      {#if st.current.fraction != null}<div class="tk-bar"><i style={`width:${(st.current.fraction * 100).toFixed(1)}%`}></i></div>{/if}
    </div>
  {:else if st?.running}
    <div class="tk-now"><strong>{runningText[st.running] ?? "Working"}</strong> <span class="tk-sub">{st.running === "scan" ? "listing the subscriptions…" : "starting…"}</span></div>
  {:else}
    <div class="tk-sub">Nothing is running.{st?.blocked_until ? ` YouTube asked us to slow down: paused until ${new Date(st.blocked_until * 1000).toLocaleTimeString()}.` : ""}</div>
  {/if}
  {#if st?.problem}<p class="tk-error">{st.problem}</p>{/if}
  {#if admin}
    <div class="tk-add-row">
      <button class="tk-btn" onclick={() => act(() => post("/tasks/download"))}><Icon name="play" size={14} />Download the queue</button>
      <button class="tk-btn" onclick={() => act(() => post("/tasks/refresh", {}))}><Icon name="refresh" size={14} />Refresh what is due</button>
      {#if st?.running}<button class="tk-btn danger" onclick={() => act(() => post("/tasks/stop"))}><Icon name="stop" size={14} />Stop</button>{/if}
    </div>
  {/if}
</section>

<div class="tk-section-head">
  <h2>Queue</h2>
  <span class="n">{queue.length}{#each Object.entries(counts) as [s, n]} · {n} {stateText[s] ?? s}{/each}</span>
</div>
{#if !queue.length}<p class="tk-empty">The queue is empty.</p>{/if}
<ul class="tk-queue">
  {#each queue as q (q.id)}
    <li class:failed={q.state === "failed"} class:ignored={q.state === "ignored"}>
      <span class="state">{stateText[q.state] ?? q.state}</span>
      <div class="what">
        <div class="tk-title">{q.title || q.id}</div>
        <div class="tk-sub">{q.channel_name || "—"}{q.audio_only ? " · audio only" : ""} · added {ago(q.added_at)}{q.added_by ? ` by ${q.added_by}` : ""}{q.attempts ? ` · ${q.attempts} attempts` : ""}</div>
        {#if q.message}<div class="tk-sub msg">{q.message}</div>{/if}
      </div>
      {#if admin}
        <div class="acts">
          {#if q.state === "failed" || q.state === "ignored"}<button class="tk-btn" onclick={() => act(() => post(`/queue/${q.id}/retry`))}>Retry</button>{/if}
          <button class="tk-icon-btn" aria-label="Remove from the queue" title="Remove from the queue" onclick={() => act(() => del(`/queue/${q.id}`))}><Icon name="trash" size={16} /></button>
        </div>
      {/if}
    </li>
  {/each}
</ul>
