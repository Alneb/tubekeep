<script>
  // Add videos, watch the runner, and work the queue. Everyone may add and look; administrators run, retry and remove.
  import { del, get, post } from "../lib/api.js";
  import Schedule from "../lib/Schedule.svelte";
  import { session } from "../lib/session.svelte.js";
  import { tasks, trouble } from "../lib/tasks.svelte.js";
  import { route } from "../lib/router.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { ago, count, duration } from "../lib/format.js";
  import { STAGES, progressText, runText, stepTimes, stepsText, streamText } from "../lib/progress.js";

  let text = $state("");
  let later = $state(false); // also on the user's own Watch later list
  let audioOnly = $state(false);
  let first = $state(false);
  let result = $state(null);
  let error = $state(null);
  let queue = $state([]);
  let input = $state();
  const admin = $derived(!!session.me?.admin);

  let last = "";
  async function load() {
    try {
      const q = await get("/queue");
      // Nothing new: the cards are left alone (a long queue is hundreds of them).
      const s = JSON.stringify(q);
      if (s === last) return;
      last = s;
      queue = q;
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    tasks.changes;
    load();
  });
  // Live: scans queue new items and the runner moves on without telling every step; look again while shown, more
  // often while something runs (otherwise only another person or the extension adds to the queue).
  const running = $derived(!!tasks.status?.running);
  $effect(() => {
    const t = setInterval(() => document.visibilityState === "visible" && load(), running ? 5000 : 20000);
    return () => clearInterval(t);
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
  const stuck = $derived(trouble(st));
  const FILTERS = [["all", "All"], ["pending", "Waiting"], ["priority", "Next"], ["failed", "Failed"], ["ignored", "Ignored"]];
  // "Waiting" is everything still to come: an item made "next" (Download now) stays in it, first.
  const inFilter = (q, f) => f === "all" || q.state === f || (f === "pending" && q.state === "priority");
  const counts = $derived(Object.fromEntries(FILTERS.map(([f]) => [f, queue.filter((q) => inFilter(q, f)).length])));
  const stateText = { pending: "waiting", priority: "next", ignored: "ignored", failed: "failed" };
  const runningText = { download: "Downloading", refresh: "Refreshing", scan: "Scanning subscriptions", comments: "Reading comments of new videos" };

  // The queue as cards with YouTube's picture (fetched by the server), filtered by state, a page at a time.
  let filter = $state("pending"); // what is still to come, first
  let grid = $state(localStorage.getItem("tubekeep-queue-view") !== "list");
  const PAGE = 60;
  let shown = $state(PAGE);
  const visible = $derived(queue.filter((q) => inFilter(q, filter)).sort((a, b) => (b.state === "priority") - (a.state === "priority")));
  const clock = (t) => new Date(t * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const current = $derived(st?.running === "download" && st?.current ? st.current : null);
  function setView(g) {
    grid = g;
    localStorage.setItem("tubekeep-queue-view", g ? "grid" : "list");
  }
  let broken = $state(new Set());
  // A clock for the pause countdown and the step times, ticking only while something runs.
  let now = $state(Date.now() / 1000);
  $effect(() => {
    if (!st?.pause_until && !st?.running) return;
    const t = setInterval(() => (now = Date.now() / 1000), 1000);
    return () => clearInterval(t);
  });
  const pauseLeft = $derived(st?.pause_until ? Math.max(0, Math.ceil(st.pause_until - now)) : 0);
  const stageAt = $derived(STAGES.findIndex(([k]) => k === st?.current?.stage));
  // When the step on screen began (seen here): a step with no percentage still says how long it has run.
  let stepKey = "";
  let stepSince = $state(0);
  $effect(() => {
    const k = `${st?.current?.id}|${st?.current?.stage}|${st?.current?.detail}`;
    if (k !== stepKey) {
      stepKey = k;
      stepSince = Date.now() / 1000;
    }
  });
  const outcomeText = { done: "Done", failed: "Failed", waiting: "Will retry" };
  const coverOf = (id) => `/cover/${encodeURIComponent(id)}`;
  const again = (until) => (until * 1000 > Date.now() ? `tries again after ${clock(until)}` : "due to try again");
</script>

<div class="tk-section-head"><h2>Downloads</h2>{#if admin}<a class="tk-btn" href="/problems">Problems in the background</a>{/if}</div>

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
    {@const c = st.current}
    <div class="tk-now" data-testid="now">
      {#if current}
        <div class="tk-now-cover">{#if !broken.has(current.id)}<img src={coverOf(current.id)} alt="" onerror={() => (broken = new Set(broken).add(current.id))} />{/if}</div>
      {/if}
      <div class="tk-now-text">
        <div class="tk-sub">{runningText[st.running] ?? "Working"}{st.run && st.running === "download" ? ` · ${runText(st.run, true)}` : ""}</div>
        <div class="tk-title">{c.title || c.id}</div>
        {#if c.channel}<div class="tk-sub">{c.channel}</div>{/if}
        {#if st.running === "download"}
          <ol class="tk-steps" aria-label="Stages">
            {#each STAGES as [k, name], i}<li class:done={i < stageAt} class:on={i === stageAt}>{name}</li>{/each}
          </ol>
          {#if c.steps?.length}
            {@const times = stepTimes(c.steps, now)}
            <ol class="tk-step-times" data-testid="steps" aria-label="How long each step has taken">
              {#each times as t, i}<li class:on={i === times.length - 1}><span>{t.name}</span><span class="tk-num-text">{duration(Math.round(t.seconds))}</span></li>{/each}
            </ol>
          {/if}
        {/if}
        {#if c.wait_until && c.wait_until > now}
          <div class="tk-sub tk-num-text" data-testid="wait">Waiting {Math.ceil(c.wait_until - now)} s: {c.wait_why}</div>
        {/if}
        {#if c.stage === "download"}
          {#if streamText(c.part, c.stream)}<div class="tk-sub" data-testid="part">{streamText(c.part, c.stream)}</div>{/if}
          <div class="tk-sub tk-num-text" data-testid="progress">{progressText(c) || "Starting…"}</div>
          <div class="tk-bar" class:busy={c.fraction == null}><i style={`width:${((c.fraction ?? 0) * 100).toFixed(1)}%`}></i></div>
        {:else if c.detail}
          <div class="tk-sub">{c.detail}</div>
          {#if c.fraction != null}
            <div class="tk-sub tk-num-text" data-testid="progress">{progressText(c)}</div>
            <div class="tk-bar"><i style={`width:${(c.fraction * 100).toFixed(1)}%`}></i></div>
          {:else if now - stepSince >= 5}
            <div class="tk-sub tk-num-text">for {duration(Math.round(now - stepSince))}</div>
          {/if}
        {/if}
        {#each c.notes ?? [] as n}<div class="tk-sub tk-note">Note: {n}</div>{/each}
      </div>
    </div>
  {:else if st?.running}
    <div class="tk-now"><div class="tk-now-text">
      <strong>{runningText[st.running] ?? "Working"}</strong>
      <span class="tk-sub">{#if pauseLeft}Pausing {pauseLeft} s before the next video, so YouTube is not hurried{#if st.run}{" · "}{runText(st.run, true)}{/if}{:else if st.running === "scan"}listing the subscriptions…{:else}starting…{/if}</span>
    </div></div>
  {:else}
    <div class="tk-sub">Nothing is running.{st?.blocked_until ? ` YouTube asked us to slow down: paused until ${new Date(st.blocked_until * 1000).toLocaleTimeString()}.` : ""}{st?.run && st?.last_end_task === "download" ? ` ${runText(st.run, false)}.` : ""}
      {#if admin && st?.blocked_until}<button class="tk-btn" title="End the pause now: the next run asks YouTube again (a new refusal starts a new pause). New cookies end it too." onclick={() => act(() => del("/tasks/holdoff"))}>Try now anyway</button>{/if}</div>
    <Schedule compact />
  {/if}
  {#if st?.recent?.length}
    <details class="tk-recent" open={!st?.current}>
      <summary>Just now <span class="tk-sub">({st.recent.length})</span></summary>
      <ul>
        {#each st.recent as r (r.id + r.at)}
          <li class={r.outcome}>
            <span class="tk-pill">{outcomeText[r.outcome]}</span>
            <a href={r.outcome === "done" ? `/watch/${r.id}` : `https://www.youtube.com/watch?v=${r.id}`}>{r.title || r.id}</a>
            <span class="tk-sub">{ago(new Date(r.at * 1000).toISOString())}</span>
            {#if r.steps?.length && r.started_at}<div class="tk-sub tk-num-text">took {duration(Math.round(r.ended_at - r.started_at))}: {stepsText(r.steps, r.ended_at)}</div>{/if}
            {#if r.outcome !== "done"}<div class="tk-sub">{r.text}{r.until ? ` — ${again(r.until)}` : ""}</div>{/if}
            {#each r.notes as n}<div class="tk-sub tk-note">Note: {n}</div>{/each}
          </li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if stuck}
    <div class="tk-alert" role="alert">
      <strong>{stuck.title}{stuck.at ? ` ${ago(new Date(stuck.at * 1000).toISOString())}` : ""}.</strong>
      <div>{stuck.text}</div>
      {#if stuck.hint}<div class="tk-sub">{stuck.hint}</div>{/if}
    </div>
  {/if}
  {#if tasks.error}<p class="tk-error">The runner's state could not be read: {tasks.error}</p>{/if}
  {#if !tasks.connected && tasks.status}<p class="tk-sub">Live updates are reconnecting…</p>{/if}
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
  <span class="n">{queue.length}</span>
  <span class="tk-grow"></span>
  <div class="tk-seg" role="group" aria-label="View">
    <button class:on={grid} onclick={() => setView(true)} aria-label="Grid" title="Grid"><Icon name="library" size={16} /></button>
    <button class:on={!grid} onclick={() => setView(false)} aria-label="List" title="List"><Icon name="list" size={16} /></button>
  </div>
</div>
{#if queue.length}
  <div class="tk-chips" role="tablist">
    {#each FILTERS as [f, name]}
      {@const n = f === "all" ? queue.length : (counts[f] ?? 0)}
      {#if f === "all" || f === filter || n}<button class="tk-chip" role="tab" aria-selected={filter === f} class:on={filter === f} onclick={() => { filter = f; shown = PAGE; }}>{name} <span class="n">{n}</span></button>{/if}
    {/each}
    {#if admin && filter !== "all" && visible.length}
      <span class="tk-grow"></span>
      <button class="tk-btn danger" onclick={() => confirm(`Remove all ${visible.length} ${stateText[filter]} items from the queue?`) && act(async () => { await del(`/queue?state=${filter}`); if (filter === "pending") await del("/queue?state=priority"); })}><Icon name="trash" size={14} />Remove all {visible.length}</button>
    {/if}
  </div>
{:else}
  <p class="tk-empty">The queue is empty. Paste links above, or subscribe to channels and playlists.</p>
{/if}

<ul class="tk-queue" class:grid>
  {#each visible.slice(0, shown) as q (q.id)}
    <li class:failed={q.state === "failed"} class:ignored={q.state === "ignored"} class:now={current?.id === q.id}>
      <a class="cover" href={`https://www.youtube.com/watch?v=${q.id}`} target="_blank" rel="noreferrer noopener" title="Open on YouTube">
        {#if !broken.has(q.id)}<img src={coverOf(q.id)} alt="" loading="lazy" onerror={() => (broken = new Set(broken).add(q.id))} />{/if}
        <span class="state">{current?.id === q.id ? "downloading" : (stateText[q.state] ?? q.state) + (q.retry_at && q.retry_at * 1000 > Date.now() ? ` · after ${clock(q.retry_at)}` : "")}</span>
        {#if q.audio_only}<span class="tk-dur"><Icon name="headphones" size={12} /></span>{/if}
      </a>
      <div class="what">
        <div class="tk-title" title={q.title || q.id}>{q.title || q.id}</div>
        {#if q.channel_name}<div class="tk-sub">{q.channel_name}</div>{/if}
        {#if q.replace_height}<div class="tk-sub">kept already: only its file is downloaded again, at most {q.replace_height}p (everything else stays)</div>{/if}
        <div class="tk-sub">added {ago(q.added_at)}{q.added_by ? ` by ${q.added_by}` : ""}{q.attempts ? ` · ${count(q.attempts, "attempt")}` : ""}</div>
        {#if q.message}<div class="tk-sub msg" title={q.message}>{q.message}</div>{/if}
      </div>
      {#if admin}
        <div class="acts">
          {#if current?.id !== q.id}<button class="tk-btn" title="Download this one now: first in line, any wait cleared, the runner started (a run already going takes it next)" onclick={() => act(async () => { const r = await post(`/queue/${q.id}/now`); if (r?.run_refused) throw new Error(`First in line, but not started: ${r.run_refused}`); })}><Icon name="download" size={14} />Now</button>{/if}
          {#if q.state === "failed" || q.state === "ignored"}<button class="tk-btn" onclick={() => act(() => post(`/queue/${q.id}/retry`))}>Retry</button>{/if}
          {#if (q.state === "pending" || q.state === "priority") && !q.replace_height}<button class="tk-btn" title="Never download it (a scan does not queue it again)" onclick={() => act(() => post(`/queue/${q.id}/ignore`))}>Ignore</button>{/if}
          <button class="tk-icon-btn" aria-label="Remove from the queue" title="Remove from the queue" onclick={() => act(() => del(`/queue/${q.id}`))}><Icon name="trash" size={16} /></button>
        </div>
      {/if}
    </li>
  {/each}
</ul>
{#if visible.length > shown}<button class="tk-btn" onclick={() => (shown += PAGE)}>Show {Math.min(PAGE, visible.length - shown)} more of {visible.length - shown}</button>{/if}
