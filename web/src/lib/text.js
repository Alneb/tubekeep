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

const trackKey = (s) => (s.auto ? `${s.lang}.auto` : s.lang);
const baseLang = (l) => (l || "").toLowerCase().split(/[-_]/)[0];
// Does track language `lang` answer the wanted `want`? "pt" takes "pt-PT"; "pt-BR" only "pt-BR" (or a bare "pt").
const fits = (lang, want) => {
  const [a, w] = [(lang || "").toLowerCase(), (want || "").toLowerCase()];
  return a === w || (!w.includes("-") && baseLang(a) === w) || (!a.includes("-") && a === baseLang(w));
};

/** The caption languages to use: the ones set, else the browser's (bare codes, no repeats). */
export function captionLangs(set, browser = typeof navigator === "object" ? navigator.languages : []) {
  const list = set?.length ? set : (browser || []).map(baseLang);
  return [...new Set(list.filter(Boolean))];
}

/**
 * The track to show when a video opens with captions on: for each wanted language in order, the one written by a
 * person, then the automatic one. "" when the video has none of them (captions stay off rather than show a
 * language nobody asked for). Returns a track label (`en`, `en.auto`).
 */
export function pickTrack(subs, langs) {
  for (const want of langs || []) {
    const pick = subs.find((s) => !s.auto && fits(s.lang, want)) ?? subs.find((s) => s.auto && fits(s.lang, want));
    if (pick) return trackKey(pick);
  }
  return "";
}

/**
 * Which track to show when something must be shown (the captions button, the transcript): the wanted languages
 * first (as `pickTrack`), else a manual track in the video's language, then any manual one, then the first.
 */
export function preferredTrack(subs, videoLang, langs = []) {
  const manual = subs.filter((s) => !s.auto);
  const pick =
    pickTrack(subs, langs) ||
    trackKey(manual.find((s) => videoLang && fits(s.lang, videoLang)) ?? manual[0] ?? subs[0] ?? { lang: "" });
  return pick === ".auto" ? "" : pick;
}

/** The tracks in menu order: the wanted languages first (as `pickTrack` ranks them), then the rest by name,
 * those written by people before the automatic ones. */
export function orderTracks(subs, langs = []) {
  const rank = (s) => {
    const i = (langs || []).findIndex((w) => fits(s.lang, w));
    return i < 0 ? Infinity : i;
  };
  return [...subs].sort((a, b) => rank(a) - rank(b) || a.auto - b.auto || trackName(a).localeCompare(trackName(b)));
}

let names;
/** A track's name in menus: "Spanish", "English (auto)", "European Portuguese". */
export function trackName(s) {
  try {
    names ??= new Intl.DisplayNames(["en"], { type: "language" });
  } catch {
    names = null;
  }
  if (s.lang === "und") return "Subtitles"; // a file of the user's whose name did not say
  let n = s.lang;
  try {
    n = names?.of(s.lang) ?? s.lang;
  } catch {}
  return s.auto ? `${n} (auto)` : n;
}

// A line that shows nothing: spaces, the invisible characters people pad with (Hangul filler, braille blank,
// zero-width), or a lone dot. YouTube comments hide spoilers below a run of such lines ("Read more").
const BLANK = /^[\s\u00a0\u115f\u1160\u2800\u200b-\u200d\u2060\u3164\ufeff.·_-]*$/;

/** A comment split at its spoiler gap: `{shown, hidden}`. A run of at least four blank lines is the gap; `hidden`
 *  (what comes after it, `""` when there is none) is shown on request. Shorter runs become one blank line. */
export function spoiler(text) {
  const lines = (text || "").split("\n");
  const out = [[], []];
  let part = 0;
  let blanks = 0;
  for (const l of lines) {
    if (BLANK.test(l)) {
      blanks++;
      continue;
    }
    const cur = out[part];
    if (blanks >= 4 && part === 0 && cur.length) part = 1;
    else if (blanks && out[part].length) out[part].push("");
    blanks = 0;
    out[part].push(l);
  }
  return { shown: out[0].join("\n"), hidden: out[1].join("\n") };
}
