// The player's keys: YouTube's, so nothing has to be learnt. `keyAction` turns a KeyboardEvent into a command;
// the player carries it out. Pure, unit-tested in test/unit.mjs.

export const KEYS = [
  ["k / Space", "play / pause"],
  ["j / l", "back / forward 10 s"],
  ["← / →", "back / forward 5 s"],
  ["↑ / ↓", "volume up / down (after clicking the player)"],
  ["< / >", "slower / faster"],
  ["0 – 9", "jump to 0 – 90 %"],
  [", / .", "frame back / forward (paused)"],
  ["Home / End", "start / end"],
  ["f", "fullscreen"],
  ["t", "theater mode"],
  ["m", "mute"],
  ["c", "captions on / off"],
  ["i", "picture in picture"],
  ["?", "this list"],
];

/** Speeds offered (the browser keeps the pitch). */
export const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];

/** The next speed up (dir 1) or down (dir -1) from `rate`. */
export function stepSpeed(rate, dir) {
  if (dir > 0) return SPEEDS.find((s) => s > rate + 1e-9) ?? SPEEDS[SPEEDS.length - 1];
  return [...SPEEDS].reverse().find((s) => s < rate - 1e-9) ?? SPEEDS[0];
}

/**
 * A command for a key press, or null to let the page have it. Keys typed into a field, and anything with
 * Ctrl/Alt/Meta held (browser shortcuts), are never taken.
 * Commands: { do: "toggle" | "seekBy" (by) | "seekTo" (fraction) | "frame" (by) | "volumeBy" (by) | "speed" (dir)
 *             | "fullscreen" | "theater" | "mute" | "captions" | "pip" | "help" | "start" | "end" }
 */
export function keyAction(e) {
  if (e.ctrlKey || e.altKey || e.metaKey) return null;
  const t = e.target;
  if (t && (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName))) return null;
  const k = e.key;
  if (k >= "0" && k <= "9" && k.length === 1) return { do: "seekTo", fraction: Number(k) / 10 };
  switch (k) {
    case "k":
    case "K":
      return { do: "toggle" };
    case " ":
      // Space on a focused button already clicks it.
      return t && t.tagName === "BUTTON" ? null : { do: "toggle" };
    case "j":
    case "J":
      return { do: "seekBy", by: -10 };
    case "l":
    case "L":
      return { do: "seekBy", by: 10 };
    case "ArrowLeft":
      return { do: "seekBy", by: -5 };
    case "ArrowRight":
      return { do: "seekBy", by: 5 };
    case "ArrowUp":
      return { do: "volumeBy", by: 0.05 };
    case "ArrowDown":
      return { do: "volumeBy", by: -0.05 };
    case "<":
      return { do: "speed", dir: -1 };
    case ">":
      return { do: "speed", dir: 1 };
    case ",":
      return { do: "frame", by: -1 };
    case ".":
      return { do: "frame", by: 1 };
    case "Home":
      return { do: "start" };
    case "End":
      return { do: "end" };
    case "f":
    case "F":
      return { do: "fullscreen" };
    case "t":
    case "T":
      return { do: "theater" };
    case "m":
    case "M":
      return { do: "mute" };
    case "c":
    case "C":
      return { do: "captions" };
    case "i":
    case "I":
      return { do: "pip" };
    case "?":
      return { do: "help" };
    default:
      return null;
  }
}
