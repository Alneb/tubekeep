<script>
  // What the signed-in user played or marked watched, most recent first.
  import Head from "../lib/Head.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let total = $state(null);
</script>

<Head title="History" n={total === null ? null : count(total, "video")} />
<p class="tk-hint">Videos you started or marked as watched. Marking one unwatched takes it off this list.</p>
<VideoList bulk path="/history" bind:total icon="history" empty="Nothing watched yet." />
