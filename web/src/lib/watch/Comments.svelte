<script>
  // Comments as threads: top-level comments (pinned first) with their replies folded under them. "Top" keeps
  // yt-dlp's order (YouTube's ranking at download time); "Newest" sorts by date. Avatars are drawn locally from
  // the name: the originals live on Google's servers, and showing them would tell Google who is watching.
  import { get } from "../api.js";
  import { ago, count } from "../format.js";
  import Avatar from "../Avatar.svelte";
  import Icon from "../Icon.svelte";
  import Rich from "./Rich.svelte";
  import { spoiler } from "../text.js";
  let { id, max = Infinity, onseek } = $props();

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
  const when = (c) => (c.timestamp ? ago(new Date(c.timestamp * 1000).toISOString()) : "");
</script>

{#snippet one(c)}
  {@const sp = spoiler(c.text)}
  <div class="tk-comment">
    <Avatar id={c.author} name={c.author.replace(/^@/, "")} size={c.parent ? 26 : 34} />
    <div class="body">
      <div class="who">
        <b class:uploader={c.by_uploader}>{c.author}</b>{#if c.verified} ✓{/if}
        <span class="tk-sub">{when(c)}</span>
        {#if c.pinned}<span class="tk-sub mark"><Icon name="pin" size={13} />Pinned</span>{/if}
      </div>
      <p><Rich text={sp.shown} {max} {onseek} /></p>
      {#if sp.hidden}
        {#if opened.has(c.id)}<p><Rich text={sp.hidden} {max} {onseek} /></p>
        {:else}<button class="tk-link spoiler" onclick={() => (opened = new Set(opened).add(c.id))} title="The comment hides this part behind blank lines">Show the spoiler</button>{/if}
      {/if}
      <div class="tk-sub acts">
        {#if c.likes}<span class="mark"><Icon name="thumbUp" size={13} />{c.likes.toLocaleString()}</span>{/if}
        {#if c.hearted}<span class="mark heart"><Icon name="heart" size={13} />by the creator</span>{/if}
      </div>
    </div>
  </div>
{/snippet}

<div class="tk-comments">
  {#if error}<p class="tk-sub">Could not load the comments: {error}.</p>
  {:else if !all}<p class="tk-sub">Loading…</p>
  {:else if !all.length}<p class="tk-sub">No comments were kept for this video.</p>
  {:else}
    <div class="tk-comments-h">
      <b>{count(all.length, "comment")}</b>{#if threads.length !== all.length}<span class="tk-sub">in {count(threads.length, "thread")}</span>{/if}
      <div class="tk-seg">
        <button class:on={order === "top"} onclick={() => (order = "top")}>Top</button>
        <button class:on={order === "new"} onclick={() => (order = "new")}>Newest</button>
      </div>
    </div>
    {#each threads.slice(0, limit) as t (t.c.id)}
      {@render one(t.c)}
      {#if t.replies.length}
        <div class="tk-replies">
          <button class="tk-link" onclick={() => (open[t.c.id] = !open[t.c.id])}>{open[t.c.id] ? "Hide" : "Show"} {count(t.replies.length, "reply", "replies")}</button>
          {#if open[t.c.id]}{#each t.replies as r (r.id)}{@render one(r)}{/each}{/if}
        </div>
      {/if}
    {/each}
    {#if threads.length > limit}<button class="tk-btn" onclick={() => (limit += 50)}>Show more ({threads.length - limit} left)</button>{/if}
  {/if}
</div>
