<script>
  // Subscribed channels and playlists: add one (a channel, @handle, playlist, or a video → its channel), see when each
  // was last scanned and what it brought, change its sizes, pause it, scan now. Everyone may look; administrators act.
  import { del, get, patch, post } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import { tasks } from "../lib/tasks.svelte.js";
  import Head from "../lib/Head.svelte";
  import { sure } from "../lib/dialogs.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import Avatar from "../lib/Avatar.svelte";
  import { ago } from "../lib/format.js";

  const admin = $derived(!!session.me?.admin);
  let subs = $state([]);
  let defaults = $state(null);
  let loaded = $state(false);
  let target = $state("");
  let busy = $state(false);
  let note = $state(null);
  let error = $state(null);
  let editing = $state(null); // id of the subscription whose sizes are open

  async function load() {
    try {
      const r = await get("/subscriptions");
      subs = r.subscriptions;
      defaults = r.defaults;
      loaded = true;
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    tasks.changes;
    load();
  });

  async function act(fn, ok) {
    error = null;
    note = null;
    try {
      await fn();
      if (ok) note = ok;
    } catch (e) {
      error = e.message;
    }
    load();
  }

  function subscribe(e) {
    e.preventDefault();
    if (!target.trim()) return;
    busy = true;
    act(async () => {
      const r = await post("/subscriptions", { target: target.trim() });
      target = "";
      note = r.existed
        ? `Already subscribed to ${r.subscription.name}.`
        : `Subscribed to ${r.subscription.name}${r.scan_refused ? `; not scanned yet: ${r.scan_refused}` : "; scanning it now."}`;
    }).finally(() => (busy = false));
  }

  const TABS = [["videos", "Videos"], ["shorts", "Shorts"], ["streams", "Live"]];
  const show = (l) => (l === "off" ? "off" : l === "all" ? "all" : `${l}`);
  function sizes(s) {
    if (!defaults) return "";
    if (s.kind === "playlist") return `newest ${show(s.limits.playlist ?? defaults.playlist)}`;
    return TABS.map(([k, label]) => `${label} ${show(s.limits[k] ?? defaults[k])}`).join(" · ");
  }
  // The size form: an empty field means "the library's default".
  let form = $state({});
  function open(s) {
    editing = editing === s.id ? null : s.id;
    form = { videos: s.limits.videos ?? "", shorts: s.limits.shorts ?? "", streams: s.limits.streams ?? "", playlist: s.limits.playlist ?? "", audio_only: !!s.limits.audio_only };
  }
  function saveSizes(s) {
    const limits = {};
    for (const k of s.kind === "playlist" ? ["playlist"] : ["videos", "shorts", "streams"]) {
      const v = String(form[k]).trim();
      if (v !== "") limits[k] = /^\d+$/.test(v) ? +v : v;
    }
    if (form.audio_only) limits.audio_only = true;
    // Refused (not a number, all or off): the form stays open, with what was typed.
    act(async () => (await patch(`/subscriptions/${s.id}`, { limits }), (editing = null)), "Saved: the next scan uses it.");
  }
  async function unsubscribe(s) {
    if (await sure(`Unsubscribe from ${s.name}?`, "Its videos stay in the library.", "Unsubscribe")) act(() => del(`/subscriptions/${s.id}`));
  }
  const scanning = $derived(tasks.status?.running === "scan");
</script>

