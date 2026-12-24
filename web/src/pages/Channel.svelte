<script>
  // One channel: its header and its videos, by type.
  import { del, get, patch, post, qs } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { go, param, route } from "../lib/router.svelte.js";
  import { editChannel } from "../lib/edit.svelte.js";
  import { isOwn } from "../lib/own.js";
  import Avatar from "../lib/Avatar.svelte";
  import Head from "../lib/Head.svelte";
  import Sort from "../lib/Sort.svelte";
  import Menu from "../lib/Menu.svelte";
  import { shell } from "../lib/shell.svelte.js";
  import { shareLink } from "../lib/actions.js";
  import { sure } from "../lib/dialogs.svelte.js";
  import VideoList from "../lib/VideoList.svelte";
  import { ago, count } from "../lib/format.js";

  let { id } = $props();
  // A public link to all of the channel's videos (administrators; Settings, Sharing).
  let shared = $state(null);
  async function share() {
    try {
      shared = (await shareLink(id, `all videos of ${ch.name}`)) ?? shared;
    } catch (e) {
      subError = `No link was made: ${e.message}`;
    }
  }
  let ch = $state(null);
  let error = $state(null);
  $effect(() => {
    ch = null;
    error = null;
    get(`/channels/${encodeURIComponent(id)}`).then((c) => (ch = c), (e) => (error = e.message));
  });
  const kinds = [["", "All"], ["video", "Videos"], ["short", "Shorts"], ["live", "Live"]];
  const kind = $derived((route.search, param("kind") || ""));
  const sort = $derived((route.search, param("sort") || ""));
  const watched = $derived((route.search, param("watched") || ""));
  const pick = (k, v) => go(`${route.path}${qs({ kind, sort, watched, [k]: v })}`, { replace: true });
  const order = (o) => pick("sort", o === "newest" ? "" : o);
  let total = $state(null);
  let more = $state(null); // the header's menu: was it a finger?
  let moreButton = $state();
  // Subscribed? (the button; administrators change it)
  let subscribed = $state(null);
  let subError = $state(null);
  $effect(() => {
    subscribed = null;
    if (!isOwn(id)) get("/subscriptions").then((r) => (subscribed = r.subscriptions.some((s) => s.id === id && s.active)), () => {});
  });
  async function toggle() {
    subError = null;
    try {
      if (subscribed) {
        if (!(await sure(`Unsubscribe from ${ch.name}?`, "Its downloaded videos stay; what is still waiting leaves the queue.", "Unsubscribe"))) return;
        await del(`/subscriptions/${id}`);
        subscribed = false;
      } else {
        const r = await post("/subscriptions", { target: id });
        if (!r.subscription.active) await patch(`/subscriptions/${id}`, { active: true });
        subscribed = true;
      }
    } catch (e) {
      subError = e.message;
    }
  }
  // A subscription takes what comes out next; this takes everything the channel has, once.
  let older = $state(null);
  async function downloadOlder() {
    if (!(await sure("Download all older videos?", `Everything ${ch.name} has on YouTube joins the queue, once. It can be many.`, "Download all", false))) return;
    subError = null;
    try {
      const r = await post("/subscriptions", { target: id, all: true });
      older = r.scan_refused ? `Not started: ${r.scan_refused}` : "Listing the channel: its videos join the download queue.";
    } catch (e) {
      subError = e.message;
    }
  }
  let noBanner = $state(false);
</script>

{#if error}
  <Head title="Channel" />
  <p class="tk-error">{error}</p>
{:else if ch}
  {#if !noBanner}<img class="tk-banner" src={`/channel-art/${ch.id}/banner`} alt="" onerror={() => (noBanner = true)} />{/if}
  <header class="tk-channel-head">
    <Avatar id={ch.id} name={ch.name} size={shell.phone ? 64 : 104} />
    <div class="who">
      <Head title={ch.name} />
      <div class="tk-sub">{ch.handle ? `${ch.handle} · ` : ""}{count(ch.videos, "video")}{ch.latest ? ` · latest ${ago(ch.latest)}` : ""}{#if !isOwn(ch.id)} · <a class="tk-link" href={`https://www.youtube.com/channel/${ch.id}`} target="_blank" rel="noreferrer">on YouTube</a>{/if}</div>
    </div>
    <div class="acts">
      {#if isOwn(ch.id)}
        {#if session.me?.admin}
          <a class="tk-btn" href="/add"><Icon name="plus" size={17} />Add videos</a>
          <button class="tk-btn" onclick={() => editChannel(ch, async () => (ch = await get(`/channels/${encodeURIComponent(id)}`)))}><Icon name="edit" size={17} />Edit</button>
          <button class="tk-btn" onclick={share} title="A public link to this channel's videos (no sign-in)"><Icon name="share" size={17} />Share</button>
        {/if}
      {:else if subscribed !== null && session.me?.admin}
        <button class="tk-btn" class:primary={!subscribed} class:on={subscribed} onclick={toggle}><Icon name={subscribed ? "check" : "subs"} size={17} />{subscribed ? "Subscribed" : "Subscribe"}</button>
        <button class="tk-btn" onclick={share} title="A public link to this channel's videos (no sign-in)"><Icon name="share" size={17} />Share</button>
        <button class="tk-btn" bind:this={moreButton} aria-label="More" aria-haspopup="menu" aria-expanded={!!more} onclick={(e) => (more = more ? null : { sheet: shell.phone || e.pointerType === "touch" })}><Icon name="more" size={18} /></button>
      {:else if subscribed}
        <span class="tk-pill"><Icon name="check" size={14} />Subscribed</span>
      {/if}
    </div>
  </header>
  {#if more}<Menu anchor={moreButton} sheet={more.sheet} onclose={() => (more = null)} pages={{ main: { title: ch.name, rows: [
    { icon: "download", label: "Download older videos", on: downloadOlder },
    { note: "Subscribing brings only what comes out next; this queues all its videos once." },
  ] } }} />{/if}
  {#if older}<p class="tk-ok">{older}</p>{/if}
  {#if shared}<p class="tk-ok">{shared.copied ? "Link copied" : "Link made"}: <a class="tk-link" href={shared.url} target="_blank" rel="noreferrer">{shared.url}</a></p>{/if}
  {#if subError}<p class="tk-error">{subError}</p>{/if}
  {#snippet filters()}
    {#each kinds as [k, label]}
      <button class="tk-chip" class:on={kind === k} aria-pressed={kind === k} onclick={() => pick("kind", k)}>{label}{#if kind === k && total !== null}<span class="n">{total.toLocaleString()}</span>{/if}</button>
    {/each}
    <span class="gap"></span>
    {#each [["false", "Unwatched"], ["true", "Watched"]] as [w, label]}
      <button class="tk-chip" class:on={watched === w} aria-pressed={watched === w} onclick={() => pick("watched", watched === w ? "" : w)}>{label}</button>
    {/each}
    <Sort value={sort} onpick={order} />
  {/snippet}
  <VideoList bulk own {filters} {sort} onsort={order} path={`/videos${qs({ channel: id, kind, sort, watched })}`} bind:total empty="No video fits these choices." />
{/if}
