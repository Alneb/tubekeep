<script>
  // One channel: its header and its videos, by type.
  import { del, get, post, qs } from "../lib/api.js";
  import { session } from "../lib/session.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { go, param, route } from "../lib/router.svelte.js";
  import Avatar from "../lib/Avatar.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let { id } = $props();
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
    get("/subscriptions").then((r) => (subscribed = r.subscriptions.some((s) => s.id === id)), () => {});
  });
  async function toggle() {
    subError = null;
    try {
      if (subscribed) {
        if (!confirm(`Unsubscribe from ${ch.name}? Its videos stay.`)) return;
        await del(`/subscriptions/${id}`);
        subscribed = false;
      } else {
        await post("/subscriptions", { target: id });
        subscribed = true;
      }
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
    {:else if subscribed}
      <span class="tk-sub">Subscribed</span>
    {/if}
  </header>
  {#if subError}<p class="tk-error">{subError}</p>{/if}
  <div class="tk-chips">
    {#each kinds as [k, label]}
      <button class="tk-chip" class:on={kind === k} onclick={() => go(`${route.path}${qs({ kind: k })}`, { replace: true })}>{label}</button>
    {/each}
    {#if total !== null}<span class="n">{total}</span>{/if}
  </div>
  <VideoList path={`/videos${qs({ channel: id, kind })}`} bind:total empty="No videos of this type." />
{/if}
