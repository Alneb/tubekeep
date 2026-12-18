<script>
  // A stream's chat, replayed in step with the video: the messages up to the playhead, newest at the bottom.
  // Loaded once (it can be tens of thousands of lines); only the last 150 are drawn.
  import { get } from "../api.js";
  import { hue } from "../format.js";
  let { id, time = 0 } = $props();
  let all = $state(null);
  let error = $state(null);
  let box = $state();
  let follow = $state(true);

  $effect(() => {
    get(`/videos/${id}/live_chat`).then((m) => (all = m), (e) => (error = e.message));
  });

  // The count up to the playhead, by binary search: messages are sorted by time.
  const upto = $derived.by(() => {
    if (!all) return 0;
    const ms = time * 1000;
    let lo = 0, hi = all.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (all[mid].at_ms <= ms) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  });
  const shown = $derived(all ? all.slice(Math.max(0, upto - 150), upto) : []);

  $effect(() => {
    shown;
    if (follow && box) box.scrollTop = box.scrollHeight;
  });
</script>

<div class="tk-chat">
  <div class="tk-chat-h">Live chat replay {#if all}<span class="tk-sub">· {all.length.toLocaleString()} messages</span>{/if}</div>
  <div class="tk-chat-list" bind:this={box} onscroll={() => (follow = box.scrollHeight - box.scrollTop - box.clientHeight < 40)}>
    {#if error}<p class="tk-sub">Could not load the chat: {error}.</p>
    {:else if !all}<p class="tk-sub">Loading…</p>
    {:else if !shown.length}<p class="tk-sub">The chat starts as the video plays.</p>{/if}
    {#each shown as m}
      <div class="tk-chat-m" class:paid={m.paid} class:member={m.member}>
        <b style:color={`hsl(${hue(m.author)} 55% 62%)`}>{m.author}</b>
        {#if m.paid}<span class="tk-pill">{m.paid}</span>{/if}
        <span>{m.text}</span>
      </div>
    {/each}
  </div>
  {#if !follow}<button class="tk-btn tk-chat-jump" onclick={() => { follow = true; box.scrollTop = box.scrollHeight; }}>Jump to now</button>{/if}
</div>
