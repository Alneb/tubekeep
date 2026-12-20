// The words for the refresh and schedule numbers (GET /api/v1/schedule, the status's `refresh`). Pure, for the tests.

/** The groups of a refresh, in the order it takes them, with the words for each. */
export const GROUPS = [
  ["queued", "put in the queue", "Refresh queue"],
  ["recheck", "second looks at a “gone” answer", "Second look at “gone”"],
  ["still_gone", "weekly looks at gone videos", "Gone (weekly)"],
  ["ladder", "young videos (1, 7, 30 days after publication)", "Young (1, 7, 30 days)"],
  ["missing", "videos lacking subtitles or comments", "Missing subs / comments"],
  ["slow", "older videos getting tracks they never had (slow lane)", "Slow lane (old videos)"],
  ["oldest", "least recently checked", "Least recently checked"],
  ["asked", "asked for by hand", "Asked by hand"],
];

/** A run's end as a badge word (the full sentence is endText's). */
export function endBadge(end) {
  if (!end) return "Running";
  return { drained: "Finished", stopped: "Stopped", back_off: "YouTube said wait", needs_fix: "Needs a fix" }[end.reason] ?? end.reason;
}

const total = (g) => (g ? GROUPS.reduce((n, [k]) => n + (g[k] ?? 0), 0) : 0);
export { total as groupTotal };

/** "3 young videos · 40 videos lacking…" for the groups that have any; "nothing" when none. */
export function groupsText(g) {
  const parts = GROUPS.filter(([k]) => g?.[k]).map(([k, words]) => `${g[k].toLocaleString()} ${words}`);
  return parts.length ? parts.join(" · ") : "nothing";
}

/** How a run ended, in words (`end` is the server's RunEnd, or null while running). */
export function endText(end, refused) {
  if (!end) return "running";
  const tail = refused ? "; YouTube refused caption files, so the rest of tonight's subtitles wait for tomorrow" : "";
  switch (end.reason) {
    case "drained": return `finished${tail}`;
    case "stopped": return `stopped before the end${tail}`;
    case "back_off": return `YouTube asked to wait (until ${new Date(end.until * 1000).toLocaleString()})${tail}`;
    case "needs_fix": return `stopped: ${end.message}`;
    default: return end.reason;
  }
}

/** What a run did, in one line. */
export function doneText(r) {
  const n = (x) => (x ?? 0).toLocaleString();
  const parts = [
    `${n(total(r.looked_at))} of ${n(total(r.due))} looked at`,
    r.changed ? `${n(r.changed)} changed on YouTube` : "",
    r.tracks_added ? `${n(r.tracks_added)} subtitle tracks added` : "",
    r.tracks_changed ? `${n(r.tracks_changed)} replaced (YouTube edited them)` : "",
    r.comment_passes ? `${n(r.comment_passes)} comment passes` : "",
    r.gaps_filled ? `${n(r.gaps_filled)} videos complete now` : "",
    r.suspects ? `${n(r.suspects)} “gone” answers waiting for a second look` : "",
    r.skipped ? `${n(r.skipped)} without an answer` : "",
  ];
  return parts.filter(Boolean).join(" · ");
}

/** Unix seconds → "now", "in 25 min", "today 03:00", "tomorrow 03:00", or a date. */
export function whenText(unix, now = Date.now()) {
  if (unix == null) return null;
  const t = unix * 1000, s = Math.round((t - now) / 1000);
  if (s <= 60) return "now";
  if (s < 3600) return `in ${Math.round(s / 60)} min`;
  const d = new Date(t), today = new Date(now);
  const hm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((day(d) - day(today)) / 86400000);
  return days === 0 ? `today ${hm}` : days === 1 ? `tomorrow ${hm}` : d.toLocaleString();
}

/**
 * When a background job with a count will be done, in words ("about 3 h left"), from its pace since its run
 * began (`started_at`, rests included); null while there is too little to go by (under 1 % or 2 minutes).
 */
export function etaText(job, now = Date.now()) {
  if (!job?.started_at || !job.total || !job.done || job.done >= job.total) return null;
  if (!["running", "resting", "waiting"].includes(job.state)) return null;
  const spent = (now - new Date(job.started_at)) / 1000;
  if (spent < 120 || job.done / job.total < 0.01) return null;
  const left = (spent / job.done) * (job.total - job.done);
  const words = left < 5400 ? `${Math.max(1, Math.round(left / 60))} min` : left < 2 * 86400 ? `${Math.round(left / 3600)} h` : `${Math.round(left / 86400)} days`;
  return `about ${words} left at this pace`;
}
