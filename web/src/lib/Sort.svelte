<script>
  // The order of a list of videos: a button that says the current one and opens the choices.
  import Icon from "./Icon.svelte";
  import Menu from "./Menu.svelte";
  import { shell } from "./shell.svelte.js";
  let { value = "", onpick, sorts = [["newest", "Newest first"], ["oldest", "Oldest first"], ["added", "Recently archived"], ["title", "By title"], ["longest", "Longest first"], ["shortest", "Shortest first"]] } = $props();
  let open = $state(null); // was it a finger?
  let button = $state();
  const now = $derived(value || sorts[0][0]);
  const pages = $derived({ main: { title: "Order", rows: sorts.map(([o, label]) => ({ label, checked: o === now, close: true, on: () => onpick(o) })) } });
</script>

<button class="tk-btn tk-sort" class:tk-sort-icon={shell.phone} bind:this={button} aria-haspopup="menu" aria-expanded={!!open} aria-label={`Order: ${sorts.find(([o]) => o === now)?.[1]}`} title="Order"
  onclick={(e) => (open = open ? null : { sheet: e.pointerType === "touch" || shell.phone })}><Icon name="sort" size={shell.phone ? 22 : 18} />{#if !shell.phone}{sorts.find(([o]) => o === now)?.[1]}{/if}</button>
{#if open}<Menu {pages} anchor={button} sheet={open.sheet} width={220} onclose={() => (open = null)} />{/if}
