// The menu of one video in a list: one for the whole app (VideoMenu.svelte), opened by the button of a card or row.
export const videoMenu = $state({ open: null });

/** `changed(what, v)`: "watched" or "unwatched", "later" (with v.later), "edited", "deleted". */
export function openVideoMenu(e, v, mine, changed) {
  e.preventDefault();
  e.stopPropagation();
  videoMenu.open = { v, mine, changed, anchor: e.currentTarget, sheet: e.pointerType === "touch" };
}
