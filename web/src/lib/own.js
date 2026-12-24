// The user's own videos (docs/MANUAL.md): telling them from YouTube's, reading what was dropped on the page, and
// sending a file in pieces. No state and no page here, so the unit tests can run it.

/** A video or channel that did not come from YouTube: nothing about it can be asked there. */
export const isOwn = (id) => /^ownc?-[0-9a-f]{16}$/.test(id ?? "");

/** An id of the library in an address: YouTube's 11 characters or an own one. */
export const VIDEO_ID = "own-[0-9a-f]{16}|[\\w-]{11}";

const MIN_PIECE = 256 << 10;
const base = (name) => name.slice(name.lastIndexOf("/") + 1);

/**
 * Sends `file` from byte `have` on. `put(offset, blob)` answers `{ status, have, error }` (status 0: no connection).
 * A piece a proxy finds too big (413) is halved; an answer that never came is asked again, waiting longer each time;
 * the server's word on how much it has always wins, so nothing is sent into the wrong place.
 *   moved(have)       after each piece
 *   waiting(seconds)  no connection: the next try is that far away (null: going on)
 *   stopped()         true: give up quietly
 * Returns true when the server has all of it; throws when it refuses.
 */
export async function sendFile(file, have, { piece, put, moved, waiting, stopped, sleep }) {
  let tries = 0;
  while (have < file.size) {
    if (stopped()) return false;
    const r = await put(have, file.slice(have, Math.min(have + piece, file.size)));
    if (r.status === 200 || r.status === 409) {
      // Told twice that it has what it had: something else writes there.
      if (r.status === 409 && r.have === have && ++tries > 5) throw new Error("the upload does not go on");
      if (r.have > have) tries = 0;
      have = r.have;
      waiting(null);
      moved(have);
    } else if (r.status === 413 && piece > MIN_PIECE) {
      piece = Math.max(MIN_PIECE, piece / 2);
    } else if (r.status === 0 || r.status === 429 || (r.status >= 500 && r.status !== 507)) {
      const s = Math.min(60, 2 * 2 ** tries++);
      waiting(s);
      await sleep(s * 1000);
    } else throw new Error(r.error || `the server refused it (${r.status})`);
  }
  return true;
}

/** Finds among chosen files the one an unfinished upload means: same path and size, else same name and size. */
export function matching(files, want) {
  const same = files.filter((f) => f.size === want.size);
  return same.find((f) => f.name === want.name) ?? same.find((f) => base(f.name) === base(want.name)) ?? null;
}

/** Files and folders dropped on the page, as `{ name: "Folder/file.mp4", size, modified, file }`. */
export async function dropped(transfer) {
  const entries = [...transfer.items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean); // before the first await
  const plain = [...transfer.files];
  if (!entries.length) return plain.map((f) => found(f, f.name));
  const out = [];
  const walk = async (entry, path) => {
    if (entry.isFile) {
      const f = await new Promise((ok, no) => entry.file(ok, no));
      out.push(found(f, path + f.name));
    } else {
      const reader = entry.createReader();
      // A long folder comes a hundred at a time.
      for (;;) {
        const some = await new Promise((ok, no) => reader.readEntries(ok, no));
        if (!some.length) break;
        for (const e of some) await walk(e, `${path}${entry.name}/`);
      }
    }
  };
  for (const e of entries) await walk(e, "");
  return out;
}
/** The same for files picked with a button. */
export const picked = (list) => [...list].map((f) => found(f, f.webkitRelativePath || f.name));
const found = (file, name) => ({ name, size: file.size, modified: Math.floor(file.lastModified / 1000) || null, file });

/** What to send of a plan, in order: the channel's picture, then each video after what lies beside it. */
export function sendable(plan) {
  const names = plan.channel_picture ? [plan.channel_picture] : [];
  for (const v of plan.videos) names.push(...[v.picture, v.info_json, v.nfo, v.description, ...v.subtitles.map((s) => s.file)].filter(Boolean), v.file);
  return names;
}

/** `{ file: wish }` for what the user changed; the rest stays the server's to work out (it also reads the files). */
export function wishes(videos) {
  const out = {};
  for (const v of videos) {
    const w = {};
    if (v.title.trim() && v.title !== v.guess.title) w.title = v.title.trim();
    if (v.date && v.date !== v.guess.date) w.date = v.date;
    if (v.notYoutube) w.not_youtube = true;
    if (Object.keys(w).length) out[v.file] = w;
  }
  return out;
}

/** Seconds left at this speed: "3 min left". */
export function left(bytes, perSecond) {
  if (!(perSecond > 0)) return "";
  const s = bytes / perSecond;
  return s < 60 ? "less than a minute left" : s < 5400 ? `${Math.round(s / 60)} min left` : `${Math.round(s / 3600)} h left`;
}

/** Shows a changed picture at once: its address stays the same, and the page still holds the old one. */
export function repaint(path) {
  const again = (url) => (url.includes(`${path}?`) || url.endsWith(path) ? `${url.replace(/[?&]v=\d+$/, "")}${url.includes("?") ? "&" : "?"}v=${Date.now()}` : url);
  for (const i of document.images) {
    if (!i.src.includes(path)) continue;
    if (i.srcset) i.srcset = i.srcset.split(", ").map((s) => s.split(" ")).map(([u, w]) => [again(u), w].filter(Boolean).join(" ")).join(", ");
    i.src = again(i.src);
  }
  for (const p of document.querySelectorAll("video[poster]")) if (p.poster.includes(path)) p.poster = again(p.poster);
}