<Head title="Subscriptions" n={subs.length || null}>
  {#if admin && subs.length}
    <button class="tk-btn" disabled={scanning} onclick={() => act(() => post("/subscriptions/scan"), "Scanning every active subscription.")}><Icon name="refresh" size={16} />{scanning ? "Scanning…" : "Scan now"}</button>
  {/if}
</Head>

{#if admin}
  <form class="tk-card-box tk-add" onsubmit={subscribe}>
    <div class="row">
      <input class="tk-input" bind:value={target} placeholder="A channel or playlist link, @handle, or any video of the channel" aria-label="Channel or playlist" />
      <button class="tk-btn primary" disabled={busy || !target.trim()}><Icon name="plus" size={18} />{busy ? "Asking YouTube…" : "Subscribe"}</button>
    </div>
    <p class="tk-sub">A scan looks at the newest videos of each tab{defaults ? ` (videos ${show(defaults.videos)}, shorts ${show(defaults.shorts)}, live ${show(defaults.streams)}; playlists ${show(defaults.playlist)})` : ""} and queues what the library does not have; videos you deleted and ignored stay away. Sizes and schedule: <a class="tk-link" href="/settings#subscriptions">Settings</a>.</p>
  </form>
{/if}

{#if error}<p class="tk-error" role="alert">{error}</p>{/if}
{#if note}<p class="tk-ok" role="status">{note}</p>{/if}

{#if loaded && !subs.length}
  <p class="tk-empty"><Icon name="subs" size={34} />No subscriptions yet. {admin ? "Add a channel above: its new videos come in by themselves." : "An administrator adds them."}</p>
{/if}
<ul class="tk-subs">
  {#each subs as s (s.id)}
    <li class:paused={!s.active}>
      <Avatar id={s.id} name={s.name} size={44} />
      <div class="what">
        <div class="name">{#if s.kind === "channel"}<a href={`/channel/${s.id}`}>{s.name}</a>{:else}{s.name}{/if}
          {#if s.kind === "playlist"}<span class="tk-pill">Playlist</span>{/if}{#if !s.active}<span class="tk-pill warn">Paused</span>{/if}</div>
        <div class="tk-sub">{sizes(s)}{s.limits.audio_only ? " · audio only" : ""}</div>
        {#if s.last_error}<div class="msg">{s.last_error}</div>{/if}
      </div>
      <div class="when tk-sub">{#if s.scanned_at}scanned {ago(new Date(s.scanned_at * 1000).toISOString())}<span>{s.last_added ? `${s.last_added} new` : "nothing new"}</span>{:else}not scanned yet{/if}</div>
      {#if admin}
        <div class="acts">
          <button class="tk-icon-btn" title="Scan now" aria-label={`Scan ${s.name} now`} onclick={() => act(() => post("/subscriptions/scan", { ids: [s.id] }), `Scanning ${s.name}.`)}><Icon name="refresh" size={17} /></button>
          <button class="tk-icon-btn" title="How many videos" aria-label={`Sizes of ${s.name}`} aria-expanded={editing === s.id} onclick={() => open(s)}><Icon name="sliders" size={17} /></button>
          <button class="tk-icon-btn" title={s.active ? "Pause" : "Resume"} aria-label={`${s.active ? "Pause" : "Resume"} ${s.name}`} onclick={() => act(() => patch(`/subscriptions/${s.id}`, { active: !s.active }))}><Icon name={s.active ? "pause" : "play"} size={17} /></button>
          <button class="tk-icon-btn" title="Unsubscribe (its videos stay)" aria-label={`Unsubscribe from ${s.name}`} onclick={() => unsubscribe(s)}><Icon name="trash" size={17} /></button>
        </div>
      {/if}
      {#if editing === s.id}
        <form class="sizes" onsubmit={(e) => (e.preventDefault(), saveSizes(s))}>
          {#each s.kind === "playlist" ? [["playlist", "Newest"]] : TABS as [k, label]}
            <label>{label}<input class="tk-input" bind:value={form[k]} placeholder={String(show(defaults?.[k]))} title="a number, all, or off; empty: the library's default" /></label>
          {/each}
          <label class="tk-check" title="Download only the sound of what this subscription finds (podcasts, music)"><input type="checkbox" bind:checked={form.audio_only} /> Audio only</label>
          <button class="tk-btn primary">Save</button>
          <span class="tk-sub">How many of the newest to look at: a number, all, or off. Empty: the library's default.</span>
        </form>
      {/if}
    </li>
  {/each}
</ul>
