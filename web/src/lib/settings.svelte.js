// User preferences: ONE validated object in localStorage. Every key has its allowed values and a default, so a
// stale or hand-edited entry can never put the UI in a state it does not know.
const KEY = "tubekeep-settings";

import { ACTIONS, CATEGORIES } from "./player/sponsorblock.js";
import { SPEEDS } from "./player/keys.js";
import { PALETTES } from "./palettes.js";

const SCHEMA = {
  theme: { values: ["auto", "dark", "dim", "light"], default: "auto" },
  palette: { values: PALETTES.map(([id]) => id), default: "blue" },
  // The places: a column at the side, or in the bar on top (phones have tabs whatever this says).
  layout: { values: ["side", "top"], default: "side" },
  // The size of everything on a computer (--size, styles/tokens.css); a phone keeps sizes made for fingers.
  size: { values: ["small", "normal", "large", "larger"], default: "normal" },
  navCollapsed: { values: [false, true], default: false },
  // Videos in the library, channels and lists: rows or pictures.
  view: { values: ["list", "grid"], default: "list" },
  // Playback
  speed: { values: SPEEDS, default: 1 },
  volume: { test: (v) => typeof v === "number" && v >= 0 && v <= 1, default: 1 },
  muted: { values: [false, true], default: false },
  theater: { values: [false, true], default: false },
  autoplay: { values: [false, true], default: false },
  // Listen without the picture (the thumbnail instead); audio-only files always look like this.
  audioMode: { values: [false, true], default: false },
  // Captions: shown when a video opens or not, in which languages first (empty: the browser's), size, backdrop.
  captionsOn: { values: [false, true], default: false },
  captionLangs: { test: (v) => Array.isArray(v) && v.length <= 20 && v.every((l) => typeof l === "string" && /^[A-Za-z]{2,3}([-_][A-Za-z0-9]{2,8})*$/.test(l)), default: [] },
  captionSize: { values: ["small", "medium", "large", "huge"], default: "medium" },
  // The backdrop: "none" draws an outline round the letters instead; the others are a box this opaque.
  captionBg: { values: ["none", "light", "dark", "solid"], default: "dark" },
  // SponsorBlock: one action per category (a highlight is a point: only shown).
  ...Object.fromEntries(
    CATEGORIES.map((c) => [`sb_${c.id}`, { values: c.id === "poi_highlight" ? ["show"] : ACTIONS, default: c.default }]),
  ),
};

const valid = (spec, v) => (spec.test ? spec.test(v) : spec.values.includes(v));

function load() {
  let raw = {};
  try {
    raw = JSON.parse(localStorage.getItem(KEY) || "{}") || {};
  } catch {
    raw = {};
  }
  // Before captionsOn and captionLangs, "captions" held the track last chosen ("es", "en.auto"; "" = off).
  if (raw.captionsOn === undefined && typeof raw.captions === "string") {
    raw.captionsOn = !!raw.captions;
    raw.captionLangs = raw.captions ? [raw.captions.split(".")[0]] : [];
  }
  const out = {};
  for (const [k, spec] of Object.entries(SCHEMA)) out[k] = valid(spec, raw[k]) ? raw[k] : spec.default;
  return out;
}

export const settings = $state(load());

/** The caption backdrops, with their names in pickers. */
export const CAPTION_BGS = [["none", "Outline"], ["light", "Light"], ["dark", "Dark"], ["solid", "Solid"]];

/** The values a setting takes, for pickers (undefined for free-form ones). */
export const choices = (key) => SCHEMA[key]?.values;

export function setSetting(key, value) {
  const spec = SCHEMA[key];
  if (!spec || !valid(spec, value)) throw new Error(`invalid setting ${key}=${value}`);
  settings[key] = value;
  localStorage.setItem(KEY, JSON.stringify(settings));
  if (key === "theme" || key === "palette" || key === "size") applyTheme();
}

const dark = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: dark)") : null;

/** Sets <html data-theme> and data-palette; "auto" follows the system and keeps following it. */
export function applyTheme() {
  const t = settings.theme === "auto" ? (dark && !dark.matches ? "light" : "dark") : settings.theme;
  const html = document.documentElement;
  html.dataset.theme = t;
  html.dataset.palette = settings.palette;
  html.dataset.size = settings.size;
  // The browser's own bars take the ground's colour.
  const wall = getComputedStyle(document.body).backgroundColor;
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", wall);
}
dark?.addEventListener("change", () => settings.theme === "auto" && applyTheme());
