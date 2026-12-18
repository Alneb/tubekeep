// Real paths with the History API (/watch/<id>, /channel/<id>), no router library: links are plain <a href>,
// and one click handler turns same-origin clicks into pushState. API, media and thumbnail links stay real.
export const route = $state({ path: location.pathname, search: location.search, hash: location.hash, n: 0 });

function sync() {
  route.path = location.pathname;
  route.search = location.search;
  route.hash = location.hash;
  route.n++; // every navigation, even to the same address (the Add button while on Downloads)
}

export function go(href, { replace = false } = {}) {
  history[replace ? "replaceState" : "pushState"](null, "", href);
  sync();
  const main = document.querySelector(".tk-main");
  main?.scrollTo(0, 0);
  // `/settings#playback`: once the page has drawn, bring the anchor into view.
  const hash = new URL(href, location.href).hash.slice(1);
  if (hash) setTimeout(() => document.getElementById(hash)?.scrollIntoView({ block: "start" }), 60);
}

/** A query parameter of the current route. */
export function param(name) {
  return new URLSearchParams(route.search).get(name);
}

addEventListener("popstate", sync);
document.addEventListener("click", (e) => {
  if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  const a = e.target.closest?.("a[href]");
  if (!a || a.target || a.hasAttribute("download")) return;
  const url = new URL(a.href, location.href);
  if (url.origin !== location.origin || /^\/(api|media|thumb|subs)\//.test(url.pathname)) return;
  e.preventDefault();
  go(url.pathname + url.search + url.hash);
});
