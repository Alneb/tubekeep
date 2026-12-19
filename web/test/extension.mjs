// The browser extension, loaded into a real Chromium against the real binary (as smoke.mjs). Checks the sign-in
// flow (a send while signed out opens tubekeep, is parked, and goes out by itself after signing in), the popup's
// status, and the bar on a YouTube video page (YouTube's page is faked: the test never contacts Google).
// Needs a full Chromium (the headless shell cannot load extensions): CHROMIUM=/path, default the system one.
// Usage: [KEEP=1] node test/extension.mjs <base url> <name> <password> <video id>
import { chromium } from "playwright-core";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [base, name, password, video] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/extension.mjs <base url> <name> <password> <video id>");
  process.exit(2);
}
const server = base.replace(/\/+$/, "");
const work = mkdtempSync(join(tmpdir(), "tk-ext-"));
// A copy whose manifest already holds the permission for the test server: a headless browser cannot click
// "Allow" on the prompt the options page asks for.
const ext = join(work, "extension");
cpSync(new URL("../../extension", import.meta.url).pathname, ext, { recursive: true });
const manifest = JSON.parse(readFileSync(join(ext, "manifest.json"), "utf8"));
manifest.host_permissions = [`${new URL(server).protocol}//${new URL(server).hostname}/*`];
writeFileSync(join(ext, "manifest.json"), JSON.stringify(manifest));

const problems = [];
async function step(label, fn) {
  try {
    await fn();
    console.log("ok  ", label);
  } catch (e) {
    problems.push(`${label}: ${e.message.split("\n")[0]}`);
    console.log("FAIL", label);
  }
}

const ctx = await chromium.launchPersistentContext(join(work, "profile"), {
  executablePath: process.env.CHROMIUM || "/usr/bin/chromium-browser",
  headless: false,
  args: ["--headless=new", "--no-sandbox", `--disable-extensions-except=${ext}`, `--load-extension=${ext}`],
});
// YouTube, faked: any youtube.com page is a blank page, so the content script runs without the network.
await ctx.route("https://www.youtube.com/**", (r) => r.fulfill({ contentType: "text/html", body: "<!doctype html><title>Me at the zoo - YouTube</title><h1>fake YouTube</h1>" }));
const sw = ctx.serviceWorkers()[0] ?? (await ctx.waitForEvent("serviceworker"));
const id = new URL(sw.url()).host;
const popupUrl = `chrome-extension://${id}/popup.html?url=${encodeURIComponent(`https://youtu.be/${video}`)}`;
const badge = () => sw.evaluate(() => chrome.action.getBadgeText({}));

await step("options: the address is saved and checked (signed out: asks to sign in)", async () => {
  const p = await ctx.newPage();
  await p.goto(`chrome-extension://${id}/options.html`);
  await p.fill("#server", `${server}/`);
  await p.click("button.primary");
  await p.waitForFunction(() => /Sign in to tubekeep/.test(document.getElementById("said").textContent), null, { timeout: 5000 });
  const saved = await sw.evaluate(() => chrome.storage.local.get("server"));
  if (saved.server !== server) throw new Error(`saved ${saved.server}`);
  await p.close();
});

let signinTab;
await step("signed out: the popup offers sign-in; a send is parked and tubekeep opens", async () => {
  const p = await ctx.newPage();
  await p.goto(popupUrl);
  await p.waitForSelector("#signin:not([hidden])", { timeout: 5000 });
  const opened = ctx.waitForEvent("page", { timeout: 5000 });
  await p.click('#video button[data-keep="archive"]');
  await p.waitForFunction(() => /Sign in to tubekeep in the new tab/.test(document.getElementById("said").textContent), null, { timeout: 5000 });
  signinTab = await opened;
  await signinTab.waitForURL(`${server}/**`, { timeout: 5000 });
  const parked = await sw.evaluate(() => chrome.storage.session.get("parked"));
  if (parked.parked?.length !== 1) throw new Error("nothing parked");
  await p.close();
});

await step("after signing in on tubekeep's own form, the parked send goes out by itself", async () => {
  await signinTab.waitForSelector(".tk-login form", { timeout: 5000 });
  await signinTab.fill('input[autocomplete="username"]', name);
  await signinTab.fill('input[type="password"]', password);
  await signinTab.click("button.primary");
  await signinTab.waitForSelector(".tk-app", { timeout: 5000 });
  const t0 = Date.now();
  while ((await sw.evaluate(() => chrome.storage.session.get("parked"))).parked?.length) {
    if (Date.now() - t0 > 10000) throw new Error("still parked after 10 s");
    await new Promise((r) => setTimeout(r, 300));
  }
  if ((await badge()) !== "✓") throw new Error(`badge ${await badge()}`);
});

await step("signed in: the popup shows the runner and the queue; a send answers at once", async () => {
  const p = await ctx.newPage();
  await p.goto(popupUrl);
  await p.waitForSelector("#status:not([hidden])", { timeout: 5000 });
  await p.click('#video button[data-keep="watch-later"]');
  await p.waitForFunction(() => /^Already in the library\./.test(document.getElementById("said").textContent), null, { timeout: 5000 });
  await p.screenshot({ path: join(work, "popup.png") });
  await p.close();
});

await step("the bar on a YouTube video page sends the page's video", async () => {
  const p = await ctx.newPage();
  await p.goto(`https://www.youtube.com/watch?v=${video}`);
  const bar = p.locator("#tubekeep-bar button[data-keep=archive]");
  await bar.waitFor({ timeout: 5000 });
  await bar.click();
  await p.waitForFunction(() => document.getElementById("tubekeep-bar")?.shadowRoot.querySelector(".note")?.textContent === "Already in the library.", null, { timeout: 5000 });
  await p.goto("https://www.youtube.com/feed/subscriptions");
  await p.waitForTimeout(1500);
  if (await p.locator("#tubekeep-bar").count()) throw new Error("the bar shows on a page that is not a video");
  await p.close();
});

await ctx.close();
if (problems.length) {
  console.error(`\n${problems.length} problems (profile and screenshot kept in ${work}):\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
if (process.env.KEEP) console.log(`profile and popup screenshot kept in ${work}`);
else rmSync(work, { recursive: true, force: true });
console.log("\nthe extension works against", server);
