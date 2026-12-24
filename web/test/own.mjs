// Your own videos in a real browser, against the real binary: two untidy folders are chosen, sent over a bad connection,
// interrupted and gone on with, then changed. Needs ffmpeg. The videos stay in that library: use a throw-away one.
// Usage: node test/own.mjs <base url> <name> <password> [folder for pictures]
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [address, name, password, shots] = process.argv.slice(2);
if (!password) {
  console.error("usage: node test/own.mjs <base url> <name> <password> [folder for pictures]");
  process.exit(2);
}
const base = address.replace(/\/*$/, "/");
if (shots) mkdirSync(shots, { recursive: true });

// ---- the files
const tmp = mkdtempSync(join(tmpdir(), "tubekeep-own-"));
process.on("exit", () => rmSync(tmp, { recursive: true, force: true }));
const [rosa, keep] = [join(tmp, "Rosa Delgado"), join(tmp, "The Old Keep")];
mkdirSync(rosa);
mkdirSync(keep);
const ff = (...a) => execFileSync("ffmpeg", ["-nostdin", "-v", "error", ...a]);
function clip(to, hue, megabytes) {
  ff("-f", "lavfi", "-i", `mandelbrot=s=640x360:r=10:start_scale=${1 + hue / 100},hue=h=${hue}`, "-f", "lavfi", "-i", "sine", "-t", "4", "-c:v", "mpeg4", "-q:v", "4", "-c:a", "aac", to);
  // An MP4 box players skip: many pieces from a small clip.
  const free = Buffer.alloc(megabytes << 20);
  free.writeUInt32BE(free.length);
  free.write("free", 4);
  appendFileSync(to, free);
}
clip(join(rosa, "The lake at dawn [40318275].mp4"), 0, 20);
clip(join(rosa, "Crossing the pass 2024-05-03 [40296113] 1080p.mp4"), 60, 20);
writeFileSync(join(rosa, "The lake at dawn [40318275].es.srt"), "1\n00:00:00,000 --> 00:00:02,000\nhola\n");
writeFileSync(join(rosa, "notes.docx"), "x");
clip(join(keep, "The Old Keep - Ch. 3 - The Long Stair -S2 - Tales at the Table 1ª.mp4"), 120, 20);
clip(join(keep, "The Old Keep - Ch.. 4 - Night Watch - FINAL- S2 - Tales at the Table 1ª.mp4"), 200, 20);
ff("-f", "lavfi", "-i", "mandelbrot=s=300x300", "-frames:v", "1", join(keep, "fondo.jpg"));

// ---- the browser
const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox"] });
let failed = 0;
const errors = [];
const check = (label, ok, got = "") => {
  if (!ok) failed++;
  console.log(ok ? "ok  " : "FAIL", label, ok ? "" : JSON.stringify(got));
};
let state;
async function open(width, extra = {}) {
  const ctx = await b.newContext({ viewport: { width, height: width < 500 ? 844 : 900 }, storageState: state, ...extra });
  const p = await ctx.newPage();
  p.setDefaultTimeout(20000);
  p.on("pageerror", (e) => errors.push(e.message));
  return p;
}
const wide = await open(1440);
await wide.goto(base);
await wide.fill('input[autocomplete="username"]', name);
await wide.fill('input[type="password"]', password);
await wide.click("button.primary");
await wide.waitForSelector(".tk-app");
state = await wide.context().storageState();
const phone = await open(390, { hasTouch: true, isMobile: true, deviceScaleFactor: 2 });
const shot = async (p, file) => {
  if (!shots) return;
  await p.waitForTimeout(500);
  await p.screenshot({ path: join(shots, `${file}-${p === phone ? 390 : 1440}.png`) });
};
const fits = (p) => p.evaluate(() => document.querySelector(".tk-main").scrollWidth <= document.querySelector(".tk-main").clientWidth + 1);
const PIECES = "**/api/v1/own/uploads/*/*?offset=*";
const upload = (p, channel) => p.getByTestId("upload").filter({ hasText: `for ${channel}` });

await wide.goto(base + "downloads#add");
await shot(wide, "1-downloads");
await wide.getByRole("link", { name: "Add your own videos" }).click();
await wide.waitForURL("**/add");
await wide.waitForSelector(".tk-drop");
await shot(wide, "2-empty");

for (const [p, dir, titles] of [
  [wide, rosa, ["Crossing the pass", "The lake at dawn"]],
  [phone, keep, null],
]) {
  await p.goto(base + "add");
  await p.locator('input[aria-label="A folder"]').setInputFiles(dir);
  const g = p.getByTestId("group");
  await g.waitFor();
  const got = await g.locator(".title").evaluateAll((l) => l.map((i) => i.value));
  check("a title for each video", got.length === 2 && got.every((t) => !/\[|\]|\.mp4|1080p/.test(t)), got);
  if (titles) check("the titles are tidy", titles.every((t) => got.includes(t)), got);
  check("the channel is the folder's name", (await g.locator("input[list]").inputValue()) === dir.slice(tmp.length + 1));
  if (titles) await g.getByText("not used").click();
  await shot(p, "3-form");
  check("nothing is wider than the page", await fits(p));
}

// Over a bad connection: a proxy that takes small pieces only, a lost piece, an answer that never comes back.
const trouble = [(r) => r.fulfill({ status: 413, body: "too large" }), (r) => r.abort(), async (r) => { await r.fetch(); await r.abort(); }];
let pieces = 0;
await wide.route(PIECES, async (r) => {
  pieces++;
  const t = pieces > 1 && trouble.shift();
  if (t) return t(r);
  await new Promise((ok) => setTimeout(ok, 250));
  await r.continue();
});
await wide.getByTestId("group").locator(".title").last().fill("The lake, very early");
await wide.getByRole("button", { name: /^Add 2 videos/ }).click();
await upload(wide, "Rosa Delgado").getByText("Uploading").waitFor();
await wide.waitForTimeout(6000);
await shot(wide, "4-uploading");
await upload(wide, "Rosa Delgado").getByText("Done", { exact: true }).waitFor({ timeout: 90000 });
check("every trouble was met", !trouble.length, pieces);
await shot(wide, "5-done");

// The page goes away in the middle; choosing the same folder again goes on.
await phone.route(PIECES, async (r) => {
  await new Promise((ok) => setTimeout(ok, 700));
  await r.continue().catch(() => {});
});
await phone.getByRole("button", { name: /^Add 2 videos/ }).click();
await upload(phone, "The Old Keep").getByText("Uploading").waitFor();
await phone.waitForTimeout(3500);
await shot(phone, "4-uploading");
phone.on("dialog", (d) => d.accept());
await phone.goto(base + "add", { waitUntil: "commit" });
const half = upload(phone, "The Old Keep");
await half.getByText("Stopped", { exact: true }).waitFor();
await shot(phone, "5-stopped");
const chooser = phone.waitForEvent("filechooser");
await half.getByRole("button", { name: "Choose the folder" }).click();
await (await chooser).setFiles(keep);
await half.getByText("Done", { exact: true }).waitFor({ timeout: 90000 });
await shot(phone, "6-done");

// The same folder again: noticed.
await phone.locator('input[aria-label="A folder"]').setInputFiles(keep);
await phone.unroute(PIECES);
await phone.getByTestId("group").getByText("Adds to your channel").waitFor();
await phone.getByRole("button", { name: /^Add 2 videos/ }).click();
await phone.getByText("was already in the library").first().waitFor({ timeout: 60000 });

// Watch and change one.
await upload(wide, "Rosa Delgado").getByRole("link", { name: "The lake, very early" }).click();
await wide.waitForSelector("video");
await wide.waitForFunction(() => document.querySelector("video").readyState > 0);
await shot(wide, "7-watch");
await wide.getByRole("button", { name: "More", exact: true }).first().click();
check("nothing of YouTube in the menu", !(await wide.locator("[popover], .tk-menu").allInnerTexts()).join().includes("YouTube"));
await wide.getByText("Edit details").click();
await wide.waitForSelector(".tk-edit form");
await shot(wide, "8-edit");
await wide.getByLabel("Title").fill("The lake at first light");
await wide.getByLabel("Description").fill("Cold.");
await wide.getByLabel("Date").fill("2023-02-01");
await wide.locator('input[aria-label="Picture"]').setInputFiles(join(keep, "fondo.jpg"));
await wide.locator(".tk-edit").getByRole("button", { name: "Save" }).click();
await wide.waitForSelector(".tk-edit", { state: "detached" });
await wide.getByRole("heading", { name: "The lake at first light" }).waitFor();
await shot(wide, "9-edited");

await phone.goto(base + "channels");
await phone.locator(".tk-content").getByText("The Old Keep").first().click();
await phone.waitForSelector(".tk-channel-head");
await phone.waitForTimeout(800);
check("nothing of YouTube on the channel's page", !/YouTube|Subscribe/.test(await phone.locator(".tk-channel-head").innerText()));
await shot(phone, "7-channel");
await phone.getByRole("button", { name: "Edit", exact: true }).click();
await phone.waitForSelector(".tk-edit form");
await phone.getByLabel("Name").fill("The Old Keep, season 2");
await phone.locator(".tk-edit").getByRole("button", { name: "Save" }).click();
await phone.getByRole("heading", { name: "The Old Keep, season 2" }).waitFor();
await phone.locator(".tk-content a[href^='/watch/own-']").first().click();
await phone.waitForSelector("video");
await phone.getByRole("button", { name: "More", exact: true }).first().click();
await phone.getByText("Edit details").click();
await phone.waitForSelector(".tk-edit form");
await shot(phone, "8-edit");

check("no errors on the pages", !errors.length, errors);
await b.close();
console.log(failed ? `${failed} FAILED` : "all good");
process.exit(failed ? 1 : 0);
