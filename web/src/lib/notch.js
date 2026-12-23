// Which side the notch is on when a phone lies on its side (tokens.css, data-notch): an iPhone keeps both sides equally
// clear of it. Turned to the left (90) the phone's top is at the left. With room taken on one side only (Android) that is
// the side; no room taken, or a turn nobody tells, and nothing is set: both sides then count as they are.
const html = document.documentElement;

function notch() {
  const css = getComputedStyle(html);
  const [l, r] = ["--env-l", "--env-r"].map((v) => parseFloat(css.getPropertyValue(v)) || 0);
  const turn = ((window.orientation ?? screen.orientation?.angle ?? 0) + 360) % 360;
  const side = innerWidth < innerHeight || !(l || r) ? "" : !r ? "left" : !l ? "right" : { 90: "left", 270: "right" }[turn];
  if (side) html.dataset.notch = side;
  else delete html.dataset.notch;
}

/** Look now, and at every turn: from one side to the other the page keeps its size, so there is no resize event; and
 *  what is taken may follow the event. */
export function watchNotch() {
  const turned = () => (notch(), setTimeout(notch, 300));
  notch();
  addEventListener("resize", turned);
  addEventListener("orientationchange", turned);
  screen.orientation?.addEventListener?.("change", turned);
}
