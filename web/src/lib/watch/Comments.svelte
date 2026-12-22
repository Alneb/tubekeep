<script>
  // Comments as threads: top-level comments (pinned first) with their replies folded under them. "Top" keeps
  // yt-dlp's order (YouTube's ranking at download time); "Newest" sorts by date. Avatars are drawn locally from
  // the name: the originals live on Google's servers, and showing them would tell Google who is watching. On a phone
  // (`under`: the picture's box) the page has a line with the first one, which opens them all as a sheet.
  import { get } from "../api.js";
  import { ago, count } from "../format.js";
  import Avatar from "../Avatar.svelte";
  import Icon from "../Icon.svelte";
  import Menu from "../Menu.svelte";
  import Under from "./Under.svelte";
  import Rich from "./Rich.svelte";
  import { spoiler } from "../text.js";
  let { id, max = Infinity, onseek, channel = "", channelId = null, under = null } = $props();

  let all = $state(null);
  let error = $state(null);
  let order = $state("top");
  let limit = $state(30);
  let open = $state({});

  $effect(() => {
    get(`/videos/${id}/comments`).then((c) => (all = c), (e) => (error = e.message));
  });

  const threads = $derived.by(() => {
    if (!all) return [];
    // A reply may answer a reply: every reply goes under its thread's top comment, as on YouTube.
    const byId = new Map(all.map((c) => [c.id, c]));
    const rootOf = (c) => {
      for (let i = 0; c.parent && byId.has(c.parent) && i < 50; i++) c = byId.get(c.parent);
      return c;
    };
    const replies = new Map();
    const tops = [];
    for (const c of all) {
      const r = c.parent ? rootOf(c) : c;
      if (r === c) tops.push(c);
      else (replies.get(r.id) ?? replies.set(r.id, []).get(r.id)).push(c);
    }
    const sorted = order === "new" ? [...tops].sort((a, b) => (b.timestamp ?? 0) - (a.timestamp ?? 0)) : tops;
    const pinned = sorted.filter((c) => c.pinned);
    return [...pinned, ...sorted.filter((c) => !c.pinned)].map((c) => ({ c, replies: (replies.get(c.id) ?? []).sort((a, b) => (a.timestamp ?? 0) - (b.timestamp ?? 0)) }));
  });
  let opened = $state(new Set()); // comments whose spoiler is shown
  let whole = $state(new Set()); // long ones shown in full
  let sorting = $state(null); // the order's menu
  let sortButton = $state();
  let sheet = $state(false);
  const ORDERS = [["top", "Top comments"], ["new", "Newest first"]];
  // Longer than four lines, or about to be: folded behind "Read more".
  const long = (t) => t.length > 330 || t.split("\n").length > 4;
  const when = (c) => (c.timestamp ? ago(new Date(c.timestamp * 1000).toISOString()) : "");
</script>

{#snippet one(c)}
  {@const sp = spoiler(c.text)}
  {@const folded = long(sp.shown) && !whole.has(c.id)}
  <div class="tk-comment">
    <Avatar id={c.by_uploader ? channelId : c.author} name={c.by_uploader && channel ? channel : c.author.replace(/^@/, "")} size={c.parent ? 26 : 40} />
    <div class="body">
      {#if c.pinned}<div class="pinned"><Icon name="pin" size={13} />Pinned{channel ? ` by ${channel}` : ""}</div>{/if}
      <div class="who"><b class:uploader={c.by_uploader}>{c.author}{#if c.verified}<span title="Verified"><Icon name="check" size={12} /></span>{/if}</b><span>{when(c)}</span></div>
      <p class:folded><Rich text={sp.shown} {max} {onseek} /></p>
      {#if long(sp.shown)}<button class="tk-more-text" onclick={() => { const s = new Set(whole); folded ? s.add(c.id) : s.delete(c.id); whole = s; }}>{folded ? "Read more" : "Show less"}</button>{/if}
      {#if sp.hidden}
        {#if opened.has(c.id)}<p><Rich text={sp.hidden} {max} {onseek} /></p>
        {:else}<button class="tk-more-text spoiler" onclick={() => (opened = new Set(opened).add(c.id))} title="The comment hides this part behind blank lines">Show the spoiler</button>{/if}
      {/if}
      {#if c.likes || c.hearted}
        <div class="acts">
          {#if c.likes}<span class="likes" title="Likes"><Icon name="thumbUp" size={16} />{c.likes.toLocaleString()}</span>{/if}
          {#if c.hearted}<span class="heart" title={`${channel || "The creator"} liked this`}><Avatar id={channelId} name={channel || "♥"} size={22} /><Icon name="heart" size={14} /></span>{/if}
        </div>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet everything()}
  {#each threads.slice(0, limit) as t (t.c.id)}
    {@render one(t.c)}
    {#if t.replies.length}
      <div class="tk-replies">
        <button class="tk-link" aria-expanded={!!open[t.c.id]} onclick={() => (open[t.c.id] = !open[t.c.id])}><Icon name={open[t.c.id] ? "up" : "down"} size={17} />{count(t.replies.length, "reply", "replies")}</button>
        {#if open[t.c.id]}{#each t.replies as r (r.id)}{@render one(r)}{/each}{/if}
      </div>
    {/if}
  {/each}
  {#if threads.length > limit}<button class="tk-btn" onclick={() => (limit += 50)}>Show more ({(threads.length - limit).toLocaleString()} left)</button>{/if}
{/snippet}

<div class="tk-comments">
  {#if error}<p class="tk-error">Could not load the comments: {error}.</p>
  {:else if !all}<p class="tk-sub">Loading the comments…</p>
  {:else if !all.length}<p class="tk-sub">No comments were kept for this video.</p>
  {:else if under}
    <button class="tk-preview" onclick={() => (sheet = true)} aria-haspopup="dialog">
      <b>Comments<span class="n">{all.length.toLocaleString()}</span></b>
      <span class="first"><Avatar id={threads[0].c.author} name={threads[0].c.author.replace(/^@/, "")} size={26} /><span>{spoiler(threads[0].c.text).shown}</span><Icon name="right" size={18} /></span>
    </button>
    {#if sheet}
      <Under title="Comments" n={all.length.toLocaleString()} top={under} onclose={() => (sheet = false)}>
        <div class="tk-chips">{#each ORDERS as [o, label]}<button class="tk-chip" class:on={order === o} aria-pressed={order === o} onclick={() => (order = o)}>{label.split(" ")[0]}</button>{/each}</div>
        {@render everything()}
      </Under>
    {/if}
  {:else}
    <div class="tk-comments-h">
      <h2 title={threads.length !== all.length ? `in ${count(threads.length, "thread")}` : undefined}>{count(all.length, "comment")}</h2>
      <button class="sort" bind:this={sortButton} aria-haspopup="menu" aria-expanded={!!sorting} onclick={(e) => (sorting = sorting ? null : { sheet: e.pointerType === "touch" })}><Icon name="sort" size={18} />{ORDERS.find(([o]) => o === order)[1]}</button>
      {#if sorting}<Menu anchor={sortButton} sheet={sorting.sheet} width={210} onclose={() => (sorting = null)} pages={{ main: { title: "Order", rows: ORDERS.map(([o, label]) => ({ label, checked: o === order, close: true, on: () => (order = o) })) } }} />{/if}
    </div>
    {@render everything()}
  {/if}
</div>
