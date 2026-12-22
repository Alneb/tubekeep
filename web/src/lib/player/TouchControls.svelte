<script>
  // The player's controls for fingers. The picture itself never plays or pauses (Player.svelte takes its taps and
  // only shows or hides this layer): that is the big button's job, with the skips well apart from it. On top the way
  // back and the title, at the bottom the time, full screen and a thick seek bar; everything else is in one sheet.
  import Icon from "../Icon.svelte";
  import SeekBar from "./SeekBar.svelte";
  import { duration as fmt } from "../format.js";

  let { title, playing, full, time, duration, chapter = "", captions = null, menuOpen = false, bar, onback, onplay, onskip, oncaptions, onmenu, onfull } = $props();
</script>

<div class="tk-tc">
  <div class="tk-tc-top">
    {#if onback}<button class="tk-tc-btn" onclick={onback} aria-label={full ? "Leave full screen" : "Back"}><Icon name={full ? "down" : "back"} size={26} /></button>{/if}
    <span class="tk-tc-title">{title}</span>
    {#if captions !== null}<button class="tk-tc-btn" class:on={captions} onclick={oncaptions} aria-label="Captions" aria-pressed={captions}><Icon name="captions" size={24} /></button>{/if}
    <button class="tk-tc-btn" onclick={(e) => onmenu(e.currentTarget)} aria-label="Settings" aria-haspopup="menu" aria-expanded={menuOpen}><Icon name="settings" size={24} /></button>
  </div>
  <div class="tk-tc-mid">
    <button class="tk-tc-btn tk-tc-skip" onclick={() => onskip(-10)} aria-label="Back 10 seconds"><Icon name="back10" size={34} /></button>
    <button class="tk-tc-btn tk-tc-play" onclick={onplay} aria-label={playing ? "Pause" : "Play"}><Icon name={playing ? "pause" : "play"} size={38} /></button>
    <button class="tk-tc-btn tk-tc-skip" onclick={() => onskip(10)} aria-label="Forward 10 seconds"><Icon name="fwd10" size={34} /></button>
  </div>
  <div class="tk-tc-low">
    <div class="tk-tc-row">
      <span class="tk-tc-time">{fmt(time)} / {fmt(duration)}</span>
      <span class="tk-tc-chapter">{chapter}</span>
      <button class="tk-tc-btn" onclick={onfull} aria-label={full ? "Leave full screen" : "Full screen"}><Icon name={full ? "fullscreenExit" : "fullscreen"} size={24} /></button>
    </div>
    <SeekBar {duration} {time} {...bar} />
  </div>
</div>
