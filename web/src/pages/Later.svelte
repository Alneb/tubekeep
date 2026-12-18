<script>
  // The signed-in user's Watch later list, oldest first.
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let total = $state(null);
</script>

<div class="tk-section-head">
  <h2>Watch later</h2>
  {#if total !== null}<span class="n">{count(total, "video")}</span>{/if}
</div>
<p class="tk-hint">Videos you saved for later, oldest first. Use the Watch later button under a video to add or remove it.</p>
<VideoList bulk path="/later" bind:total empty="Nothing saved for later." />
