<script>
  // One video in a grid or row: 16:9 thumbnail (duration, badges, progress, ✓ when watched), then the channel's
  // avatar, the title, the channel and when it was uploaded. `mine` is the user's state from /mine.
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import { ago, duration, isGone } from "./format.js";
  let { v, mine = null, compact = false, href = null } = $props();
  let broken = $state(false);
  const progress = $derived(mine && v.duration_s && !mine.watched_at ? Math.min(100, (100 * mine.position_s) / v.duration_s) : 0);
</script>

<a class="tk-card" class:compact href={href ?? `/watch/${v.id}`}>
  <div class="tk-thumb">
    {#if !broken}<img src={`${v.thumb_url}?w=320`} srcset={`${v.thumb_url}?w=320 320w, ${v.thumb_url}?w=640 640w`}
      sizes="(max-width: 600px) 100vw, 360px" alt="" loading="lazy" decoding="async" onerror={() => (broken = true)} />{/if}
    {#if mine?.watched_at}<div class="tk-watched"><Icon name="check" size={28} /></div>{/if}
    {#if isGone(v)}<span class="tk-flag gone">Gone from YouTube</span>{/if}
    {#if !v.media_url}<span class="tk-flag nofile">No file</span>{/if}
    {#if v.duration_s}<span class="tk-dur">{v.kind === "live" ? "● " : ""}{duration(v.duration_s)}</span>{/if}
    {#if progress > 0}<div class="tk-progress"><i style={`width:${progress}%`}></i></div>{/if}
  </div>
  <div class="tk-meta">
    {#if !compact}<Avatar id={v.channel_id} name={v.channel_name} size={32} />{/if}
    <div class="text">
      <div class="tk-title" title={v.title}>{v.title}</div>
      <div class="tk-sub">{v.channel_name}</div>
      <div class="tk-sub">{ago(v.upload_date)}{v.kind === "short" ? " · Short" : ""}</div>
    </div>
  </div>
</a>
