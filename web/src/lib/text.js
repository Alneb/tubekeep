// Turning text into safe pieces the pages render with {#each} (never {@html}): WebVTT into cues, and
// descriptions / comments into text, links and timestamps that seek. Pure, unit-tested in test/unit.mjs.

/** "01:02:03.500" or "02:03.500" → seconds. */
function stamp(s) {
  const p = s.trim().split(":").map(Number);
  if (p.some(Number.isNaN)) return NaN;
  return p.reduce((acc, x) => acc * 60 + x, 0);
}

/** WebVTT → [{start, end, text}] in seconds, sorted. Cue ids, settings and NOTE/STYLE blocks are ignored. */
export function parseVtt(text) {
  const cues = [];
  for (const block of text.replace(/\r/g, "").split(/\n{2,}/)) {
    const lines = block.split("\n");
    const i = lines.findIndex((l) => l.includes("-->"));
    if (i < 0) continue;
    const [a, rest] = lines[i].split("-->");
    const start = stamp(a), end = stamp(rest.trim().split(/\s+/)[0]);
    if (Number.isNaN(start) || Number.isNaN(end)) continue;
    const body = lines.slice(i + 1).join("\n").replace(/<[^>]*>/g, "").trim();
    if (body) cues.push({ start, end, text: body });
  }
  return cues.sort((x, y) => x.start - y.start);
}

/** The cues showing at `t` (overlaps allowed), by binary search on the sorted list. */
export function cuesAt(cues, t) {
  let lo = 0, hi = cues.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (cues[mid].start <= t) lo = mid + 1;
    else hi = mid;
  }
  const out = [];
  // Look back a little: a long cue may have started before shorter ones.
  for (let j = lo - 1; j >= 0 && j >= lo - 8; j--) if (cues[j].end > t) out.unshift(cues[j]);
  return out;
}

/** The index of the last cue started by `t`, or -1 (the transcript's current line). */
export function cueIndex(cues, t) {
  let lo = 0, hi = cues.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (cues[mid].start <= t) lo = mid + 1;
    else hi = mid;
  }
  return lo - 1;
}

const TOKEN = /(https?:\/\/[^\s<>"]+[^\s<>".,;:!?)\]'])|(?<![\d:])((?:\d{1,2}:)?\d{1,2}:\d{2})(?![\d:])/g;

/**
 * Text → [{text} | {link} | {time, text}]: URLs become links, `1:02` / `1:02:03` become seek points. Times past
 * `max` seconds (when given) stay plain text: "at 12:30 pm" in a 5-minute video is not a timestamp.
 */
export function pieces(text, max = Infinity) {
  const out = [];
  let last = 0;
  for (const m of (text || "").matchAll(TOKEN)) {
    if (m.index > last) out.push({ text: text.slice(last, m.index) });
    if (m[1]) out.push({ link: m[1] });
    else {
      const t = stamp(m[2]);
      const parts = m[2].split(":").map(Number);
      const valid = parts.slice(1).every((x) => x < 60) && t <= max;
      out.push(valid ? { time: t, text: m[2] } : { text: m[2] });
    }
    last = m.index + m[0].length;
  }
  if (last < (text || "").length) out.push({ text: text.slice(last) });
  return out;
}

/**
 * Which subtitle track to show first: the one chosen last time, else a manual track in the video's language,
 * then in the browser's languages, then any manual one, then the first. Returns a track label (`en`, `en.auto`).
 */
export function preferredTrack(subs, videoLang, last = "", browser = typeof navigator === "object" ? navigator.languages : []) {
  const label = (s) => (s.auto ? `${s.lang}.auto` : s.lang);
  const base = (l) => (l || "").toLowerCase().split(/[-_]/)[0];
  const manual = subs.filter((s) => !s.auto);
  const pick =
    subs.find((s) => label(s) === last) ??
    manual.find((s) => videoLang && base(s.lang) === base(videoLang)) ??
    (browser || []).map((b) => manual.find((s) => base(s.lang) === base(b))).find(Boolean) ??
    manual[0] ??
    subs[0];
  return pick ? label(pick) : "";
}
