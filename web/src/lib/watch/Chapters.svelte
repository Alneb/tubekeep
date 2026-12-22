<script>
  // The chapters as a strip under the video: a picture of each (made by the server from the file, see docs/API.md),
  // when it starts and its name. The one that plays is marked and kept in view, unless the viewer moved the strip.
  import Icon from "../Icon.svelte";
  import { duration } from "../format.js";
  let { chapters, time, onseek, pictures = null } = $props();

  let strip = $state();
  let moved = 0;
  let ends = $state({ left: false, right: false });
  const here = $derived(chapters.findLastIndex((c) => time >= c.start_s));
  let broken = $state(new Set());
  const measure = () => strip && (ends = { left: strip.scrollLeft > 4, right: strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 4 });
  $effect(() => {
    const el = strip?.children[here];
    if (!el || Date.now() - moved < 6000) return;
    const left = el.offsetLeft - strip.clientWidth / 3;
    if (Math.abs(left - strip.scrollLeft) > strip.clientWidth / 4) strip.scrollTo({ left, behavior: "smooth" });
  });
  $effect(() => {
    if (!strip) return;
    const o = new ResizeObserver(measure);
    o.observe(strip);
    return () => o.disconnect();
  });
  function page(dir) {
    moved = Date.now();
    strip.scrollBy({ left: dir * strip.clientWidth * 0.8, behavior: "smooth" });
  }
</script>

<div class="tk-chapters" class:plain={!pictures}>
  <ol bind:this={strip} onscroll={measure} onwheel={() => (moved = Date.now())} ontouchmove={() => (moved = Date.now())} aria-label="Chapters">
    {#each chapters as c, i}
      <li class:on={i === here}>
        <button onclick={() => onseek(c.start_s)} aria-current={i === here ? "true" : undefined} title={c.title}>
          {#if pictures && !broken.has(i)}<span class="tk-thumb"><img src={`${pictures}/at/${Math.floor(c.start_s)}`} alt="" loading="lazy" decoding="async" onerror={() => (broken = new Set(broken).add(i))} /></span>{/if}
          <span class="t">{duration(c.start_s)}</span><span class="name">{c.title}</span>
        </button>
      </li>
    {/each}
  </ol>
  {#if ends.left}<button class="go left" onclick={() => page(-1)} aria-label="Earlier chapters"><Icon name="back" size={20} /></button>{/if}
  {#if ends.right}<button class="go right" onclick={() => page(1)} aria-label="Later chapters"><Icon name="right" size={20} /></button>{/if}
</div>
