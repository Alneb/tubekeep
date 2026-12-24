<script>
  // Add videos, watch the runner, and work the queue. Everyone may add and look; administrators run, retry and remove.
  import { del, get, post } from "../lib/api.js";
  import Schedule from "../lib/Schedule.svelte";
  import { session } from "../lib/session.svelte.js";
  import { tasks, trouble } from "../lib/tasks.svelte.js";
  import { route } from "../lib/router.svelte.js";
  import Head from "../lib/Head.svelte";
  import { sure } from "../lib/dialogs.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { ago, count, duration } from "../lib/format.js";
  import { STAGES, progressText, runText, stepTimes, stepsText, streamText } from "../lib/progress.js";

  let text = $state("");
  let later = $state(false); // also on the user's own Watch later list
  let audioOnly = $state(false);
  let first = $state(false);
  let result = $state(null);
  let error = $state(null);
  let lost = $state(null); // why the queue could not be read; gone with the next answer
  let queue = $state([]);
  let input = $state();
  const admin = $derived(!!session.me?.admin);

  let last = "";
  async function load() {
    try {
      const q = await get("/queue");
      lost = null;
      // Nothing new: the cards are left alone (a long queue is hundreds of them).
      const s = JSON.stringify(q);
      if (s === last) return;
      last = s;
      queue = q;
    } catch (e) {
      lost = e.message;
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
  const stateText = { pending: "Waiting", priority: "Next", ignored: "Ignored", failed: "Failed" };
  const runningText = { download: "Downloading", refresh: "Refreshing", scan: "Scanning subscriptions", comments: "Reading comments of new videos" };

  // The queue as cards with YouTube's picture (fetched by the server), filtered by state, a page at a time.
  // What is still to come, first; when only failed ones are left, those: the number in the menu counts them.
  let chosen = $state(null);
  const filter = $derived(chosen ?? (counts.pending || !counts.failed ? "pending" : "failed"));
  let grid = $state(localStorage.getItem("tubekeep-queue-view") === "grid");
  const PAGE = 60;
  let shown = $state(PAGE);
  const visible = $derived(queue.filter((q) => inFilter(q, filter)).sort((a, b) => (b.state === "priority") - (a.state === "priority")));
  const clock = (t) => new Date(t * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const current = $derived(st?.running === "download" && st?.current ? st.current : null);
  function setView(g) {
    grid = g;
    localStorage.setItem("tubekeep-queue-view", g ? "grid" : "list");
  }
  async function removeAll() {
    if (!(await sure(`Remove ${count(visible.length, "video")} from the queue?`, "What is already in the library stays; a later scan may bring back what a subscription finds.", "Remove"))) return;
    act(async () => {
      await del(`/queue?state=${filter}`);
      if (filter === "pending") await del("/queue?state=priority");
    });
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

{#snippet cover(id, extra = null)}
  <span class="tk-thumb">{#if !broken.has(id)}<img src={coverOf(id)} alt="" loading="lazy" onerror={() => (broken = new Set(broken).add(id))} />{:else}<Icon name="film" size={26} />{/if}{@render extra?.()}</span>
{/snippet}

<Head title="Downloads">{#if admin}<a class="tk-btn" href="/problems"><Icon name="alert" size={17} />Problems in the background</a>{/if}</Head>

{#if error ?? lost}<p class="tk-error" role="alert">{error ?? lost}</p>{/if}

<div class="tk-dl">
{#if session.me}
  <form class="tk-card-box tk-add" id="add" onsubmit={add}>
    <h2>Add videos</h2>
    <textarea class="tk-input" bind:this={input} bind:value={text} rows="3" aria-label="YouTube links or video ids" placeholder="Paste YouTube links or video ids, one per line"></textarea>
    <div class="opts">
      <label class="tk-check" title="Put them on your Watch later list; they show there once downloaded"><input type="checkbox" bind:checked={later} /> Add to my Watch later</label>
      <label class="tk-check" title="Before everything else that waits"><input type="checkbox" bind:checked={first} /> Download first</label>
      <label class="tk-check" title="Only the sound: much smaller and faster to download (podcasts, music)"><input type="checkbox" bind:checked={audioOnly} /> Audio only</label>
    </div>
    <div class="end"><span class="tk-sub">Channels and playlists: <a class="tk-link" href="/subscriptions">Subscriptions</a><br />Not from YouTube: <a class="tk-link" href="/add">Add your own videos</a></span><button class="tk-btn primary" disabled={!text.trim()}><Icon name="plus" size={18} />Add</button></div>
    {#if result}
      <p class={result.queued.length ? "tk-ok" : "tk-sub"} role="status">
        {result.queued.length} queued{result.later ? ", on your Watch later list" : ""}.
        {#each result.skipped as s}<br />Skipped {s.target}: {s.reason}{/each}
        {#if result.run_refused}<br />Not started: {result.run_refused}{/if}
      </p>
    {/if}
  </form>
{/if}

<section class="tk-card-box tk-runner">
  {#if st?.current}
    {@const c = st.current}
    <div class="tk-now" data-testid="now">
      {#if current}{@render cover(current.id)}{/if}
      <div class="text">
        <div class="tk-sub">{runningText[st.running] ?? "Working"}{st.run && st.running === "download" ? ` · ${runText(st.run, true)}` : ""}</div>
        <div class="tk-title">{c.title || c.id}</div>
        {#if c.channel}<div class="tk-sub">{c.channel}</div>{/if}
      </div>
    </div>
    {#if st.running === "download"}
      <ol class="tk-steps" aria-label="Stages">
        {#each STAGES as [k, name], i}<li class:done={i < stageAt} class:on={i === stageAt} aria-current={i === stageAt ? "step" : undefined}>{name}</li>{/each}
      </ol>
    {/if}
    {#if c.stage === "download"}
      <div class="tk-bar" class:busy={c.fraction == null}><i style={`width:${((c.fraction ?? 0) * 100).toFixed(1)}%`}></i></div>
      <div class="line"><span class="tk-num-text" data-testid="progress">{progressText(c) || "Starting…"}</span>{#if streamText(c.part, c.stream)}<span class="tk-sub" data-testid="part">{streamText(c.part, c.stream)}</span>{/if}</div>
    {:else if c.detail}
      {#if c.fraction != null}
        <div class="tk-bar"><i style={`width:${(c.fraction * 100).toFixed(1)}%`}></i></div>
        <div class="line"><span class="tk-num-text" data-testid="progress">{progressText(c)}</span><span class="tk-sub">{c.detail}</span></div>
      {:else}
        <div class="line"><span>{c.detail}</span>{#if now - stepSince >= 5}<span class="tk-sub tk-num-text">for {duration(Math.round(now - stepSince))}</span>{/if}</div>
      {/if}
    {/if}
    {#if c.wait_until && c.wait_until > now}
      <div class="line tk-num-text" data-testid="wait">Waiting {Math.ceil(c.wait_until - now)} s: {c.wait_why}</div>
    {/if}
    {#each c.notes ?? [] as n}<div class="tk-note">Note: {n}</div>{/each}
    {#if st.running === "download" && c.steps?.length}
      {@const times = stepTimes(c.steps, now)}
      <details class="tk-fold"><summary>How long each step took</summary>
        <ol class="tk-step-times" data-testid="steps" aria-label="How long each step has taken">
          {#each times as t, i}<li class:on={i === times.length - 1}><span>{t.name}</span><span class="tk-num-text">{duration(Math.round(t.seconds))}</span></li>{/each}
        </ol>
      </details>
    {/if}
  {:else if st?.running}
    <h2>{runningText[st.running] ?? "Working"}</h2>
    <p class="tk-sub">{#if pauseLeft}Pausing {pauseLeft} s before the next video, so YouTube is not hurried{#if st.run}{" · "}{runText(st.run, true)}{/if}{:else if st.running === "scan"}Listing the subscriptions…{:else}Starting…{/if}</p>
  {:else}
    <h2>{st?.blocked_until ? "Paused" : "Nothing is running"}</h2>
    <p class="tk-sub">{st?.blocked_until ? `YouTube asked us to slow down: paused until ${new Date(st.blocked_until * 1000).toLocaleTimeString()}. ` : ""}{st?.run && st?.last_end_task === "download" ? `${runText(st.run, false)}.` : ""}
      {#if admin && st?.blocked_until}<button class="tk-btn small" title="End the pause now: the next run asks YouTube again (a new refusal starts a new pause). New cookies end it too." onclick={() => act(() => del("/tasks/holdoff"))}>Try now anyway</button>{/if}</p>
    <Schedule compact />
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
    <div class="end">
      <button class="tk-btn" onclick={() => act(() => post("/tasks/download"))}><Icon name="download" size={17} />Download the queue</button>
      <button class="tk-btn" onclick={() => act(() => post("/tasks/refresh", {}))}><Icon name="refresh" size={16} />Refresh what is due</button>
      {#if st?.running}<button class="tk-btn danger" onclick={() => act(() => post("/tasks/stop"))}><Icon name="stop" size={16} />Stop</button>{/if}
    </div>
  {/if}
</section>
</div>

{#if st?.recent?.length}
  <section class="tk-section">
    <div class="tk-section-head"><h2>Just now</h2><span class="n">{st.recent.length}</span></div>
    <ul class="tk-recent">
      {#each st.recent as r (r.id + r.at)}
        <li class={r.outcome}>
          <span class="tk-pill" class:ok={r.outcome === "done"} class:danger={r.outcome === "failed"} class:warn={r.outcome === "waiting"}>{outcomeText[r.outcome]}</span>
          <div>
            <a href={r.outcome === "done" ? `/watch/${r.id}` : `https://www.youtube.com/watch?v=${r.id}`}>{r.title || r.id}</a>
            {#if r.outcome !== "done"}<div class="tk-sub">{r.text}{r.until ? `; ${again(r.until)}` : ""}</div>{/if}
            {#if r.steps?.length && r.started_at}<div class="tk-sub tk-num-text">took {duration(Math.round(r.ended_at - r.started_at))}: {stepsText(r.steps, r.ended_at)}</div>{/if}
            {#each r.notes as n}<div class="tk-note">Note: {n}</div>{/each}
          </div>
          <time class="tk-sub" title={new Date(r.at * 1000).toLocaleString()}>{ago(new Date(r.at * 1000).toISOString())}</time>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<section class="tk-section">
<div class="tk-section-head">
  <h2>Queue</h2>
  <span class="n">{queue.length ? count(queue.length, "video") : ""}</span>
  <span class="tk-grow"></span>
  {#if queue.length}<div class="tk-seg" role="group" aria-label="Show as">
    <button class:on={!grid} aria-pressed={!grid} onclick={() => setView(false)} aria-label="List" title="List"><Icon name="rows" size={18} /></button>
    <button class:on={grid} aria-pressed={grid} onclick={() => setView(true)} aria-label="Grid" title="Grid"><Icon name="library" size={17} /></button>
  </div>{/if}
</div>
{#if queue.length}
  <div class="tk-chips" role="tablist">
    {#each FILTERS as [f, name]}
      {@const n = f === "all" ? queue.length : (counts[f] ?? 0)}
      {#if f === "all" || f === filter || n}<button class="tk-chip" role="tab" aria-selected={filter === f} class:on={filter === f} onclick={() => { chosen = f; shown = PAGE; }}>{name}<span class="n">{n}</span></button>{/if}
    {/each}
    {#if admin && filter !== "all" && visible.length}
      <span class="tk-grow"></span>
      <button class="tk-btn small quiet-danger" onclick={removeAll}><Icon name="trash" size={16} />Remove all {visible.length}</button>
    {/if}
  </div>
  {#if !visible.length}<p class="tk-empty small">Nothing here now.</p>{/if}
{:else}
  <p class="tk-empty"><Icon name="download" size={34} />The queue is empty. Paste links above, or subscribe to channels and playlists.</p>
{/if}

<ul class="tk-queue" class:grid>
  {#each visible.slice(0, shown) as q (q.id)}
    <li class:failed={q.state === "failed"} class:ignored={q.state === "ignored"}>
      <a class="cover" href={`https://www.youtube.com/watch?v=${q.id}`} target="_blank" rel="noreferrer noopener" title="Open on YouTube">
        {#snippet sound()}{#if q.audio_only}<span class="tk-dur"><Icon name="headphones" size={12} />Sound</span>{/if}{/snippet}
        {@render cover(q.id, sound)}
      </a>
      <div class="what">
        <div class="tk-title" title={q.title || q.id}>{q.title || q.id}</div>
        <div class="tk-sub">{[q.channel_name, `added ${ago(q.added_at)}${q.added_by ? ` by ${q.added_by}` : ""}`, q.attempts ? count(q.attempts, "attempt") : null].filter(Boolean).join(" · ")}</div>
        {#if q.replace_height}<div class="tk-sub">Kept already: only its file is downloaded again, at most {q.replace_height}p.</div>{/if}
        {#if q.message}<div class="msg" title={q.message}>{q.message}</div>{/if}
      </div>
      <span class="tk-pill state" class:accent={current?.id === q.id || q.state === "priority"} class:danger={q.state === "failed"}>{current?.id === q.id ? "Downloading" : (stateText[q.state] ?? q.state) + (q.retry_at && q.retry_at * 1000 > Date.now() ? ` after ${clock(q.retry_at)}` : "")}</span>
      {#if admin}
        <div class="acts">
          {#if current?.id !== q.id}<button class="tk-btn small" title="Download this one now: first in line, any wait cleared, the runner started (a run already going takes it next)" onclick={() => act(async () => { const r = await post(`/queue/${q.id}/now`); if (r?.run_refused) throw new Error(`First in line, but not started: ${r.run_refused}`); })}>Now</button>{/if}
          {#if q.state === "failed" || q.state === "ignored"}<button class="tk-btn small" onclick={() => act(() => post(`/queue/${q.id}/retry`))}>Retry</button>{/if}
          {#if (q.state === "pending" || q.state === "priority") && !q.replace_height}<button class="tk-btn small" title="Never download it (a scan does not queue it again)" onclick={() => act(() => post(`/queue/${q.id}/ignore`))}>Ignore</button>{/if}
          <button class="tk-icon-btn" aria-label="Remove from the queue" title="Remove from the queue" onclick={() => act(() => del(`/queue/${q.id}`))}><Icon name="trash" size={17} /></button>
        </div>
      {/if}
    </li>
  {/each}
</ul>
{#if visible.length > shown}<button class="tk-btn" onclick={() => (shown += PAGE)}>Show {Math.min(PAGE, visible.length - shown)} more of {visible.length - shown}</button>{/if}
</section>
