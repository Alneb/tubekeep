<script>
  // One channel: its header and its videos, by type.
  import { del, get, patch, post, qs } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { go, param, route } from "../lib/router.svelte.js";
  import Avatar from "../lib/Avatar.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let { id } = $props();
  // A public link to all of the channel's videos (administrators; Settings → Sharing).
  let shared = $state("");
  async function share() {
    const days = prompt("Share link: a public page of this channel's videos, no sign-in needed.\nDays until it stops working (empty: until you remove it):", "30");
    if (days === null) return;
    try {
      const l = await post("/shares", { target: id, expires_days: days.trim() ? +days : null });
      shared = location.origin + l.path;
      await navigator.clipboard?.writeText(shared).catch(() => {});
      if (!l.working) shared += " (public pages are off: Settings → Sharing)";
    } catch (e) {
      shared = `Not made: ${e.message}`;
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
  let total = $state(null);
  // Subscribed? (the button; administrators change it)
  let subscribed = $state(null);
  let subError = $state(null);
  $effect(() => {
    subscribed = null;
    get("/subscriptions").then((r) => (subscribed = r.subscriptions.some((s) => s.id === id && s.active)), () => {});
  });
  async function toggle() {
    subError = null;
    try {
      if (subscribed) {
        if (!confirm(`Unsubscribe from ${ch.name}? Its downloaded videos stay; what is still waiting leaves the queue.`)) return;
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
    if (!confirm(`Download every video ${ch.name} has on YouTube? It can be many.`)) return;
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
  <p class="tk-error">{error}</p>
{:else if ch}
  {#if !noBanner}<img class="tk-banner" src={`/channel-art/${ch.id}/banner`} alt="" onerror={() => (noBanner = true)} />{/if}
  <header class="tk-channel-head">
    <Avatar id={ch.id} name={ch.name} size={72} />
    <div>
      <h1>{ch.name}</h1>
      <div class="tk-sub">{ch.handle ? `${ch.handle} · ` : ""}{count(ch.videos, "video")} · <a class="tk-link" href={`https://www.youtube.com/channel/${ch.id}`} target="_blank" rel="noreferrer">on YouTube</a></div>
    </div>
    {#if subscribed !== null && session.me?.admin}
      <button class="tk-btn" class:primary={!subscribed} onclick={toggle}><Icon name={subscribed ? "check" : "subs"} size={16} />{subscribed ? "Subscribed" : "Subscribe"}</button>
      <button class="tk-btn" onclick={share} title="A public link to this channel's videos (no sign-in)"><Icon name="share" size={16} />Share</button>
      <button class="tk-btn" onclick={downloadOlder} title="Subscribing downloads only what comes out next; this queues all its videos once"><Icon name="download" size={16} />Download older videos</button>
    {:else if subscribed}
      <span class="tk-sub">Subscribed</span>
    {/if}
  </header>
  {#if older}<p class="tk-sub">{older}</p>{/if}
  {#if shared}<p class="tk-sub">Link copied: {shared}</p>{/if}
  {#if subError}<p class="tk-error">{subError}</p>{/if}
  <div class="tk-chips">
    {#each kinds as [k, label]}
      <button class="tk-chip" class:on={kind === k} onclick={() => go(`${route.path}${qs({ kind: k })}`, { replace: true })}>{label}</button>
    {/each}
    {#if total !== null}<span class="n">{total}</span>{/if}
  </div>
  <VideoList path={`/videos${qs({ channel: id, kind })}`} bind:total empty="No videos of this type." />
{/if}
