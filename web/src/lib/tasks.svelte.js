// The runner, live: one EventSource for the whole app (docs/API.md "Live events"). The server keeps the
// snapshot; events only tell us when to re-read it (at most once a second). `changes` counts finished items so
// lists (the queue, the library) can reload when something lands.
import { get } from "./api.js";
import { apply } from "./progress.js";

export const tasks = $state({ status: null, changes: 0, connected: false, error: null, seenProblem: Number(localStorage.getItem("tubekeep-seen-problem") || 0) });

/** The Problems page was opened: everything up to `seq` is seen (the badge counts what is newer). */
export function markProblemsSeen(seq) {
  tasks.seenProblem = seq;
  localStorage.setItem("tubekeep-seen-problem", String(seq));
}

/** How many problems are new since the Problems page was last opened (0 when none). A restarted server counts
 * from 1 again: a seen number above the server's means "restarted", and all of its problems are new. */
export function unseenProblems(st) {
  const n = st?.problems_seq ?? 0;
  return n >= tasks.seenProblem ? n - tasks.seenProblem : n;
}

let es = null;
let pending = null;

function refresh() {
  if (pending) return;
  pending = setTimeout(async () => {
    pending = null;
    try {
      tasks.status = await get("/tasks");
      tasks.error = null;
    } catch (e) {
      tasks.error = e.message;
    }
  }, 300);
}


export function connectTasks() {
  if (es) return;
  es = new EventSource("/api/v1/events");
  es.onopen = () => (tasks.connected = true);
  es.onerror = () => (tasks.connected = false); // EventSource reconnects by itself
  es.addEventListener("status", (m) => (tasks.status = JSON.parse(m.data)));
  es.addEventListener("lagged", refresh);
  es.addEventListener("job", (m) => {
    const e = JSON.parse(m.data);
    if (["item_started", "item_done", "item_failed", "item_waiting", "skipped", "scanned", "run_finished", "refreshed"].includes(e.event)) tasks.changes++;
    // The current video's progress shows at once; the snapshot is re-read for everything else.
    if (tasks.status && apply(tasks.status, e)) return;
    refresh();
  });
}

export function disconnectTasks() {
  es?.close();
  es = null;
  tasks.connected = false;
}

const TASK = { download: "Downloads", refresh: "The refresh", scan: "The subscription scan" };

/**
 * What stopped the runner and needs a person, from a status snapshot: `{key, title, text, hint, at}` or null.
 * A run that ended on YouTube's bot wall, a missing JS runtime or a full disk otherwise left nothing on screen
 * but "Nothing is running" (the queue items are untouched by design). `key` lets a banner be dismissed until
 * something new happens.
 */
export function trouble(st) {
  if (!st || st.running) return null;
  if (st.problem) return { key: `p:${st.problem}`, title: "The runner has a problem", text: st.problem, hint: null, at: null };
  const end = st.last_end;
  if (!end || (end.reason !== "needs_fix" && end.reason !== "back_off")) return null;
  const who = TASK[st.last_end_task] ?? "The last task";
  const at = st.last_end_at ?? null;
  const key = `e:${at}:${end.reason}`;
  if (end.reason === "back_off") {
    const until = end.until && end.until * 1000 > Date.now() ? ` Nothing starts before ${new Date(end.until * 1000).toLocaleTimeString()}.` : " It may run again now.";
    return { key, title: `${who} paused: YouTube asked us to slow down`, text: end.message + "." + until, hint: null, at };
  }
  const m = end.message || "";
  let hint = "Fix it, then run it again.";
  if (/bot check|signed-in session/i.test(m))
    hint = "YouTube wants proof this is not a bot. In the tubekeep browser extension's options: make PO tokens in your browser, or send your YouTube cookies (Settings → Cookies takes a cookies.txt too). Then press Download the queue.";
  else if (/javascript|runtime/i.test(m)) hint = "yt-dlp cannot solve YouTube's JavaScript challenge: update yt-dlp (restart the server, or rebuild the image).";
  else if (/yt-dlp/i.test(m)) hint = "yt-dlp is missing or broken: check the server's log.";
  else if (/library could not be written/i.test(m)) hint = "Check the library disk: space, permissions, mount.";
  return { key, title: `${who} stopped`, text: m, hint, at };
}
