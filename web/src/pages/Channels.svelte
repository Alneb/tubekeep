<script>
  // Every channel in the library, by name.
  import { get } from "../lib/api.js";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
  import Avatar from "../lib/Avatar.svelte";
  import { ago, count } from "../lib/format.js";

  let list = $state([]);
  let total = $state(null);
  let error = $state(null);
  let page = 0;
  let busy = $state(false);
  async function more() {
    busy = true;
    error = null;
    try {
      const p = await get(`/channels?page=${page + 1}&size=200`);
      page = p.page;
      total = p.total;
      list = [...list, ...p.items];
    } catch (e) {
      error = e.message;
    } finally {
      busy = false;
    }
  }
  $effect(() => {
    more();
  });
</script>

<Head title="Channels" n={total} />
{#if error}<p class="tk-error">{error}</p>{:else if total === 0}<p class="tk-empty"><Icon name="channels" size={34} />No channels yet. They appear with their first video.</p>{/if}
<div class="tk-channels">
  {#each list as c (c.id)}
    <a class="tk-channel" href={`/channel/${c.id}`}>
      <Avatar id={c.id} name={c.name} size={56} />
      <div><div class="name">{c.name}</div><div class="tk-sub">{count(c.videos, "video")}{c.latest ? ` · latest ${ago(c.latest)}` : ""}</div></div>
    </a>
  {/each}
</div>
{#if total !== null && list.length < total}<button class="tk-btn" disabled={busy} onclick={more}>More channels</button>{/if}
