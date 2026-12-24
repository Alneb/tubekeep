<script>
  // A channel's picture when the library has one (`poster.jpg`), else its
  // initial on a colour from its id. Users (neither YouTube's `UC…` nor own ids) always get the initial.
  import { isOwn } from "./own.js";
  import { hue } from "./format.js";
  let { id, name, size = 30 } = $props();
  let failed = $state(false);
  const pic = $derived(!failed && id && (/^UC[\w-]{22}$/.test(id) || isOwn(id)) ? `/channel-art/${id}/poster${size <= 48 ? "?w=96" : ""}` : null);
</script>

<span class="tk-avatar" style={`background:hsl(${hue(id || name)} 45% 42%);width:${size}px;height:${size}px;font-size:${size * 0.4}px`}>{(name || "?")[0].toUpperCase()}{#if pic}<img src={pic} alt="" loading="lazy" decoding="async" onerror={() => (failed = true)} />{/if}</span>
