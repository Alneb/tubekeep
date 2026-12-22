// The player in a real browser, against the real binary: keys, SponsorBlock (skip + undo, mute, ask, the
// highlight), captions (and in picture-in-picture), progress saved and auto-watched, transcript, comments, theater, the menu
// (rows, keyboard, focus, never cut off), the message shown when the browser cannot play a file, the touch controls on a
// phone (a tap never plays or pauses, sizes, skips, seek bar, sheet, sideways, full screen), and a laptop with both.
//
// The library's test video ("Me at the zoo", 19 s) has chapters and a heatmap but no SponsorBlock segments, so
// the test adds four to the video's JSON on the way to the page (only that one response is rewritten).
// Usage: node test/player.mjs <base url> <name> <password> <video id> [out dir]
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { mkdirSync } from "node:fs";

const [address, name, password, video, out = "shots"] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/player.mjs <base url> <name> <password> <video id> [out dir]");
  process.exit(2);
}
const base = address.replace(/\/*$/, "/");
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
  await p.waitForSelector(".tk-app", { timeout: 30000 });
  // Start from "never watched", whatever an earlier run left in the library.
  const r = await p.request.put(`${base}api/v1/videos/${video}/watched`, { data: { watched: false } });
  if (!r.ok()) throw new Error(`resetting the watched state: HTTP ${r.status()}`);
  return p;
}

async function step(label, fn) {
  if (process.env.ONLY && !label.includes(process.env.ONLY)) return; // ONLY="a double tap": just those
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
    const state = await p.evaluate(() => {
      const [pl, x] = [document.querySelector(".tk-pl"), document.querySelector(".tk-pl video")];
      return pl && `${pl.className}, ${x?.paused ? "paused" : "playing"} at ${x?.currentTime.toFixed(1)}`;
    });
    throw new Error(`timed out waiting for ${what} (${state})`);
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
  // The steps above paused past the middle, which counted already: begin again from "never watched".
  await p.request.put(`${base}api/v1/videos/${video}/watched`, { data: { watched: false } });
  await p.goto(base + `watch/${video}`);
  await until(p, () => document.querySelector(".tk-pl video")?.readyState >= 1, null, "metadata");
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
  await p.click('.tk-watch-actions button:has-text("Transcript")');
  await p.waitForSelector(".tk-transcript li", { timeout: 3000 });
  await p.click(".tk-transcript li:nth-child(3) button");
  near(await t(p), 7.974, 0.3, "third line");
  await p.click(".tk-transcript li:nth-child(2) button");
  await until(p, () => document.querySelector(".tk-pl video").currentTime >= 5.99, null, "the second line starts inside the sponsor: skipped to its end (6 s)");
});

await step("comments: threads drawn, no request to Google", async () => {
  const google = [];
  p.on("request", (r) => /ggpht|googleusercontent|ytimg/.test(r.url()) && google.push(r.url()));
  await p.waitForSelector(".tk-comment", { timeout: 4000 });
  // The test video's 1000 comments are 2 threads and their replies (some answer a reply): all must be reachable.
  const threads = await p.$$eval(".tk-comments > .tk-comment", (e) => e.length);
  for (const b of await p.$$(".tk-replies > .tk-link")) await b.click();
  const all = await p.$$eval(".tk-comment", (e) => e.length);
  const said = Number((await p.textContent(".tk-comments-h h2")).replace(/[^0-9]/g, ""));
  if (threads < 1 || all !== said) throw new Error(`${threads} threads, ${all} comments drawn, the header says ${said}`);
  if (google.length) throw new Error(`asked Google: ${google[0]}`);
  await p.locator(".tk-comments-h").scrollIntoViewIfNeeded();
  await p.screenshot({ path: `${out}/player-comments-1440.png` });
  await p.click(".tk-comments-h .sort");
  await p.click('.tk-menu-row:has-text("Newest first")');
  await p.waitForSelector('.tk-comments-h .sort:has-text("Newest first")', { timeout: 1000 });
  await p.evaluate(() => document.querySelector(".tk-main").scrollTo(0, 0));
});

await step("theater mode with t, the settings menu, the key list", async () => {
  await p.keyboard.press("t");
  await p.waitForSelector(".tk-watch.theater", { timeout: 1000 });
  await p.locator(".tk-pl").hover();
  await p.click('.tk-pl-btn[aria-label="Settings"]');
  await p.waitForSelector(".tk-menu", { timeout: 1000 });
  await p.screenshot({ path: `${out}/player-theater-menu-1440.png` });
  await p.keyboard.press("Escape");
  await p.waitForSelector(".tk-menu", { state: "detached", timeout: 1000 });
  await p.keyboard.press("?");
  await p.waitForSelector('.tk-menu[aria-label="Keyboard shortcuts"]', { timeout: 1000 });
  await p.screenshot({ path: `${out}/player-keys-1440.png` });
  await p.keyboard.press("Escape");
  await p.keyboard.press("t");
});

const paused = (p) => v(p, (x) => x.paused);
const inside = async (p, what) => {
  const r = await p.$eval(".tk-menu", (e) => (({ left, top, right, bottom, height }) => ({ left, top, right, bottom, height, w: innerWidth, h: innerHeight }))(e.getBoundingClientRect()));
  if (r.left < 0 || r.top < 0 || r.right > r.w || r.bottom > r.h || r.height < 120) throw new Error(`${what}: the menu is cut off or tiny: ${JSON.stringify(r)}`);
};
const focused = (p) => p.evaluate(() => document.activeElement.getAttribute("aria-label") ?? document.activeElement.textContent.trim());
await step("menu: the current values in rows, pages by keyboard, Esc and a click outside close it, the focus returns", async () => {
  await p.locator(".tk-pl").hover();
  await p.click('.tk-pl-btn[aria-label="Settings"]');
  await p.waitForSelector(".tk-menu");
  await inside(p, "settings");
  const speed = await p.textContent('.tk-menu-row:has-text("Speed") .v');
  if (speed !== "Normal") throw new Error(`the speed row says ${speed}`);
  const rights = await p.$$eval(".tk-menu-row[data-to] > svg:last-child", (e) => [...new Set(e.map((x) => Math.round(x.getBoundingClientRect().right)))].length);
  if (rights !== 1) throw new Error("the arrows are not in one column");
  await p.locator('.tk-menu-row:has-text("Speed")').focus();
  await p.keyboard.press("ArrowRight");
  await p.waitForSelector('.tk-menu[aria-label="Speed"]', { timeout: 1000 });
  if ((await focused(p)) !== "Normal") throw new Error(`the focus is on ${await focused(p)}, not on the current speed`);
  const at0 = await t(p);
  await p.keyboard.press("ArrowDown");
  await p.keyboard.press("Enter");
  near(await v(p, (x) => x.playbackRate), 1.25, 0.001, "rate chosen with the keyboard");
  near(await t(p), at0, 0.05, "the arrows stayed in the menu");
  await p.waitForSelector('.tk-menu-row:has-text("Speed") >> text=1.25×', { timeout: 1000 });
  await p.keyboard.press("Escape");
  await p.waitForSelector(".tk-menu", { state: "detached" });
  await until(p, () => document.activeElement?.getAttribute("aria-label") === "Settings", null, "the focus back on the button after Esc");
  await p.click(".tk-pl-rate");
  await p.waitForSelector('.tk-menu[aria-label="Speed"]');
  await inside(p, "speed");
  await p.click('.tk-menu-row:has-text("Normal")');
  await p.waitForSelector(".tk-menu", { state: "detached" });
  await p.click(".tk-pl-chapter");
  await p.waitForSelector('.tk-menu[aria-label="Chapters"]');
  await inside(p, "chapters");
  const was = await paused(p);
  const pl = await p.locator(".tk-pl").boundingBox();
  await p.mouse.click(pl.x + pl.width * 0.7, pl.y + 60);
  await p.waitForSelector(".tk-menu", { state: "detached" });
  if ((await paused(p)) !== was) throw new Error("the click that closed the menu also played or paused");
  await until(p, () => document.activeElement?.matches(".tk-pl-chapter"), null, "the focus back on the button after a click outside");
  await p.keyboard.press(" ");
  if ((await paused(p)) === was || (await p.$(".tk-menu"))) throw new Error("Space after a click on a button did not play or pause");
  await p.keyboard.press("k");
});

await step("menu: whole in a small window and in full screen", async () => {
  await p.setViewportSize({ width: 900, height: 480 });
  await p.locator(".tk-pl").hover();
  for (const sel of ['.tk-pl-btn[aria-label="Settings"]', ".tk-pl-rate"]) {
    await p.locator(sel).scrollIntoViewIfNeeded();
    await p.click(sel);
    await p.waitForSelector(".tk-menu");
    await inside(p, sel);
    if (sel.includes("Settings")) await p.screenshot({ path: `${out}/player-menu-900.png` });
    await p.keyboard.press("Escape");
    await p.waitForSelector(".tk-menu", { state: "detached" });
  }
  await p.setViewportSize({ width: 1440, height: 900 });
  await p.locator(".tk-pl").hover();
  await p.keyboard.press("f");
  await until(p, () => document.fullscreenElement, null, "full screen");
  await until(p, () => document.querySelector(".tk-pl").getBoundingClientRect().height === innerHeight, null, "the player to fill the screen");
  await p.mouse.move(700, 400);
  await p.mouse.move(720, 420);
  await p.click('.tk-pl-btn[aria-label="Settings"]');
  await p.waitForSelector(".tk-menu");
  await inside(p, "full screen");
  const seen = await p.$eval(".tk-menu", (e) => { const r = e.getBoundingClientRect(); return e.contains(document.elementFromPoint(r.left + 40, r.top + 20)); });
  if (!seen) throw new Error("something lies over the menu in full screen");
  await p.evaluate(() => document.exitFullscreen());
  await until(p, () => !document.fullscreenElement, null, "leaving full screen");
  await p.keyboard.press("Escape");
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

// ---------- phone, touch: real touch events (CDP), with the few pixels a finger always moves
const m = await page(390, 844, { hasTouch: true, isMobile: true, deviceScaleFactor: 2 });
const fingers = async (p) => {
  const cdp = await p.context().newCDPSession(p);
  const touch = (type, x, y) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y, id: 1 }] });
  const tap = async (x, y, drift = 6) => {
    await touch("touchStart", x, y);
    await touch("touchMove", x + drift, y + drift / 2);
    await p.waitForTimeout(40);
    await touch("touchEnd");
  };
  return { touch, tap };
};
const { touch, tap } = await fingers(m);
const place = async (sel, p = m) => {
  const b = await p.locator(sel).boundingBox();
  return { ...b, cx: b.x + b.width / 2, cy: b.y + b.height / 2, right: b.x + b.width, bottom: b.y + b.height };
};
// Nothing left to happen after a tap: the finger is up, no second tap is waited for, and the media events have come.
const settled = () => until(m, () => !window.down && !document.querySelector(".tk-pl").classList.contains("tapping"), null, "the tap to be over").then(() => m.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 30))))));
// Taps in quick succession; done again when a busy machine was too slow for them to count as one gesture.
async function quick(n, x, y, before) {
  for (let i = 0; i < 6; i++) {
    await before?.();
    await m.evaluate(() => (window.ups = []));
    for (let k = 0; k < n; k++) { await tap(x, y); if (k < n - 1) await m.waitForTimeout(40); }
    const ups = await m.evaluate(() => window.ups);
    await settled();
    if (ups.length === n && ups.slice(1).every((t, k) => t - ups[k] < 270)) return;
  }
  throw new Error("the machine is too slow for a double tap");
}
const shown = () => until(m, () => !document.querySelector(".tk-pl").classList.contains("idle"), null, "the controls to show");
const isIdle = () => m.evaluate(() => document.querySelector(".tk-pl").classList.contains("idle"));
const hidden = () => until(m, () => document.querySelector(".tk-pl").classList.contains("idle"), null, "the controls to hide", 7000);
const PLAY = ".tk-tc-play";
const SETTINGS_BTN = '.tk-tc-btn[aria-label="Settings"]';
async function freshPhone(width, height) {
  await m.setViewportSize({ width, height });
  await m.goto(base + `watch/${video}`);
  await until(m, () => document.querySelector(".tk-pl video")?.readyState >= 1, null, "metadata");
  await v(m, (x) => {
    x.loop = true; // the test video is short
    window.seeks = 0;
    window.down = false;
    window.ups = [];
    addEventListener("pointerdown", () => (window.down = true), true);
    addEventListener("pointerup", () => { window.down = false; window.ups.push(performance.now()); }, true);
    window.flips = 0; // every play and pause
    x.addEventListener("seeking", () => window.seeks++);
    for (const e of ["play", "pause"]) x.addEventListener(e, () => window.flips++);
  });
}
const flips = () => m.evaluate(() => window.flips);
async function start() {
  const b = await place(PLAY);
  await tap(b.cx, b.cy, 2);
  await until(m, () => !document.querySelector(".tk-pl video").paused && window.flips === 1 && document.querySelector(".tk-pl").classList.contains("playing"), null, "playing");
}
const SHAPES = [["portrait", 360, 780], ["sideways", 863, 360]];

for (const [name, w, h] of SHAPES) {
  await step(`phone, ${name}: a tap on the picture never plays or pauses, it only shows and hides the controls`, async () => {
    await freshPhone(w, h);
    const pl = await place(".tk-pl");
    const mid = await place(PLAY);
    await tap(pl.x + pl.width * 0.5, mid.y - 2); // Chrome would give this one to the button
    await settled();
    if (await flips()) throw new Error("a tap on the poster started it");
    if (await isIdle()) throw new Error("the play button went away before anything played");
    await start();
    const spots = [[0.5, 0.25], [0.5, 0.42], [0.08, 0.5], [0.92, 0.45], [0.3, 0.3]];
    for (const [fx, fy] of spots) {
      const [x, y] = [pl.x + pl.width * fx, pl.y + pl.height * fy];
      await hidden();
      await settled();
      const n = await flips();
      // Watched from before the tap: on a slow machine they may be hidden again by the time the tap has settled.
      const shown = until(m, () => !document.querySelector(".tk-pl").classList.contains("idle"), null, `the controls after a tap at ${fx},${fy}`);
      await tap(x, y); // hidden: shows (also where the play button is about to be)
      await shown;
      await settled();
      if ((await flips()) !== n) throw new Error(`a tap at ${fx},${fy} with the controls hidden played or paused`);
    }
    // shown: a tap on the free picture hides them
    const n = await flips();
    await tap(pl.x + pl.width * 0.06, mid.cy);
    await settled();
    await until(m, () => document.querySelector(".tk-pl").classList.contains("idle"), null, "a tap with the controls shown to hide them", 1500);
    if ((await flips()) !== n) throw new Error("a tap with the controls shown played or paused");
  });

  await step(`phone, ${name}: taps beside the buttons, and quick double taps in the middle, leave it playing`, async () => {
    await freshPhone(w, h);
    await start();
    const n = await flips();
    const b = await place(PLAY);
    const [l, r] = [await place('.tk-tc-skip[aria-label^="Back"]'), await place('.tk-tc-skip[aria-label^="Forward"]')];
    for (const [x, y] of [[(l.right + b.x) / 2, b.cy], [(b.right + r.x) / 2, b.cy], [b.cx, b.y - 5], [b.cx, b.y - 1], [b.x - 1, b.cy], [b.right + 2, b.cy], [b.cx, b.bottom + 1], [b.x + 2, b.y + 2], [b.right - 2, b.bottom - 2]]) {
      if (await isIdle()) { await tap(b.cx, b.y - 20); await shown(); await settled(); } // the first tap only shows
      await tap(x, y, 1);
      await settled();
      await until(m, () => document.querySelector(".tk-pl").classList.contains("idle"), null, `the tap at ${Math.round(x)},${Math.round(y)} to hide the controls`, 1500);
      if ((await flips()) !== n) throw new Error(`a tap at ${Math.round(x)},${Math.round(y)} beside the buttons played or paused`);
    }
    await quick(2, b.cx, b.cy, hidden);
    if ((await flips()) !== n) throw new Error("a double tap in the middle pressed the button that had just come up");
  });

  await step(`phone, ${name}: only its button plays and pauses; paused, the controls stay`, async () => {
    await freshPhone(w, h);
    await start();
    const b = await place(PLAY);
    await tap(b.cx, b.cy, 2);
    await until(m, () => document.querySelector(".tk-pl video").paused && window.flips > 1, null, "paused");
    await settled();
    if ((await flips()) !== 2) throw new Error(`${await flips()} plays and pauses for two presses`);
    await m.waitForTimeout(4300);
    if (await isIdle()) throw new Error("the controls went away while paused");
    await tap(b.cx, b.cy, 2);
    await until(m, () => !document.querySelector(".tk-pl video").paused, null, "playing again");
    await hidden();
  });

  await step(`phone, ${name}: play is 64 px or more, the rest 48, nothing overlaps or is cut off (a cast device near)`, async () => {
    await m.addInitScript(() => (window.RemotePlayback && (RemotePlayback.prototype.watchAvailability = async (f) => (f(true), 1))));
    await freshPhone(w, h);
    const pl = await place(".tk-pl");
    if (Math.abs(pl.width - w) > 1) throw new Error(`the player is ${pl.width} px wide`);
    if (name === "sideways" && (pl.y > 0.5 || Math.abs(pl.height - h) > 1)) throw new Error(`the player is ${pl.height} px high at ${pl.y}, the screen ${h}`);
    const all = await m.$$eval(".tk-tc-btn, .tk-tc .tk-seek-hit", (e) => e.map((x) => { const r = x.getBoundingClientRect(); return { n: x.getAttribute("aria-label"), l: r.left, r: r.right, t: r.top, b: r.bottom, w: r.width, h: r.height }; }));
    if (all.length < 8) throw new Error(`only ${all.length} controls`);
    for (const c of all) {
      const min = /^(Play|Pause)$/.test(c.n) ? 64 : 48;
      if (c.w < min || c.h < min) throw new Error(`${c.n} is ${c.w}×${c.h}`);
      if (c.l < pl.x || c.r > pl.right || c.t < pl.y || c.b > pl.bottom + 0.5) throw new Error(`${c.n} is cut off`);
      for (const d of all) if (c !== d && c.l < d.r - 0.5 && d.l < c.r - 0.5 && c.t < d.b - 0.5 && d.t < c.b - 0.5) throw new Error(`${c.n} and ${d.n} overlap`);
    }
    const play = all.find((c) => c.n === "Play");
    for (const c of all.filter((c) => /10 seconds/.test(c.n))) if (Math.max(play.l - c.r, c.l - play.r) < 24) throw new Error(`${c.n} is too near the play button`);
    await start();
    await shown();
    await until(m, () => getComputedStyle(document.querySelector(".tk-tc")).opacity === "1", null, "the controls to be drawn");
    await m.screenshot({ path: `${out}/touch-${name}.png` });
  });

  await step(`phone, ${name}: a double tap on a side skips 10 s, a third tap 10 s more, not full screen, still playing`, async () => {
    await freshPhone(w, h);
    await m.evaluate(() => (Element.prototype.requestFullscreen = async () => (window.wentFull = true)));
    const pl = await place(".tk-pl");
    await start();
    // At the skip buttons' height too, where the first tap brings one up under the finger, and low, over the seek bar.
    for (const fy of [0.3, 0.42, 0.88]) {
      const n = await flips();
      let from = 0;
      await quick(2, pl.x + pl.width * 0.8, pl.y + pl.height * fy, async () => { await hidden(); await settled(); await at(m, 0.5); from = Date.now(); });
      near(await t(m), 10.5 + (Date.now() - from) / 2000, 0.3 + (Date.now() - from) / 2000, `double tap right at ${fy}`);
      if ((await flips()) !== n) throw new Error("the double tap played or paused");
    }
    let since = 0;
    await quick(3, pl.x + pl.width * 0.05, pl.y + pl.height * 0.35, async () => { await settled(); await at(m, 18); since = Date.now(); });
    const back = await t(m);
    if (back > (Date.now() - since) / 1000 + 0.3) throw new Error(`three taps left: at ${back.toFixed(2)}, expected 0`);
    if (await m.evaluate(() => window.wentFull)) throw new Error("it went full screen");
  });
}

await step("phone: the skip buttons go 10 s and leave it playing", async () => {
  await freshPhone(360, 780);
  await start();
  const n = await flips();
  const f = await place('.tk-tc-skip[aria-label^="Forward"]');
  // How far one press went, by the seek itself, not the clock.
  await v(m, (x) => { x.currentTime = 0.5; window.jumps = []; let last = 0.5; x.addEventListener("timeupdate", () => { if (!x.seeking) last = x.currentTime; }); x.addEventListener("seeking", () => window.jumps.push(x.currentTime - last)); });
  await until(m, () => window.jumps.length === 1 && !document.querySelector(".tk-pl video").seeking, null, "the start position");
  await tap(f.cx, f.cy, 2);
  await until(m, () => window.jumps.length === 2, null, "the skip forward");
  near(await m.evaluate(() => window.jumps[1]), 10.2, 0.6, "forward");
  const k = await place('.tk-tc-skip[aria-label^="Back"]');
  await until(m, () => !document.querySelector(".tk-pl video").seeking, null, "the seek to end");
  await tap(k.cx, k.cy, 2);
  await until(m, () => window.jumps.length === 3, null, "the skip back");
  near(await m.evaluate(() => window.jumps[2]), -9.8, 0.6, "back");
  await settled();
  if ((await flips()) !== n) throw new Error("it played or paused");
});

await step("phone: dragging the seek bar shows the time large, seeks once where the finger lets go, and keeps the controls", async () => {
  await freshPhone(360, 780);
  await start();
  await m.evaluate(() => (window.seeks = 0));
  const n = await flips();
  const s = await place(".tk-tc .tk-seek-hit");
  await touch("touchStart", s.x + s.width * 0.1, s.cy);
  for (let i = 1; i <= 20; i++) await touch("touchMove", s.x + s.width * (0.1 + i * 0.03), s.cy - i);
  await m.waitForSelector(".tk-seek-tip", { timeout: 1000 });
  await m.waitForTimeout(4200); // longer than the controls stay by themselves
  const tip = await m.$eval(".tk-seek-tip b", (e) => [e.textContent, parseFloat(getComputedStyle(e).fontSize)]);
  if (tip[0] !== "0:13" || tip[1] < 18) throw new Error(`the drag shows ${tip}`);
  if (await isIdle()) throw new Error("the controls went away during the drag");
  await m.screenshot({ path: `${out}/touch-drag.png`, clip: { x: 0, y: 0, width: 360, height: 420 } });
  if (await m.evaluate(() => window.seeks)) throw new Error("it seeks while the finger still drags");
  await touch("touchEnd");
  await until(m, () => window.seeks > 0, null, "the seek");
  near(await t(m), 13.3, 0.8, "70 % of 19 s");
  await until(m, () => !document.querySelector(".tk-pl video").seeking, null, "the seek to end");
  await settled();
  if ((await m.evaluate(() => window.seeks)) !== 1) throw new Error("more than one seek");
  if ((await flips()) !== n) throw new Error("the drag played or paused");
});

await step("phone: one sheet from the bottom, rows of 48 px or more, a tap outside only closes it", async () => {
  await freshPhone(360, 780);
  await start();
  const n = await flips();
  const g = await place(SETTINGS_BTN);
  await tap(g.cx, g.cy, 2);
  await m.waitForSelector(".sheet .tk-menu", { timeout: 2000 });
  await m.waitForTimeout(4300);
  if (await isIdle()) throw new Error("the controls went away under the open sheet");
  const menu = await place(".tk-menu");
  if (Math.abs(menu.bottom - 780) > 1 || menu.y < 0) throw new Error(`the sheet is at ${menu.y}–${menu.bottom}`);
  const rows = async () => { const bad = await m.$$eval(".tk-menu [data-row], .tk-menu-title button", (e) => e.filter((x) => x.getBoundingClientRect().height < 48).map((x) => x.textContent)); if (bad.length) throw new Error(`under 48 px: ${bad}`); };
  await rows();
  for (const w of ["Speed", "Captions", "Chapters", "Quality", "Audio only", "Mute", "Picture in picture", "Cast"]) if (!(await m.isVisible(`.tk-menu-row:has-text("${w}")`))) throw new Error(`no ${w} in the sheet`);
  await m.screenshot({ path: `${out}/touch-sheet.png` });
  const sp = await place('.tk-menu-row:has-text("Speed")');
  await tap(sp.cx, sp.cy, 2);
  await m.waitForSelector('.tk-menu[aria-label="Speed"]', { timeout: 1000 });
  await rows();
  await m.screenshot({ path: `${out}/touch-sheet-speed.png` });
  await tap(180, 40, 2);
  await m.waitForSelector(".tk-menu", { state: "detached", timeout: 2000 });
  if ((await flips()) !== n) throw new Error("opening or closing the sheet played or paused");
});

await step("phone: full screen turns with the video, has its own way back, and taps there do not pause", async () => {
  await freshPhone(863, 360);
  await m.evaluate(() => {
    ScreenOrientation.prototype.lock = async (o) => void (window.locked = o);
    window.unlocked = 0;
    ScreenOrientation.prototype.unlock = () => window.unlocked++;
  });
  await start();
  const f = await place('.tk-tc-btn[aria-label="Full screen"]');
  await tap(f.cx, f.cy, 2);
  await until(m, () => document.fullscreenElement && window.locked, null, "full screen and the orientation");
  if ((await m.evaluate(() => window.locked)) !== "landscape") throw new Error("a wide video did not ask for landscape");
  await until(m, () => { const r = document.querySelector(".tk-pl").getBoundingClientRect(); return r.width === innerWidth && r.height === innerHeight; }, null, "the player to fill the screen");
  await shown();
  await m.screenshot({ path: `${out}/touch-full.png` });
  const n = await flips();
  await hidden();
  await tap(431, 200);
  await shown();
  await settled();
  await tap(431, 80);
  await settled();
  if ((await flips()) !== n) throw new Error("a tap in full screen played or paused");
  if (!(await isIdle())) throw new Error("the second tap did not hide the controls");
  await tap(431, 80);
  await shown();
  await settled();
  const g = await place(SETTINGS_BTN);
  await tap(g.cx, g.cy, 2);
  await m.waitForSelector(".sheet .tk-menu", { timeout: 2000 });
  await m.$eval(".tk-menu", (e) => Promise.all(e.getAnimations().map((a) => a.finished)));
  await m.screenshot({ path: `${out}/touch-full-sheet.png` });
  await tap(431, 10, 2);
  await m.waitForSelector(".tk-menu", { state: "detached" });
  const back = await place('.tk-tc-top .tk-tc-btn[aria-label="Leave full screen"]');
  await tap(back.cx, back.cy, 2);
  await until(m, () => !document.fullscreenElement && window.unlocked > 0, null, "out of full screen, the orientation set free");
});

await step("phone: Back leaves the watch page", async () => {
  await m.setViewportSize({ width: 390, height: 844 });
  await m.goto(base + "library");
  await m.locator(`a[href^="/watch/"]`).first().click();
  await m.waitForSelector(".tk-tc");
  const k = await place('.tk-tc-btn[aria-label="Back"]');
  await tap(k.cx, k.cy, 2);
  await until(m, () => location.pathname === "/library", null, "the library again");
});

await step("phone: a playing video goes on in the strip on other pages, and is where it was on return", async () => {
  await m.goto(base + `watch/${video}`);
  await m.waitForSelector(".tk-tc");
  await until(m, () => document.querySelector(".tk-pl video").readyState >= 1, null, "metadata");
  await m.$eval(".tk-pl video", (e) => ((e.currentTime = 1), e.play()));
  await until(m, () => document.querySelector(".tk-pl video").currentTime > 1.2, null, "playing");
  await m.click(".tk-watch-channel");
  await m.waitForSelector(".tk-channel-head h1");
  const at = await t(m);
  await m.waitForSelector(".tk-strip");
  await until(m, (x) => document.querySelector(".tk-pl video").currentTime > x, at, "still playing on the channel's page");
  await m.click('.tk-strip [aria-label="Pause"]');
  await until(m, () => document.querySelector(".tk-pl video").paused, null, "the strip's button to pause");
  const left = await t(m);
  await m.click(".tk-strip .what");
  await m.waitForSelector(".tk-tc", { state: "visible" });
  near(await t(m), left, 0.3, "the place on return");
  if (await m.$(".tk-strip")) throw new Error("the strip stayed on the watch page");
  await m.$eval(".tk-pl video", (e) => e.play());
  await m.click(".tk-watch-channel");
  await m.click('.tk-strip [aria-label="Close the video"]');
  await until(m, () => !document.querySelector("video"), null, "closed for good");
});

await step("phone: comments and transcript open as sheets under the picture, which stays in view", async () => {
  await m.goto(base + `watch/${video}`);
  for (const [open, inside] of [[".tk-preview", ".tk-under .tk-comment"], ['.tk-watch-actions button:has-text("Transcript")', ".tk-under .tk-transcript li"]]) {
    await m.click(open);
    await m.waitForSelector(inside, { timeout: 5000 });
    const [pl, sheet] = [await place(".tk-pl"), await place(".tk-under")];
    if (sheet.y < pl.y + pl.h - 1) throw new Error(`${open}: the sheet covers the picture`);
    await m.click('.tk-under [aria-label="Close"]');
    await m.waitForSelector(".tk-under", { state: "detached" });
  }
});
await m.context().close();

// ---------- a laptop with a touch screen: the pointer in use decides, at any width
const h = await page(1280, 800, { hasTouch: true });
// Emulated touch makes the finger the main pointer; on such a laptop it is the mouse.
await h.addInitScript(() => { const mm = window.matchMedia.bind(window); window.matchMedia = (q) => (q === "(pointer: coarse)" ? { matches: false, addEventListener() {} } : mm(q)); });
await step("touch laptop: the mouse gets its row, a finger its own controls, and back", async () => {
  await h.goto(base + `watch/${video}`);
  await until(h, () => document.querySelector(".tk-pl video")?.readyState >= 1, null, "metadata");
  const f = await fingers(h);
  if (!(await h.$(".tk-pl-ctl")) || (await h.$(".tk-tc"))) throw new Error("it does not start with the mouse's controls");
  const pl = await place(".tk-pl", h);
  await h.mouse.click(pl.cx, pl.y + 80);
  await until(h, () => !document.querySelector(".tk-pl video").paused, null, "a mouse click on the picture plays");
  await f.tap(pl.cx, pl.y + 80);
  await h.waitForSelector(".tk-tc", { timeout: 1000 });
  await until(h, () => !document.querySelector(".tk-pl").classList.contains("tapping"), null, "the tap to be over");
  if (await paused(h)) throw new Error("a finger on the picture paused");
  await h.screenshot({ path: `${out}/touch-laptop.png` });
  await h.mouse.move(pl.cx + 30, pl.cy);
  await h.mouse.move(pl.cx + 60, pl.cy);
  await h.waitForSelector(".tk-pl-ctl", { timeout: 1000 });
  // A finger on one of the mouse's buttons presses it.
  const b = await place('.tk-pl-btn[aria-label^="Pause"]', h);
  await f.tap(b.cx, b.cy, 1);
  await until(h, () => document.querySelector(".tk-pl video").paused, null, "the button works for a finger");
  await h.waitForSelector(".tk-tc", { timeout: 1500 });
});
await h.context().close();

const narrow = await page(390, 800);
await step("a narrow window with a mouse keeps the mouse's player", async () => {
  await narrow.goto(base + `watch/${video}`);
  await narrow.waitForSelector(".tk-pl-ctl");
  if (await narrow.$(".tk-tc")) throw new Error("touch controls for a mouse");
});
await narrow.context().close();

await b.close();
if (problems.length) {
  console.error(`\n${problems.length} problems:\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
console.log("\nplayer ok; screenshots in", out);
