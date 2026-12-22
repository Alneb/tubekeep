// What the frame (App.svelte) and the pages share: the menu over the page, and whether this is a phone.
import { setSetting, settings } from "./settings.svelte.js";

const narrow = matchMedia("(max-width: 860px), (max-height: 520px) and (pointer: coarse)");
export const shell = $state({ drawer: false, phone: narrow.matches });
narrow.addEventListener("change", (e) => {
  shell.phone = e.matches;
  shell.drawer = false;
});

/** The menu button: the menu over the page where it has no place of its own, else the column narrow or wide. */
export function toggleMenu() {
  if (shell.phone || settings.layout === "top") shell.drawer = !shell.drawer;
  else setSetting("navCollapsed", !settings.navCollapsed);
}
