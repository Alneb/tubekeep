// The player's pure logic: SponsorBlock decisions, keys, captions, description links. `npm test`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { askAt, changeText, highlight, muteAt, skipFrom } from "../src/lib/player/sponsorblock.js";
import { keyAction, stepSpeed } from "../src/lib/player/keys.js";
import { captionLangs, cueIndex, cuesAt, orderTracks, parseVtt, pickTrack, pieces, preferredTrack, spoiler, trackName } from "../src/lib/text.js";

const seg = (uuid, category, start_s, end_s) => ({ uuid, category, start_s, end_s });
const defaults = { sponsor: "skip", selfpromo: "skip", intro: "show", filler: "mute", outro: "ask" };
const actionOf = (c) => defaults[c] ?? "show";

test("skips when the playhead is anywhere inside, not only at the start", () => {
  const s = [seg("a", "sponsor", 10, 20)];
  assert.equal(skipFrom(s, 9.9, actionOf), null);
  assert.equal(skipFrom(s, 10, actionOf).to, 20);
  assert.equal(skipFrom(s, 15.3, actionOf).to, 20, "a seek into the middle still skips (TubeArchivist's 0.3 s window missed this)");
  assert.equal(skipFrom(s, 19.97, actionOf), null, "at the end it is over: no loop");
  assert.equal(skipFrom(s, 20, actionOf), null);
});

test("touching and overlapping skips are one jump; other categories follow their action", () => {
  const s = [seg("a", "sponsor", 10, 20), seg("b", "selfpromo", 20, 30), seg("c", "sponsor", 25, 40), seg("d", "intro", 0, 5)];
  const r = skipFrom(s, 12, actionOf);
  assert.equal(r.to, 40);
  assert.deepEqual(r.segments.map((x) => x.uuid), ["a", "b", "c"]);
  assert.equal(skipFrom(s, 2, actionOf), null, "intro is set to show");
});

test("undo lets a segment play", () => {
  const s = [seg("a", "sponsor", 10, 20)];
  assert.equal(skipFrom(s, 12, actionOf, new Set(["a"])), null);
});

test("mute, ask and the highlight point", () => {
  const s = [seg("f", "filler", 50, 60), seg("o", "outro", 90, 100), seg("h", "poi_highlight", 33, 33)];
  assert.ok(muteAt(s, 55, actionOf));
  assert.ok(!muteAt(s, 61, actionOf));
  assert.equal(askAt(s, 95, actionOf).uuid, "o");
  assert.equal(highlight(s).start_s, 33);
  assert.equal(skipFrom([seg("h", "poi_highlight", 33, 33)], 33, () => "skip"), null, "a point is never skipped");
});

test("keys are YouTube's, and never taken from a text field or a browser shortcut", () => {
  const k = (key, extra = {}) => keyAction({ key, target: { tagName: "DIV" }, ...extra });
  assert.deepEqual(k("k"), { do: "toggle" });
  assert.deepEqual(k("j"), { do: "seekBy", by: -10 });
  assert.deepEqual(k("ArrowRight"), { do: "seekBy", by: 5 });
  assert.deepEqual(k("7"), { do: "seekTo", fraction: 0.7 });
  assert.deepEqual(k(">"), { do: "speed", dir: 1 });
  assert.equal(k("k", { target: { tagName: "INPUT" } }), null);
  assert.equal(k("f", { ctrlKey: true }), null);
  assert.equal(k(" ", { target: { tagName: "BUTTON" } }), null, "space on a button clicks the button");
  assert.equal(k("x"), null);
});

test("speed steps stay within 0.25–3", () => {
  assert.equal(stepSpeed(1, 1), 1.25);
  assert.equal(stepSpeed(1, -1), 0.75);
  assert.equal(stepSpeed(3, 1), 3);
  assert.equal(stepSpeed(0.25, -1), 0.25);
  assert.equal(stepSpeed(1.1, -1), 1, "an odd rate snaps to the next offered one");
});

