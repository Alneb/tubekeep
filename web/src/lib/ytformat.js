// Video quality as two plain choices (codec, largest size) written as yt-dlp's `-f` and `-S`; anything else is
// "custom" and edited as the raw strings. Pure, so `npm test` covers it.
//
// The presets keep `-f bv*+ba/b` (best video + best audio, else the best single file) and say everything in `-S`:
// a sort never fails to match, so a video without the codec or size asked for still downloads in the next best
// (a `-f` filter like `[vcodec^=av01]` with no fallback would fail it). `res:N` prefers the largest at or under N
// and takes a bigger one only when nothing smaller exists. The `+` in the first choice also lets dubs be merged in.
//
// A codec choice comes BEFORE the size in the sort, so it wins over the size: with "AV1 + Opus" a 720p AV1 stream
// beats a 1080p VP9 one, and another codec is taken only when the video has no AV1 at all. Without one, yt-dlp's
// own order applies: the largest size first, and at the same size AV1, then VP9, then H.264.

export const BEST = "bv*+ba/b";

// Largest height; "" = no limit.
export const HEIGHTS = ["", "2160", "1440", "1080", "720", "480", "360"];

// yt-dlp orders codecs av01 > vp9.2 > vp9 > h265 > h264 and audio opus > vorbis > aac (its FormatSorter);
// `vcodec:X` puts X and what follows it first.
export const CODECS = {
  "": "",
  av1: "vcodec:av01,acodec:opus",
  h264: "vcodec:h264,acodec:aac",
};

/** The preset `{height, codec}` that these settings are, or null when they are custom. */
export function presetOf(format, sort) {
  if ((format ?? "").trim() !== BEST) return null;
  const parts = (sort ?? "").trim();
  const m = /^(.*?),?(?:res:(\d+))?$/.exec(parts);
  const codec = Object.keys(CODECS).find((k) => CODECS[k] === m[1]);
  const height = m[2] ?? "";
  if (!HEIGHTS.includes(height) || codec === undefined) return null;
  return { height, codec };
}

/** `{format, format_sort}` for a preset. */
export function presetSettings(height, codec) {
  return { format: BEST, format_sort: [CODECS[codec] ?? "", height && `res:${height}`].filter(Boolean).join(",") };
}
