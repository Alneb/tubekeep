// The Downloads page's "now" section in words: the runner's snapshot (GET /api/v1/tasks, kept live by
// tasks.svelte.js) as stage, stream, progress and run lines. Pure, so `npm test` covers it.
import { bytes } from "./mediainfo.js";
import { duration } from "./format.js";

/** The five stages of one video (tubekeep_jobs::Stage), as the step strip names them. */
export const STAGES = [
  ["probe", "Reading"],
  ["download", "Downloading"],
  ["files", "Filing"],
  ["index", "Indexing"],
  ["community", "SponsorBlock"],
];

// yt-dlp's codec strings ("av01.0.09M.08", "avc1.64002A", "mp4a.40.2") by their first part.
const YT_CODECS = { av01: "AV1", vp09: "VP9", vp9: "VP9", avc1: "H.264", h264: "H.264", hev1: "H.265", hvc1: "H.265", opus: "Opus", mp4a: "AAC", vorbis: "Vorbis" };
const ytCodec = (c) => (c && c !== "none" ? (YT_CODECS[c.split(".")[0]] ?? c.split(".")[0]) : null);

/** What yt-dlp is fetching (`part`, tubekeep_ytdlp::Part) in words, with the codec when the stream names one:
 * "Video stream · AV1 1080p", "Audio stream · Opus", "Subtitles"; null when nothing is known. */
export function streamText(part, s) {
  const v = ytCodec(s?.vcodec);
  const a = ytCodec(s?.acodec);
  const h = s?.height ? ` ${s.height}p` : "";
  switch (part) {
    case "video": return `Video stream${v ? ` · ${v}${h}` : ""}`;
    case "audio": return `Audio stream${a ? ` · ${a}` : ""}`;
    case "video_audio": return `Video and audio${v ? ` · ${v}${h}` : ""}${a ? ` + ${a}` : ""}`;
    case "subtitles": return "Subtitles";
    case "thumbnail": return "Thumbnail";
    default: return null;
  }
}

/** "45 % · 120 MiB of 260 MiB · 4.2 MB/s · 0:35 left"; empty before the first report. */
export function progressText(c) {
  if (!c || (c.fraction == null && !c.downloaded_bytes)) return "";
  return [
    c.fraction != null && `${Math.floor(c.fraction * 100)} %`,
    c.downloaded_bytes ? `${bytes(c.downloaded_bytes)}${c.total_bytes ? ` of ${bytes(c.total_bytes)}` : ""}` : null,
    c.speed && `${(c.speed / 1e6).toFixed(1)} MB/s`,
    c.eta_seconds != null && c.fraction != null && c.fraction < 1 && `${duration(c.eta_seconds)} left`,
  ].filter(Boolean).join(" · ");
}

/** The steps of one video ([{stage, detail, at}], as the server records them) as [{name, seconds}], ended by `end`
 * (unix seconds: now while it runs). Stages that come twice in a row are one step, but each "Filing" step is its
 * own (the merge, the one pass, …), named by what it does. */
export function stepTimes(steps, end) {
  const out = [];
  (steps ?? []).forEach((s, i) => {
    const next = steps[i + 1]?.at ?? end;
    const secs = Math.max(0, (next ?? s.at) - s.at);
    const name = STAGES.find(([k]) => k === s.stage)?.[1] ?? s.stage;
    const label = s.stage === "files" && s.detail ? stepName(s.detail) : name;
    const last = out[out.length - 1];
    if (last && last.stage === s.stage && s.stage !== "files") last.seconds += secs;
    else out.push({ stage: s.stage, name: label, seconds: secs });
  });
  return out;
}

/** A filing step's words, short: "Putting the subtitles, … into the file (one pass: …)…" → "Putting the subtitles, … into the file". */
function stepName(detail) {
  return detail.replace(/…$/, "").replace(/ \((?:one pass|the whole file|no re-encoding)[^)]*\)/, "").replace(/^moving into the library, writing sidecars$/, "Into the library");
}

/** "Reading 0:04 · Downloading 2:10 · …": a video's steps with their times. */
export function stepsText(steps, end) {
  return stepTimes(steps, end).map((s) => `${s.name} ${duration(Math.round(s.seconds))}`).join(" · ");
}

/** "Video 4 of 12 · 3 done · 1 failed · 1 later" while running; "Last run: …" after. */
export function runText(run, running) {
  if (!run) return "";
  const ended = run.done + run.failed + run.waiting;
  const parts = [
    running ? `Video ${Math.min(ended + 1, Math.max(run.total, ended + 1))} of ${Math.max(run.total, ended + 1)}` : `Last run: ${run.total} to do`,
    `${run.done} done`,
    run.failed && `${run.failed} failed`,
    run.waiting && `${run.waiting} for later`,
  ];
  return parts.filter(Boolean).join(" · ");
}

/** Applies an event that only changes the current video to a status snapshot, as the server does
 * (worker.rs `publish`); false when the snapshot should be re-read instead. Pure, for the tests. */
export function apply(st, e) {
  const c = st.current;
  switch (e.event) {
    case "item_started":
      st.current = { id: e.id, title: e.title, channel: "", stage: null, detail: "", fraction: null, downloaded_bytes: 0, total_bytes: null, speed: null, eta_seconds: null, part: null, stream: null, notes: [], started_at: Date.now() / 1000, steps: [] };
      st.pause_until = null;
      return false; // the queue's row changes too
    case "described":
      if (c?.id !== e.id) return false;
      Object.assign(c, { title: e.title, channel: e.channel });
      return true;
    case "stage":
      if (c?.id !== e.id) return false;
      Object.assign(c, { stage: e.stage, detail: e.detail, fraction: null, speed: null, eta_seconds: null });
      // As many as the server keeps (worker.rs STEPS).
      if ((c.steps ?? []).length < 40) c.steps = [...(c.steps ?? []), { stage: e.stage, detail: e.detail, at: Date.now() / 1000 }];
      return true;
    case "progress":
      if (c?.id !== e.id) return false;
      Object.assign(c, { fraction: e.fraction, downloaded_bytes: e.downloaded_bytes, total_bytes: e.total_bytes, speed: e.speed, eta_seconds: e.eta_seconds, part: e.part, stream: e.stream });
      return true;
    case "wait":
      if (c?.id !== e.id) return false;
      Object.assign(c, { wait_until: Date.now() / 1000 + e.seconds, wait_why: e.why });
      return true;
    case "note":
      if (c?.id !== e.id) return false;
      c.notes = [...(c.notes ?? []), e.text];
      return true;
    case "refresh_report":
      // The scheduled refresh's numbers, live; one asked for by hand does not replace them (worker.rs does the same).
      if (!e.report.due?.asked) st.refresh = e.report;
      return true;
    default:
      return false;
  }
}
