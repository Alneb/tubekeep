<script>
  // A phone's sheet under the video: the comments, the transcript or the chat, with the picture still in view (held
  // sideways, at its side). Esc and Android's Back close it.
  import { onMount } from "svelte";
  import Icon from "../Icon.svelte";
  let { title, n = null, top = null, onclose, children } = $props();
  let y = $state(0);
  let was;
  const layer = (el) => {
    if (!el.showPopover) return;
    el.popover = "manual";
    el.showPopover();
  };
  onMount(() => {
    was = document.activeElement;
    const place = () => (y = Math.max(0, top?.getBoundingClientRect().bottom ?? 0));
    document.querySelector(".tk-main")?.scrollTo(0, 0);
    place();
    addEventListener("resize", place);
    const key = (e) => e.key === "Escape" && !document.querySelector(".tk-menu") && onclose();
    addEventListener("keydown", key);
    let back;
    if ("CloseWatcher" in window) try { back = new window.CloseWatcher(); back.onclose = () => onclose(); } catch {}
    return () => {
      removeEventListener("resize", place);
      removeEventListener("keydown", key);
      back?.destroy();
      was?.focus?.({ preventScroll: true });
    };
  });
</script>

<section class="tk-under" use:layer style:--y={`${y}px`} aria-label={title}>
  <header><h2>{title}{#if n !== null}<span class="n">{n}</span>{/if}</h2><button class="tk-icon-btn" onclick={onclose} aria-label="Close"><Icon name="x" size={22} /></button></header>
  <div class="body">{@render children()}</div>
</section>
