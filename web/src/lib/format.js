// Small, pure formatters shared by the pages.

/** 75 → "1:15", 3725 → "1:02:05". */
export function duration(s) {
  if (s === null || s === undefined) return "";
  s = Math.round(s);
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60;
  const mm = h ? String(m).padStart(2, "0") : String(m);
  return `${h ? h + ":" : ""}${mm}:${String(x).padStart(2, "0")}`;
}

/** "2024-05-03" or an RFC 3339 time → "3 days ago", "2 years ago". */
export function ago(date) {
  if (!date) return "";
  const t = Date.parse(date.length === 10 ? date + "T00:00:00Z" : date);
  if (Number.isNaN(t)) return date;
  const d = (Date.now() - t) / 1000;
  const units = [["year", 31557600], ["month", 2629800], ["week", 604800], ["day", 86400], ["hour", 3600], ["minute", 60]];
  for (const [u, n] of units) {
    const k = Math.floor(d / n);
    if (k >= 1) return k === 1 ? (u === "day" ? "yesterday" : `1 ${u} ago`) : `${k} ${u}s ago`;
  }
  return "just now";
}

/** "2024-05-03" → "3 May 2024" (in the browser's language). */
let days;
export function day(date) {
  if (!date) return "";
  const t = new Date(date.length === 10 ? date + "T00:00:00Z" : date);
  if (Number.isNaN(+t)) return date;
  days ??= new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
  return days.format(t);
}

/** A stable hue for an avatar, from a channel id or a name. */
export function hue(s) {
  let h = 0;
  for (const c of s || "") h = (h * 31 + c.charCodeAt(0)) % 360;
  return h;
}

export const GONE = ["private", "deleted", "members_only"];
export const isGone = (v) => GONE.includes(v.availability);

/** Total seconds → "12 min" / "61 h" / "3 d 4 h". */

export function hours(s) {
  if (s < 3600) return `${Math.round(s / 60)} min`;
  const h = Math.round(s / 3600);
  return h < 48 ? `${h} h` : `${Math.floor(h / 24)} d ${h % 24} h`;
}

export const availabilityText = {
  public: "Public", unlisted: "Unlisted", private: "Private", deleted: "Deleted", members_only: "Members only",
  age_restricted: "Age-restricted", region_blocked: "Blocked in some regions", unknown: "Unknown",
};

/** 1 → "1 video", 3 → "3 videos". */
export const count = (n, word, plural = `${word}s`) => `${n.toLocaleString()} ${n === 1 ? word : plural}`;