test("WebVTT as tubekeep writes it", () => {
  const cues = parseVtt("WEBVTT\n\n00:00:01.200 --> 00:00:03.360\nAll right, so here we are\nelephants\n\n2\n00:05.318 --> 00:07.974 align:start\n<c>the cool</c> thing\n\nNOTE hi\n");
  assert.deepEqual(cues, [
    { start: 1.2, end: 3.36, text: "All right, so here we are\nelephants" },
    { start: 5.318, end: 7.974, text: "the cool thing" },
  ]);
  assert.deepEqual(cuesAt(cues, 2).map((c) => c.start), [1.2]);
  assert.deepEqual(cuesAt(cues, 4), []);
  assert.equal(cueIndex(cues, 4), 0);
  assert.equal(cueIndex(cues, 0.5), -1);
});

test("descriptions: links and timestamps", () => {
  assert.deepEqual(pieces("Intro 0:00, part 1:02:03 see https://x.org/a.", 4000), [
    { text: "Intro " },
    { time: 0, text: "0:00" },
    { text: ", part " },
    { time: 3723, text: "1:02:03" },
    { text: " see " },
    { link: "https://x.org/a" },
    { text: "." },
  ]);
  assert.deepEqual(pieces("at 12:30 pm", 300), [{ text: "at " }, { text: "12:30" }, { text: " pm" }], "past the end: not a timestamp");
  assert.deepEqual(pieces("1:75"), [{ text: "1:75" }]);
  assert.deepEqual(pieces(""), []);
});

test("captions: the wanted languages in order, a person's track before the automatic one", () => {
  const subs = [{ lang: "de", auto: true }, { lang: "en", auto: false }, { lang: "es", auto: true }, { lang: "pt-PT", auto: true }];
  assert.equal(pickTrack(subs, ["es", "en"]), "es.auto");
  assert.equal(pickTrack([...subs, { lang: "es", auto: false }], ["es", "en"]), "es");
  assert.equal(pickTrack(subs, ["pt"]), "pt-PT.auto", "a bare language takes its regions");
  assert.equal(pickTrack(subs, ["pt-BR"]), "", "another region is not it");
  assert.equal(pickTrack(subs, ["ja"]), "", "none wanted: captions stay off");
  assert.equal(preferredTrack(subs, null, ["ja"]), "en", "something must show: a person's track");
  assert.equal(preferredTrack(subs, "de", []), "en", "no manual German: the first manual one");
  assert.equal(preferredTrack([{ lang: "fr", auto: true }], null, []), "fr.auto");
  assert.equal(preferredTrack([], null, []), "");
  assert.deepEqual(captionLangs([], ["es-ES", "es", "en-US"]), ["es", "en"]);
  assert.deepEqual(captionLangs(["it"], ["es"]), ["it"]);
});

test("captions menu: the wanted languages first, then people's tracks by name, then automatic ones", () => {
  const subs = [{ lang: "de", auto: true }, { lang: "it", auto: false }, { lang: "en", auto: false }, { lang: "es", auto: true }, { lang: "fr", auto: false }, { lang: "en", auto: true }];
  const order = orderTracks(subs, ["es", "en"]).map((s) => `${s.lang}${s.auto ? "*" : ""}`);
  assert.deepEqual(order, ["es*", "en", "en*", "fr", "it", "de*"]);
  assert.equal(trackName({ lang: "pt-PT", auto: true }), "European Portuguese (auto)");
  assert.equal(trackName({ lang: "xx-nope!", auto: false }), "xx-nope!");
});

// ── the share sheet (lib/share.js) ──
import { sharedLink, videoId } from "../src/lib/share.js";

