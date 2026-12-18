<script>
  // Every channel in the library, by name.
  import { get } from "../lib/api.js";
  import Avatar from "../lib/Avatar.svelte";
  import { ago, count } from "../lib/format.js";

  let list = $state([]);
  let total = $state(null);
  let error = $state(null);
  let page = 0;
  async function more() {
    try {
      const p = await get(`/channels?page=${page + 1}&size=200`);
      page = p.page;
      total = p.total;
      list = [...list, ...p.items];
    } catch (e) {
      error = e.message;
    }
  }
  $effect(() => {
    more();
  });
</script>

<div class="tk-section-head"><h2>Channels</h2>{#if total !== null}<span class="n">{total}</span>{/if}</div>
{#if error}<p class="tk-error">{error}</p>{:else if total === 0}<p class="tk-empty">No channels yet.</p>{/if}
<div class="tk-channels">
  {#each list as c (c.id)}
    <a class="tk-channel" href={`/channel/${c.id}`}>
      <Avatar id={c.id} name={c.name} size={44} />
      <div><div class="name">{c.name}</div><div class="tk-sub">{count(c.videos, "video")}{c.latest ? ` · latest ${ago(c.latest)}` : ""}</div></div>
    </a>
  {/each}
</div>
{#if total !== null && list.length < total}<button class="tk-btn" onclick={more}>More channels</button>{/if}
