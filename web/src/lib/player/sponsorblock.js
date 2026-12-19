// SponsorBlock in the player: categories, what each one does, and the one question asked on every frame —
// "is the playhead inside a segment, and what should happen?". Pure functions, unit-tested in test/unit.mjs.
//
// TubeArchivist only skipped when a timeupdate landed within 0.3 s after a segment's start (so skips were
// missed, and seeking into a segment never skipped) and only for `sponsor`. Here the check is "inside
// [start, end)", so a seek into a segment is handled too, and every category has its own action.

/** SponsorBlock's own colours, so segments read the same as in the extension people know. */
export const CATEGORIES = [
  { id: "sponsor", name: "Sponsor", color: "#00d400", default: "skip" },
  { id: "selfpromo", name: "Self-promotion", color: "#ffff00", default: "skip" },
  { id: "interaction", name: "Interaction reminder", color: "#cc00ff", default: "skip" },
  { id: "intro", name: "Intro", color: "#00ffff", default: "show" },
  { id: "outro", name: "Outro / end cards", color: "#0202ed", default: "show" },
  { id: "preview", name: "Preview / recap", color: "#008fd6", default: "show" },
  { id: "music_offtopic", name: "Non-music section", color: "#ff9900", default: "show" },
  { id: "filler", name: "Filler / tangent", color: "#7300ff", default: "show" },
  { id: "poi_highlight", name: "Highlight", color: "#ff1684", default: "show" },
];

export const BY_ID = Object.fromEntries(CATEGORIES.map((c) => [c.id, c]));

/** skip: jump over it · mute: play it silently · ask: offer a button · show: only draw it on the bar. */
export const ACTIONS = ["skip", "mute", "ask", "show"];

/** A highlight is a point ("jump to the best part"), not a range: it is never skipped or muted. */
export const isPoint = (s) => s.category === "poi_highlight" || s.end_s <= s.start_s;

// A segment counts as over this close to its end: a skip lands on `end`, and float time may read a hair below it.
const EPS = 0.05;

const inside = (s, t) => !isPoint(s) && t >= s.start_s && t < s.end_s - EPS;

/**
 * Where to jump from `t`: the end of the skip segment the playhead is in, chained through overlapping or
 * touching skip segments (a sponsor that runs into a self-promotion is one jump). `null` when nothing to skip.
 * `undone` holds the uuids of segments the viewer took back ("Undo"): they play from then on.
 */
export function skipFrom(segments, t, actionOf, undone = new Set()) {
  const skippable = segments.filter((s) => actionOf(s.category) === "skip" && !undone.has(s.uuid) && !isPoint(s));
  let to = t;
  const hit = [];
  for (let moved = true; moved; ) {
    moved = false;
    for (const s of skippable) {
      if (!hit.includes(s) && inside(s, to)) {
        to = s.end_s;
        hit.push(s);
        moved = true;
      }
    }
  }
  return hit.length ? { to, segments: hit } : null;
}

/** Should the sound be off at `t`: inside a segment whose action is mute (and not taken back). */
export const muteAt = (segments, t, actionOf, undone = new Set()) =>
  segments.some((s) => actionOf(s.category) === "mute" && !undone.has(s.uuid) && inside(s, t));

/** The segment to offer a "Skip" button for at `t` (action ask), or null. */
export const askAt = (segments, t, actionOf, undone = new Set()) =>
  segments.find((s) => actionOf(s.category) === "ask" && !undone.has(s.uuid) && inside(s, t)) ?? null;

/** The highlight point, if the video has one. */
export const highlight = (segments) => segments.find((s) => s.category === "poi_highlight") ?? null;

const span = (s) => {
  const t = (x) => { x = Math.round(x); return `${Math.floor(x / 60)}:${String(x % 60).padStart(2, "0")}`; };
  const name = (BY_ID[s.category]?.name ?? s.category).toLowerCase();
  return isPoint(s) ? `${name} at ${t(s.start_s)}` : `${name} ${t(s.start_s)}–${t(s.end_s)}`;
};

/** A history line's SponsorBlock change → "SponsorBlock: new sponsor 0:50–1:00; gone outro 9:58–10:12". */
export function changeText(c) {
  const parts = [...(c.added ?? []).map((s) => `new ${span(s)}`), ...(c.removed ?? []).map((s) => `gone ${span(s)}`)];
  return `SponsorBlock: ${parts.join("; ")}`;
}
