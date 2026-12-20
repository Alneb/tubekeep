// The player in a real browser, against the real binary: keys, SponsorBlock (skip + undo, mute, ask, the
// highlight), captions (and in picture-in-picture), progress saved and auto-watched, transcript, comments, theater, double-tap on a touch
// screen, and the message shown when the browser cannot play a file.
//
// The library's test video ("Me at the zoo", 19 s) has chapters and a heatmap but no SponsorBlock segments, so
// the test adds four to the video's JSON on the way to the page (only that one response is rewritten).
// Usage: node test/player.mjs <base url> <name> <password> <video id> [out dir]
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { mkdirSync } from "node:fs";

const [base, name, password, video, out = "shots"] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/player.mjs <base url> <name> <password> <video id> [out dir]");
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const problems = [];
const SEGMENTS = [
  { uuid: "s1", category: "sponsor", start_s: 3, end_s: 6, votes: 5, locked: false },
  { uuid: "s2", category: "filler", start_s: 8, end_s: 10, votes: 1, locked: false },
  { uuid: "s3", category: "outro", start_s: 12, end_s: 14, votes: 1, locked: false },
  { uuid: "s4", category: "poi_highlight", start_s: 15, end_s: 15, votes: 1, locked: false },
];
// Per-category actions as a viewer would set them in Settings: filler muted, outro asked.
const SETTINGS = { theme: "dark", sb_filler: "mute", sb_outro: "ask" };

const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox", "--autoplay-policy=no-user-gesture-required"] });

async function page(width, height, extra = {}) {
  const ctx = await b.newContext({ viewport: { width, height }, deviceScaleFactor: 1, ...extra });
  await ctx.addInitScript((s) => localStorage.getItem("tubekeep-settings") || localStorage.setItem("tubekeep-settings", JSON.stringify(s)), SETTINGS);
  const p = await ctx.newPage();
  p.on("pageerror", (e) => problems.push(`${width}px page error: ${e.message}`));
  p.on("console", (m) => m.type() === "error" && !m.text().includes("401") && problems.push(`${width}px console: ${m.text()}`));
  await p.route(new RegExp(`/api/v1/videos/${video}$`), async (route) => {
    const r = await route.fetch();
    const v = await r.json();
    v.sponsorblock = { fetched_at: new Date().toISOString(), segments: SEGMENTS };
    await route.fulfill({ response: r, json: v });
  });
  await p.goto(base);
  await p.waitForSelector(".tk-login form", { timeout: 5000 });
  await p.fill('input[autocomplete="username"]', name);
  await p.fill('input[type="password"]', password);
  await p.click("button.primary");
  await p.waitForSelector(".tk-app", { timeout: 5000 });
  // Start from "never watched", whatever an earlier run left in the library.
  const r = await p.request.put(`${base}api/v1/videos/${video}/watched`, { data: { watched: false } });
  if (!r.ok()) throw new Error(`resetting the watched state: HTTP ${r.status()}`);
  return p;
}

async function step(label, fn) {
  try {
    await fn();
    console.log("ok  ", label);
  } catch (e) {
    problems.push(`${label}: ${e.message.split("\n")[0]}`);
    console.log("FAIL", label, "—", e.message.split("\n")[0]);
  }
}

const v = (p, f, arg) => p.$eval(".tk-pl video", f, arg);
const t = (p) => v(p, (x) => x.currentTime);
const near = (a, b, tol, what) => {
  if (Math.abs(a - b) > tol) throw new Error(`${what}: ${a.toFixed(2)}, expected ≈ ${b}`);
};
async function until(p, f, arg, what, ms = 4000) {
  try {
    await p.waitForFunction(f, arg, { timeout: ms, polling: 50 });
  } catch {
    throw new Error(`timed out waiting for ${what}`);
  }
}
const at = (p, s) => v(p, (x, s) => (x.currentTime = s), s);

// ---------- desktop
const p = await page(1440, 900);
await step("watch page: the player with its own controls", async () => {
  await p.goto(base + `watch/${video}`);
  await p.waitForSelector(".tk-pl video", { timeout: 5000 });
  await until(p, () => document.querySelector(".tk-pl video").readyState >= 1, null, "metadata");
  if (await v(p, (x) => x.controls)) throw new Error("the browser's own controls are on");
  await until(p, () => document.querySelectorAll(".tk-seek-gap").length === 2, null, "two chapter gaps (3 chapters)");
  const sb = await p.$$eval(".tk-seek-sb", (e) => e.length);
  const pts = await p.$$eval(".tk-seek-point", (e) => e.length);
  if (sb !== 3 || pts !== 1) throw new Error(`segments drawn: ${sb} ranges + ${pts} points, expected 3 + 1`);
  if (!(await p.$(".tk-seek-heat path"))) throw new Error("no heatmap");
});

