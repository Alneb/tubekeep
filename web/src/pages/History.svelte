<script>
  // What the signed-in user played or marked watched, most recent first.
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let total = $state(null);
</script>

<div class="tk-section-head">
  <h2>History</h2>
  {#if total !== null}<span class="n">{count(total, "video")}</span>{/if}
</div>
<p class="tk-hint">Videos you started or marked as watched. Marking one unwatched takes it off this list.</p>
<VideoList bulk path="/history" bind:total empty="Nothing watched yet." />
