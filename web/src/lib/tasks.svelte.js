// The runner, live: one EventSource for the whole app (docs/API.md "Live events"). The server keeps the
// snapshot; events only tell us when to re-read it (at most once a second). `changes` counts finished items so
// lists (the queue, the library) can reload when something lands.
import { get } from "./api.js";

export const tasks = $state({ status: null, changes: 0, connected: false });

let es = null;
let pending = null;

function refresh() {
  if (pending) return;
  pending = setTimeout(async () => {
    pending = null;
    try {
      tasks.status = await get("/tasks");
    } catch {}
  }, 1000);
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
    refresh();
  });
}

export function disconnectTasks() {
  es?.close();
  es = null;
  tasks.connected = false;
}
