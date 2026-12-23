// Copy a text; says whether it worked. The clipboard API exists only on https and localhost: on a plain http address
// (a server on the home network) the old way still works, from inside a click.
export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {}
  const at = document.activeElement;
  const box = document.createElement("textarea");
  box.value = text;
  box.readOnly = true; // no on-screen keyboard
  box.style.cssText = "position:fixed;top:0;left:0;opacity:0";
  document.body.append(box);
  box.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch {}
  box.remove();
  at?.focus?.({ preventScroll: true });
  return ok;
}
