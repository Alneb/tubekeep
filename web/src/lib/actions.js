// What one can do with a video, the same from its page and from its menu in a list.
import { del, get, post, put } from "./api.js";
import { copyText } from "./copy.js";
import { isOwn } from "./own.js";
import { ask } from "./dialogs.svelte.js";

const enc = encodeURIComponent;
export const setWatched = (id, watched) => put(`/videos/${id}/watched`, { watched });
export const setLater = (id, later) => put(`/videos/${id}/later`, { later });
/** The next nightly refresh takes queued videos first (administrators: it asks YouTube). */
export const setQueued = (id, queued) => put(`/videos/${id}/refresh`, { queued });
export const myPlaylists = async () => (await get("/playlists")).filter((p) => p.mine);

/** Puts the video on one of the user's playlists, or takes it off; says whether it is on it now. */
export async function toggleInPlaylist(id, playlist) {
  const ids = (await get(`/playlists/${enc(playlist)}`)).entries.map((e) => e.id);
  const on = !ids.includes(id);
  await put(`/playlists/${enc(playlist)}/items`, { videos: on ? [...ids, id] : ids.filter((x) => x !== id) });
  return on;
}

/** Asks for a title and makes a playlist with these videos; null when cancelled. */
export async function newPlaylist(videos = []) {
  const a = await ask({ title: "New playlist", ok: "Create", field: { label: "Title", placeholder: "What it is about" } });
  if (!a?.text.trim()) return null;
  const title = a.text.trim();
  return { id: (await post("/playlists", { title, videos })).id, title, mine: true };
}

/** Asks, then deletes the video and everything kept with it; false when cancelled. */
export async function removeVideo(v) {
  const a = await ask({
    title: "Delete this video?", danger: true, ok: "Delete", check: isOwn(v.id) ? null : "Never download it again",
    text: `“${v.title}” and everything kept with it (subtitles, comments, pictures, history) are removed from the disk. This cannot be undone.`,
  });
  if (!a) return false;
  await del(`/videos/${v.id}${a.checked ? "?ignore=true" : ""}`);
  return true;
}

/** A public link to a video, or to all of a channel's (administrators; Settings, Sharing): made and copied (`copied`: whether the
 *  browser let it). */
export async function shareLink(target, what) {
  const a = await ask({
    title: "Make a share link", ok: "Make and copy", text: `A public page of ${what}, no sign-in needed. Settings, Sharing lists the links and removes them.`,
    field: { label: "Days until it stops working", hint: "Empty: until you remove it", value: "30", inputmode: "numeric" },
  });
  if (!a) return null;
  const l = await post("/shares", { target, expires_days: a.text.trim() ? +a.text : null });
  const url = location.origin + l.path;
  const copied = await copyText(url);
  if (!l.working) await ask({ title: "The link is made, but does not work yet", only: true, text: "Public pages are off, or this is never public: Settings, Sharing." });
  return { url, copied };
}
