<script>
  // Text with its links and timestamps live: a timestamp seeks the player, a link opens in a new tab.
  // Built from pieces (lib/text.js), never from HTML, so a description cannot inject markup.
  import { pieces } from "../text.js";
  let { text = "", max = Infinity, onseek } = $props();
  const parts = $derived(pieces(text, max));
</script>

{#each parts as p}{#if p.link}<a href={p.link} target="_blank" rel="noreferrer noopener">{p.link}</a>{:else if p.time !== undefined && onseek}<button class="tk-ts" onclick={() => onseek(p.time)}>{p.text}</button>{:else}{p.text}{/if}{/each}