test("finds the shared link wherever the sending app put it", () => {
  assert.equal(sharedLink({ text: "https://youtu.be/dQw4w9WgXcQ?si=abc" }), "https://youtu.be/dQw4w9WgXcQ?si=abc");
  assert.equal(sharedLink({ title: "A video", text: "Watch this: https://youtu.be/dQw4w9WgXcQ." }), "https://youtu.be/dQw4w9WgXcQ");
  assert.equal(sharedLink({ url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ", text: "x https://other.example" }), "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
  assert.equal(sharedLink({ text: " dQw4w9WgXcQ " }), "dQw4w9WgXcQ");
  assert.equal(sharedLink({ title: "no link here" }), null);
  assert.equal(sharedLink({}), null);
});

test("knows a video link from a channel or a foreign one", () => {
  assert.equal(videoId("https://youtu.be/dQw4w9WgXcQ?si=abc"), "dQw4w9WgXcQ");
  assert.equal(videoId("https://m.youtube.com/watch?v=dQw4w9WgXcQ&t=4"), "dQw4w9WgXcQ");
  assert.equal(videoId("https://www.youtube.com/shorts/dQw4w9WgXcQ"), "dQw4w9WgXcQ");
  assert.equal(videoId("https://www.youtube.com/@someone/videos"), null);
  assert.equal(videoId("https://evil.example/watch?v=dQw4w9WgXcQ"), null);
});

// ── the browser extension's pure helpers (extension/lib.js) ──
import { addOutcome, cookiesFile, judge, serverOrigin, signedIn } from "../../extension/lib.js";

test("the server's address, however it is typed", () => {
  assert.equal(serverOrigin("tube.example"), "https://tube.example");
  assert.equal(serverOrigin(" https://tube.example/ "), "https://tube.example");
  assert.equal(serverOrigin("http://10.0.0.5:8090"), "http://10.0.0.5:8090");
  assert.equal(serverOrigin("https://example.org/tube/"), "https://example.org/tube", "a sub-path deployment keeps its path");
  assert.equal(serverOrigin("ftp://x"), null);
  assert.equal(serverOrigin(""), null);
});

test("a sign-in proxy's redirect and tubekeep's own 401 both mean: sign in", () => {
  assert.equal(judge({ type: "opaqueredirect", status: 0 }).kind, "signin");
  assert.equal(judge({ type: "basic", status: 302 }).kind, "signin");
  assert.equal(judge({ type: "basic", status: 401, isJson: true, json: { error: "sign in" } }).kind, "signin");
  assert.match(judge({ type: "basic", status: 403, isJson: true, json: null }).text, /administrators/);
  assert.match(judge({ type: "basic", status: 200, isJson: false }).text, /not as tubekeep/, "an HTML page at that address is not success");
  assert.equal(judge({ type: "basic", status: 500, isJson: true, json: { error: "boom" } }).text, "boom");
  assert.deepEqual(judge({ type: "basic", status: 200, isJson: true, json: { queued: [] } }), { kind: "ok", json: { queued: [] } });
});

test("an add's answer in words", () => {
  assert.equal(addOutcome({ queued: ["x"], skipped: [], run_refused: null }, "archive").text, "Queued.");
  assert.equal(addOutcome({ queued: [], skipped: [{ target: "x", reason: "already in the library" }] }, "archive").kind, "kept");
  assert.match(addOutcome({ queued: [], skipped: [{ target: "x", reason: "channels and playlists arrive with subscriptions" }] }).text, /^Not added: channels/);
  assert.equal(addOutcome({ queued: [], skipped: [{ target: "x", reason: "already in the queue" }] }, "watch-later").text, "Already in the queue. It is on your Watch later list.");
  assert.match(addOutcome({ queued: ["x"], skipped: [], run_refused: "YouTube asked to slow down" }, "watch-later").text, /Watch later list\. Not started yet/);
});

test("YouTube's cookies as a Netscape file yt-dlp reads", () => {
  const c = (domain, name, extra = {}) => ({ domain, name, value: "v", path: "/", secure: true, expirationDate: 1900000000.5, ...extra });
  const file = cookiesFile([c(".youtube.com", "VISITOR_INFO1_LIVE"), c("www.youtube.com", "PREF", { secure: false, expirationDate: undefined }), c(".google.com", "SID")]);
  const lines = file.trim().split("\n");
  assert.equal(lines[0], "# Netscape HTTP Cookie File");
  assert.deepEqual(lines.slice(3), [".youtube.com\tTRUE\t/\tTRUE\t1900000000\tVISITOR_INFO1_LIVE\tv", "www.youtube.com\tFALSE\t/\tFALSE\t0\tPREF\tv"], "google.com's are not sent");
  assert.equal(signedIn([c(".youtube.com", "VISITOR_INFO1_LIVE")]), false);
  assert.equal(signedIn([c(".youtube.com", "__Secure-3PAPISID")]), true);
});

test("video quality presets round-trip as yt-dlp -f / -S, anything else is custom", async () => {
  const { presetOf, presetSettings, HEIGHTS, CODECS } = await import("../src/lib/ytformat.js");
  for (const h of HEIGHTS) for (const c of Object.keys(CODECS)) {
    const s = presetSettings(h, c);
    assert.deepEqual(presetOf(s.format, s.format_sort), { height: h, codec: c }, `${h}/${c}`);
  }
  assert.deepEqual(presetSettings("1440", "av1"), { format: "bv*+ba/b", format_sort: "vcodec:av01,acodec:opus,res:1440" }, "codec before size: AV1 + Opus wins over a larger VP9");
  assert.deepEqual(presetSettings("", "h264"), { format: "bv*+ba/b", format_sort: "vcodec:h264,acodec:aac" });
  assert.deepEqual(presetOf("bv*+ba/b", "res:720"), { height: "720", codec: "" });
  assert.deepEqual(presetOf("bv*+ba/b", ""), { height: "", codec: "" }, "the default is the 'best' preset");
  const ta = "bestvideo[height<2160][codec^=av01]+bestaudio/bestvideo[height<2160]+bestaudio/best[height<2160][codec^=av01]/best[codec^=av01]/best[height<2160]";
  assert.equal(presetOf(ta, ""), null, "TubeArchivist's imported string is custom");
  assert.equal(presetOf("bv*+ba/b", "res:1000"), null, "a height not in the list");
  assert.equal(presetOf("bv*+ba/b", "vcodec:av01"), null, "a sort not in the list");
  assert.equal(presetOf("bv*+ba/b", "res:1080,vcodec:av01,acodec:opus"), null, "size before codec is not the preset");
});

test("the File panel says what is in the file", async () => {
  const { summary, lines, bytes } = await import("../src/lib/mediainfo.js");
  const f = {
    container: "mkv", size_bytes: 1234567890, duration_s: 600, bit_rate: 1700000, cover: true, attachments: ["info.json"], chapters: 3,
    video: [{ codec: "av1", profile: "Main", width: 1920, height: 1080, fps: 59.94, bit_rate: null, hdr: null }],
    audio: [{ codec: "opus", channels: 2, sample_rate: 48000, bit_rate: null, language: "eng", default: true }],
    subtitles: [{ codec: "subrip", language: "eng" }, { codec: "subrip", language: null }],
  };
  assert.equal(summary(f), "1080p60 AV1 · Opus · 1.15 GiB");
  assert.deepEqual(lines(f), [
    "MKV · 1.15 GiB · 1.7 Mb/s overall",
    "Video: AV1 Main · 1920×1080 · 59.94 fps",
    "Audio: Opus · stereo · 48 kHz · eng",
    "Subtitles inside: eng, SRT",
    "Also inside: cover, info.json, 3 chapters",
  ]);
  assert.equal(bytes(512), "512 B");
  assert.equal(summary({ ...f, video: [], audio: [{ ...f.audio[0], codec: "aac" }], size_bytes: 5e6 }), "AAC · 4.77 MiB", "audio only");
});

test("the current download in words, and progress events applied at once", async () => {
  const { apply, streamText, progressText, runText } = await import("../src/lib/progress.js");
  assert.equal(streamText("video", { format_id: "399", vcodec: "av01.0.09M.08", acodec: "none", height: 1080 }), "Video stream · AV1 1080p");
  assert.equal(streamText("audio", { format_id: "233", vcodec: "none", height: 144 }), "Audio stream", "YouTube's HLS audio names no codec");
  assert.equal(streamText("audio", { vcodec: "none", acodec: "opus" }), "Audio stream · Opus");
  assert.equal(streamText("video_audio", { vcodec: "avc1.64002A", acodec: "mp4a.40.2", height: 360 }), "Video and audio · H.264 360p + AAC");
  assert.equal(streamText("subtitles", null), "Subtitles");
  assert.equal(streamText("other", null), null);
  assert.equal(streamText(null, null), null);
  assert.equal(progressText({ fraction: 0.456, downloaded_bytes: 120 * 2 ** 20, total_bytes: 260 * 2 ** 20, speed: 4.2e6, eta_seconds: 35 }), "45 % · 120 MiB of 260 MiB · 4.2 MB/s · 0:35 left");
  assert.equal(progressText({ fraction: null, downloaded_bytes: 0 }), "", "nothing reported yet");
  assert.equal(runText({ total: 12, done: 3, failed: 0, waiting: 0 }, true), "Video 4 of 12 · 3 done");
  assert.equal(runText({ total: 5, done: 3, failed: 1, waiting: 1 }, false), "Last run: 5 to do · 3 done · 1 failed · 1 for later");
  {
    const st = { current: null };
    assert.equal(apply(st, { event: "item_started", id: "a", title: "A" }), false, "the queue changes too: re-read");
    assert.equal(apply(st, { event: "progress", id: "a", fraction: 0.5, downloaded_bytes: 5, total_bytes: 10, speed: 1, eta_seconds: 5, stream: null }), true);
    assert.equal(st.current.fraction, 0.5);
    assert.equal(apply(st, { event: "progress", id: "b", fraction: 0.1 }), false, "another video: re-read");
    assert.equal(apply(st, { event: "described", id: "a", title: "Real title", channel: "Ch" }), true);
    assert.equal(st.current.title, "Real title");
    apply(st, { event: "note", id: "a", text: "n" });
    assert.deepEqual(st.current.notes, ["n"]);
    assert.equal(apply(st, { event: "wait", id: "a", seconds: 15, why: "the pause between two subtitle files" }), true);
    assert.ok(st.current.wait_until > Date.now() / 1000 + 14 && st.current.wait_why.startsWith("the pause"));
    apply(st, { event: "stage", id: "a", stage: "probe", detail: "reading the metadata" });
    assert.equal(st.current.steps.length, 1, "each stage is a step");
  }
  const { stepTimes, stepsText } = await import("../src/lib/progress.js");
  const steps = [
    { stage: "probe", detail: "reading the metadata", at: 100 },
    { stage: "probe", detail: "“T” — C · subtitles: en", at: 104 },
    { stage: "download", detail: "into /work", at: 105 },
    { stage: "files", detail: "Putting the video and audio together (no re-encoding)…", at: 235 },
    { stage: "files", detail: "moving into the library, writing sidecars", at: 255 },
    { stage: "files", detail: "Putting the subtitles, title, tags, cover into the file (one pass: the whole file is written once)…", at: 256 },
    { stage: "index", detail: "x", at: 301 },
  ];
  assert.deepEqual(stepTimes(steps, 302).map((s) => [s.name, s.seconds]), [
    ["Reading", 5], ["Downloading", 130], ["Putting the video and audio together", 20], ["Into the library", 1],
    ["Putting the subtitles, title, tags, cover into the file", 45], ["Indexing", 1],
  ]);
  assert.equal(stepsText(steps.slice(0, 3), 110), "Reading 0:05 · Downloading 0:05");
  assert.equal(stepsText([], 1), "");
});

test("a SponsorBlock change in the history reads as words", () => {
  assert.equal(
    changeText({ added: [{ category: "sponsor", start_s: 50, end_s: 60.4 }], removed: [{ category: "poi_highlight", start_s: 125, end_s: 125 }] }),
    "SponsorBlock: new sponsor 0:50–1:00; gone highlight at 2:05",
  );
  assert.equal(changeText({ removed: [{ category: "outro", start_s: 598, end_s: 612 }] }), "SponsorBlock: gone outro / end cards 9:58–10:12");
});

test("a comment's spoiler gap hides what follows; short gaps shrink to one line", () => {
  assert.deepEqual(spoiler("Great ending\n\n\n\n\n.\nㅤ\n\nhe dies at 10:00"), { shown: "Great ending", hidden: "he dies at 10:00" });
  assert.deepEqual(spoiler("one\n\n\ntwo\nthree"), { shown: "one\n\ntwo\nthree", hidden: "" });
  assert.deepEqual(spoiler("\n\n\n\n\nonly after"), { shown: "only after", hidden: "" }, "nothing above: nothing to hide");
  assert.deepEqual(spoiler(""), { shown: "", hidden: "" });
});

test("the refresh in words: groups, how it ended, when the next runs", async () => {
  const { doneText, endBadge, endText, groupsText, groupTotal, whenText, GROUPS } = await import("../src/lib/refresh.js");
  assert.deepEqual([endBadge(null), endBadge({ reason: "drained" }), endBadge({ reason: "back_off" })], ["Running", "Finished", "YouTube said wait"]);
  assert.ok(GROUPS.every((g) => g.length === 3 && g[2].length <= 24), "every group has a short label for the table");
  const g = { recheck: 0, still_gone: 0, ladder: 3, missing: 40, oldest: 0, asked: 0 };
  assert.equal(groupTotal(g), 43);
  assert.equal(groupsText(g), "3 young videos (1, 7, 30 days after publication) · 40 videos lacking subtitles or comments");
  assert.equal(groupsText({}), "nothing");
  assert.equal(endText({ reason: "drained" }, true), "finished; YouTube refused caption files, so the rest of tonight's subtitles wait for tomorrow");
  assert.equal(endText({ reason: "needs_fix", message: "add cookies" }, false), "stopped: add cookies");
  assert.equal(endText(null, false), "running");
  const r = { due: g, looked_at: { ...g, missing: 10 }, changed: 2, tracks_added: 25, tracks_changed: 0, comment_passes: 1, gaps_filled: 9, suspects: 0, skipped: 1 };
  assert.equal(doneText(r), "13 of 43 looked at · 2 changed on YouTube · 25 subtitle tracks added · 1 comment passes · 9 videos complete now · 1 without an answer");
  const now = new Date(2026, 11, 20, 14, 30).getTime();
  assert.equal(whenText(now / 1000 + 30, now), "now");
  assert.equal(whenText(now / 1000 + 25 * 60, now), "in 25 min");
  assert.match(whenText(new Date(2026, 11, 21, 3, 0).getTime() / 1000, now), /^tomorrow 0?3:00( AM)?$/i); // the browser's clock format: 03:00, 3:00 AM…
  assert.equal(whenText(null, now), null);
});

test("a refresh report event updates the status live", async () => {
  const { apply } = await import("../src/lib/progress.js");
  const st = { current: null };
  assert.equal(apply(st, { event: "refresh_report", report: { started_at: 1, due: { ladder: 2, asked: 0 } } }), true);
  assert.equal(st.refresh.started_at, 1);
  apply(st, { event: "refresh_report", report: { started_at: 2, due: { asked: 1 } } });
  assert.equal(st.refresh.started_at, 1, "a refresh asked for by hand keeps the scheduled one's numbers");
});

test("a background job's time left comes from its pace since its run began", async () => {
  const { etaText } = await import("../src/lib/refresh.js");
  const now = Date.parse("2026-12-20T12:00:00Z");
  const job = { state: "resting", started_at: "2026-12-20T10:00:00Z", done: 100, total: 400 };
  assert.equal(etaText(job, now), "about 6 h left at this pace");
  assert.equal(etaText({ ...job, started_at: "2026-12-20T11:59:30Z" }, now), null, "too early to tell");
  assert.equal(etaText({ ...job, state: "idle" }, now), null);
  assert.equal(etaText({ ...job, done: 400 }, now), null, "done");
  assert.equal(etaText({ ...job, done: 390 }, now), "about 3 min left at this pace");
});

// ---- own videos ----
import { VIDEO_ID, isOwn, matching, sendFile, sendable, wishes } from "../src/lib/own.js";

test("own ids are told from YouTube's", () => {
  assert.ok(isOwn("own-0123456789abcdef") && isOwn("ownc-0123456789abcdef"));
  for (const id of ["dQw4w9WgXcQ", "own-0123456", "UCuAXFkgsw1L7xaCfnd5JJOw", "", undefined]) assert.ok(!isOwn(id), String(id));
  const watch = new RegExp(`^/watch/(${VIDEO_ID})$`);
  assert.ok(watch.test("/watch/dQw4w9WgXcQ") && watch.test("/watch/own-0123456789abcdef"));
  assert.ok(!watch.test("/watch/own-0123456789abcde") && !watch.test("/watch/a"));
});

/** A server that keeps what it is sent and does as `answers` says first. */
function server(size, answers = [], had = 0) {
  const got = new Uint8Array(size);
  let have = had;
  const log = [];
  const file = { size, slice: (a, b) => ({ a, b }) };
  const opts = {
    piece: 4 << 20, waiting: (s) => log.push(s === null ? "on" : `wait ${s}`), moved: () => {}, stopped: () => false, sleep: async () => {},
    put: async (offset, { a, b }) => {
      const x = answers.shift();
      if (x === "lost") { have = b; got.fill(1, a, b); return { status: 0 }; } // it arrived, the answer did not
      if (x) return x;
      if (offset !== have) return { status: 409, have };
      got.fill(got[a] ? 2 : 1, a, b);
      have = b;
      return { status: 200, have };
    },
  };
  return { file, opts, got, log };
}
test("a file arrives whole and once, whatever happens on the way", async () => {
  const size = (10 << 20) + 7;
  for (const answers of [[], [{ status: 413 }, { status: 413 }], ["lost"], [{ status: 0 }, { status: 502 }], [{ status: 429 }]]) {
    const s = server(size, answers);
    assert.equal(await sendFile(s.file, 0, s.opts), true);
    assert.ok(s.got.every((x) => x === 1));
  }
  const s = server(size, [], 5 << 20);
  await sendFile(s.file, 0, s.opts); // believed to be at the start: the server's word wins
  assert.ok(s.got.subarray(5 << 20).every((x) => x === 1) && !s.got[0]);
});
test("a refusal ends the upload with the server's words, an endless disagreement too", async () => {
  const full = server(100, [{ status: 507, error: "the disk is full" }]);
  await assert.rejects(sendFile(full.file, 0, full.opts), /disk is full/);
  const stuck = server(100, Array(20).fill({ status: 409, have: 0 }));
  await assert.rejects(sendFile(stuck.file, 0, stuck.opts));
});

test("the same files are found again, also without their folder", () => {
  const want = { name: "Rosa/lake.mp4", size: 5 };
  const files = [{ name: "lake.mp4", size: 4 }, { name: "lake.mp4", size: 5 }, { name: "Rosa/lake.mp4", size: 5 }];
  assert.equal(matching(files, want), files[2]);
  assert.equal(matching(files.slice(0, 2), want), files[1]);
  assert.equal(matching(files.slice(0, 1), want), null);
});

test("only what was typed over is sent as a wish; companions go before their video", () => {
  const v = { file: "a.mp4", title: "A", date: "", guess: { title: "A", date: null }, notYoutube: false, picture: "a.jpg", subtitles: [{ file: "a.srt" }] };
  assert.deepEqual(wishes([v]), {});
  assert.deepEqual(wishes([{ ...v, title: "B ", date: "2024-01-02", notYoutube: true }]), { "a.mp4": { title: "B", date: "2024-01-02", not_youtube: true } });
  assert.deepEqual(sendable({ videos: [v], channel_picture: "cover.jpg" }), ["cover.jpg", "a.jpg", "a.srt", "a.mp4"]);
});
