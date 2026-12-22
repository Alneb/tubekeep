<script>
  // One video as a row of the list. On a phone the channel and the date go under the title.
  import Icon from "./Icon.svelte";
  import VideoPicture from "./VideoPicture.svelte";
  import { ago, availabilityText, day, duration, isGone } from "./format.js";
  import { bytes, codecName } from "./mediainfo.js";
  import { openVideoMenu } from "./videoMenu.svelte.js";
  let { v, mine = null, changed = null, own = false, on = false, pick = null } = $props();
  const part = $derived(mine && !mine.watched_at && v.duration_s && mine.position_s > 0 ? Math.max(1, Math.round((100 * mine.position_s) / v.duration_s)) : 0);
  const state = $derived(isGone(v) ? "gone" : !v.media_url ? "none" : mine?.watched_at ? "seen" : part ? "part" : "new");
  const quality = $derived(v.audio ? "Sound only" : [v.height ? `${v.height}p` : "", v.vcodec ? codecName(v.vcodec) : ""].filter(Boolean).join(" "));
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div class="tk-vrow" class:tk-pick={pick} class:on role={pick ? "checkbox" : undefined} aria-checked={pick ? on : undefined} aria-label={pick ? v.title : undefined}
  tabindex={pick ? 0 : undefined} onclick={pick} onkeydown={pick}>
  <VideoPicture {v} {mine} sizes="140px" />
  <div>
    <div class="tk-title" title={v.title}>{v.title}</div>
    <div class="tk-sub under">{[own ? null : v.channel_name, ago(v.upload_date), v.kind === "short" ? "Short" : null].filter(Boolean).join(" · ")}</div>
  </div>
  <a class="cell chan" href={`/channel/${v.channel_id}`}>{v.channel_name}</a>
  <span class="cell date" title={ago(v.upload_date)}>{day(v.upload_date)}</span>
  <span class="cell num">{v.kind === "live" ? "● " : ""}{duration(v.duration_s)}</span>
  <span class="cell quality">{quality}</span>
  <span class="cell num size">{v.bytes ? bytes(v.bytes) : ""}</span>
  <span class={`cell state ${state}`} title={isGone(v) ? availabilityText[v.availability] : undefined}>
    {#if state === "seen"}<Icon name="check" size={15} />Watched{:else if state === "part"}{part} %{:else if state === "gone"}Gone{:else if state === "none"}No file{:else}New{/if}
  </span>
  {#if changed && !pick}<button class="tk-icon-btn tk-more" aria-label={`Menu of ${v.title}`} aria-haspopup="menu" onclick={(e) => openVideoMenu(e, v, mine, changed)}><Icon name="more" size={20} /></button>{:else}<span></span>{/if}
  <a class="link" href={`/watch/${v.id}`} aria-label={v.title}></a>
</div>
