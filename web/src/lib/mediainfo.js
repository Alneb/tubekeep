// The watch page's "File" panel in words: what GET /api/v1/videos/<id>/file reports (ffprobe of the file).
// Pure, so `npm test` covers it.

const CODEC_NAMES = {
  av1: "AV1", vp9: "VP9", vp8: "VP8", h264: "H.264", hevc: "H.265", mpeg4: "MPEG-4",
  opus: "Opus", aac: "AAC", vorbis: "Vorbis", mp3: "MP3", flac: "FLAC", ac3: "AC-3", eac3: "E-AC-3",
  subrip: "SRT", webvtt: "WebVTT", ass: "ASS", mov_text: "MP4 text",
};
export const codecName = (c) => CODEC_NAMES[c] ?? c.toUpperCase();

/** 1234567890 → "1.15 GiB"; under a MiB in KiB. */
export function bytes(n) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) (n /= 1024), i++;
  return `${i === 0 ? n : n.toFixed(n < 10 ? 2 : n < 100 ? 1 : 0)} ${units[i]}`;
}

/** Bits per second → "2.4 Mb/s" or "128 kb/s". */
export const bitRate = (b) => (b >= 1e6 ? `${(b / 1e6).toFixed(1)} Mb/s` : `${Math.round(b / 1e3)} kb/s`);

const CHANNELS = { 1: "mono", 2: "stereo", 6: "5.1", 8: "7.1" };
export const channels = (n) => CHANNELS[n] ?? `${n} channels`;

/** "1080p60 AV1 · Opus · 1.15 GiB", for the line under the title. */
export function summary(f) {
  const v = f.video[0];
  const a = f.audio[0];
  const fps = v?.fps && v.fps > 31 ? Math.round(v.fps) : "";
  return [
    v && `${v.height}p${fps} ${codecName(v.codec)}${v.hdr ? ` ${v.hdr}` : ""}`,
    a && codecName(a.codec) + (f.audio.length > 1 ? ` (${f.audio.length} tracks)` : ""),
    bytes(f.size_bytes),
  ].filter(Boolean).join(" · ");
}

/** One line per stream, plus what else is inside: the "File" section under "More". */
export function lines(f) {
  const out = [`${f.container.toUpperCase()} · ${bytes(f.size_bytes)}${f.bit_rate ? ` · ${bitRate(f.bit_rate)} overall` : ""}`];
  for (const v of f.video) {
    out.push(`Video: ${codecName(v.codec)}${v.profile ? ` ${v.profile}` : ""} · ${v.width}×${v.height}` +
      `${v.fps ? ` · ${v.fps} fps` : ""}${v.hdr ? ` · ${v.hdr}` : ""}${v.bit_rate ? ` · ${bitRate(v.bit_rate)}` : ""}`);
  }
  for (const a of f.audio) {
    out.push(`Audio: ${codecName(a.codec)} · ${channels(a.channels)}${a.sample_rate ? ` · ${a.sample_rate / 1000} kHz` : ""}` +
      `${a.bit_rate ? ` · ${bitRate(a.bit_rate)}` : ""}${a.language ? ` · ${a.language}` : ""}${f.audio.length > 1 && a.default ? " (default)" : ""}`);
  }
  if (f.subtitles.length) {
    out.push(`Subtitles inside: ${f.subtitles.map((s) => s.language ?? codecName(s.codec)).join(", ")}`);
  }
  const inside = [f.cover && "cover", ...f.attachments, f.chapters && `${f.chapters} chapter${f.chapters === 1 ? "" : "s"}`].filter(Boolean);
  if (inside.length) out.push(`Also inside: ${inside.join(", ")}`);
  return out;
}