await step("keys: k plays and pauses, > and < change speed, m mutes, 5 jumps to 50 %", async () => {
  await p.locator(".tk-pl").hover();
  await p.keyboard.press("k");
  await until(p, () => !document.querySelector(".tk-pl video").paused, null, "playing");
  await p.keyboard.press("k");
  await until(p, () => document.querySelector(".tk-pl video").paused, null, "paused");
  await p.keyboard.press(">");
  near(await v(p, (x) => x.playbackRate), 1.25, 0.001, "rate after >");
  if (!(await v(p, (x) => x.preservesPitch))) throw new Error("pitch not kept");
  await p.keyboard.press("<");
  near(await v(p, (x) => x.playbackRate), 1, 0.001, "rate after <");
  await p.keyboard.press("m");
  if (!(await v(p, (x) => x.muted))) throw new Error("m did not mute");
  await p.keyboard.press("m");
  await p.keyboard.press("1");
  near(await t(p), 1.9, 0.15, "1 → 10 %");
  await p.keyboard.press("l");
  near(await t(p), 11.9, 0.3, "l → +10 s");
});

await step("SponsorBlock: a seek into the middle of a sponsor skips it, with Undo", async () => {
  await at(p, 4.5); // paused: the seeked event alone must trigger the skip
  await until(p, () => document.querySelector(".tk-pl video").currentTime >= 5.99, null, "skip to the end of the sponsor (6 s)");
  await p.waitForSelector(".tk-pl-toast", { timeout: 2000 });
  const text = await p.textContent(".tk-pl-toast");
  if (!/Skipped sponsor/.test(text)) throw new Error(`toast says ${text}`);
  await p.click(".tk-pl-toast button");
  near(await t(p), 3, 0.1, "undo goes back to the segment's start");
  await p.keyboard.press("k");
  await until(p, () => document.querySelector(".tk-pl video").currentTime > 3.6, null, "playing on into the segment");
  const now = await t(p);
  if (now >= 5.9) throw new Error("the undone segment was skipped again");
  await p.keyboard.press("k");
});

await step("SponsorBlock: playing into a sponsor skips it (every frame, not a 0.3 s window)", async () => {
  // A fresh page: the Undo above is remembered for the whole visit.
  await p.goto(base + `watch/${video}`);
  await p.waitForSelector(".tk-pl video");
  await until(p, () => document.querySelector(".tk-pl video").readyState >= 1, null, "metadata");
  await at(p, 2.2);
  await p.keyboard.press("k");
  await until(p, () => document.querySelector(".tk-pl video").currentTime >= 6, null, "past the sponsor", 5000);
  await p.waitForSelector(".tk-pl-toast", { timeout: 1000 });
  await p.keyboard.press("k");
});

await step("SponsorBlock: filler is muted while inside, outro asks, the highlight offers a jump", async () => {
  await at(p, 8.6);
  await until(p, () => document.querySelector(".tk-pl video").muted, null, "muted in the filler");
  await at(p, 10.5);
  await until(p, () => !document.querySelector(".tk-pl video").muted, null, "sound back after the filler");
  await at(p, 12.4);
  await p.waitForSelector(".tk-pl-ask >> text=Skip outro", { timeout: 2000 });
  await p.click(".tk-pl-ask >> text=Skip outro");
  near(await t(p), 14, 0.1, "the Ask button skips");
  await at(p, 1);
  await p.keyboard.press("k");
  await p.waitForSelector(".tk-pl-ask >> text=Jump to the highlight", { timeout: 2000 });
  await p.click(".tk-pl-ask >> text=Jump to the highlight");
  near(await t(p), 15, 0.3, "jumped to the highlight");
  await p.keyboard.press("k");
});

await step("captions: c turns them on, drawn by the player from the WebVTT file", async () => {
  await at(p, 1.6);
  await p.keyboard.press("c");
  await p.waitForSelector(".tk-pl-cap", { timeout: 3000 });
  const cap = await p.textContent(".tk-pl-cap");
  if (!/here we are/i.test(cap)) throw new Error(`caption at 1.6 s: ${cap}`);
  await p.locator(".tk-pl").hover();
  await p.screenshot({ path: `${out}/player-captions-1440.png` });
});

await step("picture-in-picture: the captions go into a native track (the small window shows no overlay)", async () => {
  const fire = (name) => p.evaluate((n) => document.querySelector(".tk-pl video").dispatchEvent(new Event(n)), name);
  await fire("enterpictureinpicture");
  await p.waitForSelector(".tk-pl-cap", { state: "detached", timeout: 2000 });
  const t = await p.evaluate(() => [...document.querySelector(".tk-pl video").textTracks].map((x) => [x.mode, x.cues?.length ?? 0]));
  if (!t.some(([m, n]) => m === "showing" && n > 0)) throw new Error(`text tracks in PiP: ${JSON.stringify(t)}`);
  await fire("leavepictureinpicture");
  await p.waitForSelector(".tk-pl-cap", { timeout: 2000 });
  const after = await p.evaluate(() => [...document.querySelector(".tk-pl video").textTracks].map((x) => x.mode));
  if (after.includes("showing")) throw new Error(`a native track still shows after PiP: ${after}`);
});

