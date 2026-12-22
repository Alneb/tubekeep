<script>
  // A video's thumbnail with what lies on it: its length, gone or without a file, how far the user is.
  import Icon from "./Icon.svelte";
  import { duration, isGone } from "./format.js";
  let { v, mine = null, sizes = "(max-width: 600px) 100vw, 360px" } = $props();
  let broken = $state(false);
  const progress = $derived(mine && v.duration_s && !mine.watched_at ? Math.min(100, (100 * mine.position_s) / v.duration_s) : 0);
</script>

<span class="tk-thumb">
  {#if !broken}<img src={`${v.thumb_url}?w=320`} srcset={`${v.thumb_url}?w=320 320w, ${v.thumb_url}?w=640 640w`} {sizes} alt="" loading="lazy" decoding="async" onerror={() => (broken = true)} />{/if}
  {#if isGone(v)}<span class="tk-flag gone">Gone</span>
  {:else if !v.media_url}<span class="tk-flag">No file</span>
  {:else if mine?.watched_at}<span class="tk-flag seen"><Icon name="check" size={13} />Watched</span>{/if}
  {#if progress > 0}<span class="tk-progress"><i style:width={`${progress}%`}></i></span>{/if}
  {#if v.duration_s}<span class="tk-dur">{#if v.audio}<Icon name="headphones" size={12} />{/if}{v.kind === "live" ? "● " : ""}{duration(v.duration_s)}</span>{/if}
</span>
