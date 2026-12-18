// What another app shared: the link inside it. Android's YouTube app sends "https://youtu.be/<id>?si=…" in `text`
// (sometimes after the title); browsers send `url`. The server parses the link itself (videos, shorts, channels,
// playlists); this only finds it.
// `videoId` lives with the browser extension (one copy for both; vite.config.js allows the import).
export { videoId } from "../../../extension/lib.js";

const LINK = /https?:\/\/[^\s<>"']+/i;
const ID = /^[\w-]{11}$/;

/** The first link of `url`, `text`, `title` (in that order), else a bare video id, else null. */
export function sharedLink({ url, text, title } = {}) {
  for (const v of [url, text, title]) {
    const m = (v || "").match(LINK);
    if (m) return m[0].replace(/[.,;:!?)\]}]+$/, ""); // the sentence's punctuation, not the link's
  }
  for (const v of [url, text]) if (ID.test((v || "").trim())) return v.trim();
  return null;
}
