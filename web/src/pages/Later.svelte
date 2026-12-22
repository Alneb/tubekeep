<script>
  // The signed-in user's Watch later list, oldest first.
  import Head from "../lib/Head.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let total = $state(null);
</script>

<Head title="Watch later" n={total === null ? null : count(total, "video")} />
<p class="tk-hint">Videos you saved for later, oldest first. Use the Watch later button under a video to add or remove it.</p>
<VideoList bulk path="/later" bind:total icon="clock" empty="Nothing saved for later." />
