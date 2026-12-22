<script>
  // One video in a grid or row: the picture (length, badges, progress), the channel's avatar, the title, the channel
  // and when it was uploaded, and its menu. `mine` is the user's state from /mine; `changed` turns the menu on.
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import VideoPicture from "./VideoPicture.svelte";
  import { ago } from "./format.js";
  import { openVideoMenu } from "./videoMenu.svelte.js";
  let { v, mine = null, compact = false, href = null, changed = null, own = false, on = false, pick = null } = $props();
  const line = $derived([compact || own ? null : v.channel_name, ago(v.upload_date), v.kind === "short" ? "Short" : null].filter(Boolean).join(" · "));
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<article class="tk-card" class:compact class:tk-seen={!compact && mine?.watched_at} class:tk-pick={pick} class:on
  role={pick ? "checkbox" : undefined} aria-checked={pick ? on : undefined} aria-label={pick ? v.title : undefined} tabindex={pick ? 0 : undefined} onclick={pick} onkeydown={pick}>
  <VideoPicture {v} {mine} />
  <div class="tk-meta">
    {#if !compact && !own}<Avatar id={v.channel_id} name={v.channel_name} size={32} />{/if}
    <div class="text">
      <div class="tk-title" title={v.title}>{v.title}</div>
      {#if compact}<div class="tk-sub">{v.channel_name}</div>{/if}
      <div class="tk-sub">{line}</div>
    </div>
    {#if changed && !pick}<button class="tk-icon-btn tk-more" aria-label={`Menu of ${v.title}`} aria-haspopup="menu" onclick={(e) => openVideoMenu(e, v, mine, changed)}><Icon name="more" size={19} /></button>{/if}
  </div>
  <a class="link" href={href ?? `/watch/${v.id}`} aria-label={v.title}></a>
</article>