await step("progress is saved on pause, and past half of a short video it counts as watched", async () => {
  await at(p, 11);
  const saved = p.waitForResponse((r) => r.url().endsWith(`/videos/${video}/progress`) && r.request().method() === "POST", { timeout: 4000 });
  await p.keyboard.press("k");
  await p.waitForTimeout(300);
  await p.keyboard.press("k");
  const r = await saved;
  const body = JSON.parse(r.request().postData());
  if (body.position_s < 10.9) throw new Error(`saved ${body.position_s}`);
  if (!(await r.json()).watched) throw new Error("not counted as watched at 11 of 19 s");
  await until(p, () => document.querySelector(".tk-watch-actions .tk-btn.on")?.textContent.includes("Watched"), null, "the Watched button");
});

await step("transcript: lines from the subtitles, a click seeks", async () => {
  await p.click('.tk-watch-tabs button:has-text("Transcript")');
  await p.waitForSelector(".tk-transcript li", { timeout: 3000 });
  await p.click(".tk-transcript li:nth-child(3) button");
  near(await t(p), 7.974, 0.3, "third line");
  await p.click(".tk-transcript li:nth-child(2) button");
  await until(p, () => document.querySelector(".tk-pl video").currentTime >= 5.99, null, "the second line starts inside the sponsor: skipped to its end (6 s)");
});

await step("comments: threads drawn, no request to Google", async () => {
  const google = [];
  p.on("request", (r) => /ggpht|googleusercontent|ytimg/.test(r.url()) && google.push(r.url()));
  await p.click('.tk-watch-tabs button:has-text("Comments")');
  await p.waitForSelector(".tk-comment", { timeout: 4000 });
  // The test video's 1000 comments are 2 threads and their replies (some answer a reply): all must be reachable.
  const threads = await p.$$eval(".tk-comments > .tk-comment", (e) => e.length);
  for (const b of await p.$$(".tk-replies > .tk-link")) await b.click();
  const all = await p.$$eval(".tk-comment", (e) => e.length);
  const said = Number((await p.textContent(".tk-comments-h b")).replace(/[^0-9]/g, ""));
  if (threads < 1 || all !== said) throw new Error(`${threads} threads, ${all} comments drawn, the header says ${said}`);
  if (google.length) throw new Error(`asked Google: ${google[0]}`);
  await p.screenshot({ path: `${out}/player-comments-1440.png`, fullPage: true });
});

await step("theater mode with t, the settings menu, the key list", async () => {
  await p.keyboard.press("t");
  await p.waitForSelector(".tk-watch.theater", { timeout: 1000 });
  await p.locator(".tk-pl").hover();
  await p.click('.tk-pl-btn[aria-label="Settings"]');
  await p.waitForSelector(".tk-pl-menu", { timeout: 1000 });
  await p.screenshot({ path: `${out}/player-theater-menu-1440.png` });
  await p.keyboard.press("Escape");
  await p.keyboard.press("?");
  await p.waitForSelector(".tk-pl-help", { timeout: 1000 });
  await p.screenshot({ path: `${out}/player-keys-1440.png` });
  await p.keyboard.press("Escape");
  await p.keyboard.press("t");
});

await step("a file the browser cannot play: a message and the download, not a grey box", async () => {
  await p.route(new RegExp(`/media/${video}$`), (r) => r.fulfill({ status: 200, contentType: "video/x-matroska", body: "not a video at all" }));
  await p.goto(base + `watch/${video}`);
  await p.waitForSelector(".tk-pl-error", { timeout: 5000 });
  const href = await p.getAttribute(".tk-pl-error a", "href");
  if (href !== `/media/${video}`) throw new Error(`download link ${href}`);
  await p.unroute(new RegExp(`/media/${video}$`));
});
await p.context().close();

// ---------- phone, touch
const m = await page(390, 844, { hasTouch: true, isMobile: true, deviceScaleFactor: 2 });
await step("phone: double-tap the right side for +10 s, the left for −10 s", async () => {
  await m.goto(base + `watch/${video}`);
  await m.waitForSelector(".tk-pl video");
  await until(m, () => document.querySelector(".tk-pl video").readyState >= 1, null, "metadata");
  await at(m, 1);
  const box = await m.locator(".tk-pl").boundingBox();
  const y = box.y + box.height * 0.4;
  await m.touchscreen.tap(box.x + box.width * 0.85, y);
  await m.waitForTimeout(80);
  await m.touchscreen.tap(box.x + box.width * 0.85, y);
  near(await t(m), 11, 0.3, "double-tap right");
  await v(m, (x) => x.pause()); // the first tap started playback; pause so the next check is exact
  await m.waitForTimeout(400);
  await m.touchscreen.tap(box.x + box.width * 0.15, y);
  await m.waitForTimeout(80);
  await m.touchscreen.tap(box.x + box.width * 0.15, y);
  near(await t(m), 1, 0.3, "double-tap left");
  await m.screenshot({ path: `${out}/player-390.png`, fullPage: true });
});
await m.context().close();

await b.close();
if (problems.length) {
  console.error(`\n${problems.length} problems:\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
console.log("\nplayer ok; screenshots in", out);
