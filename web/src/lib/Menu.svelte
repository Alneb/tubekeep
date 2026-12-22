<script>
  // tubekeep's one menu: rows with the label left, the current value or a tick in its own column, and pages one level
  // down. With a mouse it is a popup next to the button that opened it, always whole inside the window; on a touch
  // screen it is a sheet from the bottom with rows of 52 px. Esc and a press outside close it, and the focus goes
  // back to the button. It lives in the top layer, so nothing cuts it off, full screen included.
  //
  // pages: { [name]: { title, rows } }, the first page shown is `page`. A row may have an `icon` and is one of
  //   { label, value, to }             opens another page
  //   { label, checked, on }           one of a list of choices; choosing goes back (or closes, when opened there)
  //   { label, checked, on, stay }     the same, the page stays open (`close` instead: the menu closes)
  //   { label, toggle, on }            on or off
  //   { label, value, on } / { href }  does something, then closes
  //   { label, value }                 only says something;  { note }: a line of text;  { head }: a heading between rows
  //   { line }                         a line between groups of rows
  // A row may also be `danger`; a link may be `download` or `out` (a new tab).
  import { onMount, tick, untrack } from "svelte";
  import Icon from "./Icon.svelte";

  let { pages, page = "main", anchor = null, over = null, sheet = false, width = 300, onclose } = $props();

  const opened = untrack(() => page);
  let at = $state(opened);
  let box = $state();
  let place = $state("");
  const cur = $derived(pages[at] ?? pages[opened]);

  // Next to the button, above `over` (what must stay visible, such as the seek bar) or below when there is more room.
  function position() {
    if (sheet || !anchor?.isConnected) return;
    const a = anchor.getBoundingClientRect();
    const top = Math.min(a.top, over?.getBoundingClientRect().top ?? a.top) - 8;
    const w = Math.min(width, innerWidth - 16);
    const left = a.left + a.width / 2 < innerWidth / 2 ? a.left : a.right - w;
    const up = top - 8;
    const down = innerHeight - a.bottom - 16;
    const side = up >= 220 || up >= down ? `bottom:${Math.max(8, innerHeight - top)}px;max-height:${Math.max(160, up)}px` : `top:${a.bottom + 8}px;max-height:${down}px`;
    place = `width:${w}px;left:${Math.min(Math.max(8, left), innerWidth - w - 8)}px;${side}`;
  }

  const items = () => [...box.querySelectorAll("[data-row]:not(:disabled)")];
  async function show(name) {
    at = name;
    await tick();
    const el = box?.querySelector('[data-row][aria-checked="true"][role="menuitemradio"]') ?? items()[0];
    el?.focus({ preventScroll: true });
    el?.scrollIntoView({ block: "nearest" });
  }
  function choose(r) {
    if (r.to) return show(r.to);
    r.on?.();
    if (r.toggle !== undefined || r.stay) return;
    if (!r.close && r.checked !== undefined && at !== opened) return show(opened);
    onclose?.();
  }
  function key(e) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      return onclose?.();
    }
    if (!box?.contains(document.activeElement)) return;
    const all = items();
    const i = all.indexOf(document.activeElement);
    const go = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: all.length - 1 }[e.key];
    if (go !== undefined) all.at(go % all.length)?.focus();
    else if (e.key === "ArrowLeft" && at !== opened) show(opened);
    else if (e.key === "ArrowRight") all[i]?.dataset.to && all[i].click();
    else if (e.key === "Tab") return onclose?.();
    else if (e.key !== "Enter" && e.key !== " ") return;
    e.stopPropagation(); // the player's own keys are the same ones
    if (e.key !== "Enter" && e.key !== " ") e.preventDefault();
  }
  const outside = (e) => !box?.contains(e.target) && !anchor?.contains(e.target) && !sheet && onclose?.();

  const topLayer = (el) => {
    if (!el.showPopover) return;
    el.popover = "manual";
    el.showPopover();
  };

  onMount(() => {
    position();
    show(opened);
    addEventListener("keydown", key, true);
    addEventListener("pointerdown", outside, true);
    addEventListener("resize", position);
    addEventListener("scroll", position, true);
    // Android's Back closes the sheet instead of leaving the page (where the browser can).
    let back;
    if (sheet && "CloseWatcher" in window) try { back = new window.CloseWatcher(); back.onclose = () => onclose?.(); } catch {}
    return () => {
      removeEventListener("keydown", key, true);
      removeEventListener("pointerdown", outside, true);
      removeEventListener("resize", position);
      removeEventListener("scroll", position, true);
      back?.destroy();
      // After the press that closed it has moved the focus: back to the button, unless it went to another control.
      const to = anchor;
      setTimeout(() => (!document.activeElement || document.activeElement === document.body) && to?.isConnected && to.focus({ preventScroll: true }));
    };
  });
</script>

<div class="tk-menu-layer" class:sheet use:topLayer role="presentation" onclick={(e) => e.target === e.currentTarget && onclose?.()}>
  <div bind:this={box} class="tk-menu" style={sheet ? "" : place} role="menu" aria-label={cur.title}>
    {#if sheet || at !== opened || cur.titled}
      <div class="tk-menu-title">
        {#if at !== opened}<button class="tk-menu-back" onclick={() => show(opened)} aria-label="Back"><Icon name="back" size={sheet ? 22 : 18} /></button>{/if}
        <b>{cur.title}</b>
        {#if sheet}<button class="tk-menu-x" onclick={() => onclose?.()} aria-label="Close"><Icon name="x" size={22} /></button>{/if}
      </div>
    {/if}
    <div class="tk-menu-rows">
      {#each cur.rows as r}
        {#if r.head}
          <div class="tk-menu-head">{r.head}</div>
        {:else if r.line}
          <div class="tk-menu-line"></div>
        {:else if r.note}
          <div class="tk-menu-note">{r.note}</div>
        {:else if r.href}
          <a class="tk-menu-row" data-row role="menuitem" href={r.href} download={r.download} target={r.out ? "_blank" : undefined} rel={r.out ? "noreferrer" : undefined} onclick={() => onclose?.()}>
            {#if r.icon}<Icon name={r.icon} size={18} />{/if}<span class="l">{r.label}</span>{#if !r.download && !r.out}<Icon name="right" size={16} />{/if}</a>
        {:else if !r.on && !r.to}
          <div class="tk-menu-row plain">{#if r.icon}<Icon name={r.icon} size={18} />{/if}<span class="l">{r.label}</span><span class="v">{r.value}</span></div>
        {:else}
          <button class="tk-menu-row" class:danger={r.danger} data-row data-to={r.to} disabled={r.disabled}
            role={r.toggle !== undefined ? "menuitemcheckbox" : r.checked !== undefined ? "menuitemradio" : "menuitem"}
            aria-checked={r.toggle ?? r.checked} aria-haspopup={r.to ? "menu" : undefined} onclick={() => choose(r)}>
            {#if r.checked !== undefined}<span class="tick">{#if r.checked}<Icon name="check" size={17} />{/if}</span>{/if}
            {#if r.icon}<Icon name={r.icon} size={18} />{/if}
            <span class="l">{r.label}</span>
            {#if r.value}<span class="v">{r.value}</span>{/if}
            {#if r.to}<Icon name="right" size={16} />{/if}
            {#if r.toggle !== undefined}<span class="switch" class:on={r.toggle}></span>{/if}
          </button>
        {/if}
      {/each}
    </div>
  </div>
</div>
