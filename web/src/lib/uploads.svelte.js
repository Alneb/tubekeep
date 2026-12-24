// Uploads of own videos, kept going while the user looks at other pages. The server keeps what arrived; this knows
// the chosen files (which a browser forgets when the page closes) and sends them one after another.
import { del, get, post } from "./api.js";
import { matching, sendFile } from "./own.js";

export const uploads = $state({
  list: [], // as GET /own answers
  folder: null, // the library's "Add videos here", for administrators
  piece: 8 << 20,
  now: null, // { id, name, have, size, speed, waiting } of the file being sent
  held: {}, // upload id → true while this page has its files
  errors: {}, // upload id → why sending stopped
});
const files = new Map(); // upload id → [{ name, size, file }]
let busy = false;

export async function loadUploads() {
  const r = await get("/own");
  Object.assign(uploads, { list: r.uploads, folder: r.folder, piece: r.piece });
}

/** Starts one: `into` is `{ channel }` or `{ name }`; `chosen` are the files to send, in order. */
export async function startUpload(into, chosen, wishes) {
  const view = await post("/own/uploads", { into, wishes, files: chosen.map(({ name, size, modified }) => ({ name, size, modified })) });
  uploads.list.push(view);
  hold(view.id, chosen);
}

/** Goes on with an upload whose files were chosen again. Returns how many of the missing files were found. */
export function resume(view, chosen) {
  const missing = view.files.filter((f) => f.have < f.size);
  const found = missing.map((f) => ({ want: f, got: matching(chosen, f) })).filter((x) => x.got);
  if (found.length) hold(view.id, found.map((x) => ({ ...x.got, name: x.want.name })));
  return found.length;
}

function hold(id, chosen) {
  files.set(id, chosen);
  uploads.held[id] = true;
  delete uploads.errors[id];
  run();
}

export async function removeUpload(id) {
  files.delete(id);
  delete uploads.held[id];
  delete uploads.errors[id];
  await del(`/own/uploads/${id}`);
  uploads.list = uploads.list.filter((u) => u.id !== id);
}
export async function retryUpload(id, not_youtube = false) {
  await post(`/own/uploads/${id}/again`, { not_youtube });
  await loadUploads();
}

/** Something is being sent: closing the page would stop it. */
export const sending = () => busy;

async function run() {
  if (busy) return;
  busy = true;
  try {
    while (files.size) {
      const [id, chosen] = files.entries().next().value;
      try {
        await sendAll(id, chosen);
      } catch (e) {
        uploads.errors[id] = e.message;
        delete uploads.held[id];
      }
      files.delete(id);
      uploads.now = null;
      await loadUploads().catch(() => {});
    }
  } finally {
    busy = false;
  }
}

async function sendAll(id, chosen) {
  const at = () => uploads.list.find((u) => u.id === id);
  for (const f of chosen) {
    const n = at()?.files.findIndex((x) => x.name === f.name) ?? -1;
    if (n < 0) return;
    const start = { have: at().files[n].have, time: Date.now() };
    uploads.now = { id, name: f.name, have: start.have, size: f.size, speed: 0, waiting: null };
    const whole = await sendFile(f.file, start.have, {
      piece: uploads.piece,
      put: (offset, blob) => piece(`/api/v1/own/uploads/${id}/${n}?offset=${offset}`, blob),
      moved: (have) => {
        const u = at();
        if (u) u.files[n].have = have;
        const s = (Date.now() - start.time) / 1000;
        Object.assign(uploads.now, { have, speed: s > 1 ? (have - start.have) / s : 0 });
      },
      waiting: (s) => (uploads.now.waiting = s),
      stopped: () => !files.has(id),
      sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    });
    if (!whole) return;
  }
}

// Not through api(): a refusal here is an answer (how much arrived), not an error. A sign-in proxy whose session ended
// sends elsewhere or answers with its own page: no answer either, asked again until the user signed in once more.
async function piece(url, body) {
  try {
    const r = await fetch(url, { method: "PUT", redirect: "manual", credentials: "same-origin", headers: { "content-type": "application/octet-stream" }, body });
    const j = await r.json().catch(() => ({}));
    if (r.ok && !Number.isInteger(j.have)) return { status: 0 };
    return { status: r.status, have: j.have, error: j.error };
  } catch {
    return { status: 0 };
  }
}

addEventListener("beforeunload", (e) => busy && e.preventDefault());
