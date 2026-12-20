// The browser extension, loaded into a real Chromium against the real binary (as smoke.mjs). Checks the sign-in
// flow (a send while signed out opens tubekeep, is parked, and goes out by itself after signing in), the popup's
// status, and the buttons on YouTube's video, channel and playlist pages and thumbnails (YouTube's pages are faked
// with its markup: the test never contacts Google).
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
// The pages carry the markup the content script looks for (YouTube's element names and ids, as of 2026-12).
const FAKE_CSS = "<style>.lockup{display:flex;gap:12px;margin:12px}h3{margin:0;font-size:16px}ytd-watch-metadata,#owner,ytd-compact-video-renderer,yt-flexible-actions-view-model,.yt-page-header-view-model__page-header-flexible-actions{display:flex;align-items:center;gap:8px;margin:12px}img{display:block;width:168px;height:94px;background:#555}</style>";
function fakeYouTube(url) {
  const u = new URL(url);
  if (u.pathname === "/watch")
    return `<title>Me at the zoo - YouTube</title>${FAKE_CSS}<ytd-watch-metadata><div id="owner"><a href="/@jawed">jawed</a><button>Subscribe</button></div></ytd-watch-metadata>
      <ytd-compact-video-renderer><a id="thumbnail" href="/watch?v=${video}"><img alt=""></a><a href="/watch?v=${video}">Me at the zoo</a></ytd-compact-video-renderer>
      <yt-lockup-view-model class="lockup"><a class="ytLockupViewModelContentImage" href="/watch?v=${video}"><yt-thumbnail-view-model><img alt=""></yt-thumbnail-view-model></a>
        <div class="ytLockupViewModelMetadata"><div class="ytLockupMetadataViewModelTextContainer"><h3><a href="/watch?v=${video}">Me at the zoo</a></h3>
        <div class="meta">jawed<br>12M views · 21 years ago</div></div></div></yt-lockup-view-model>`;
  if (u.pathname === "/playlist")
    return `<title>A playlist - YouTube</title>${FAKE_CSS}<div class="yt-page-header-view-model__page-header-flexible-actions"><button>Save</button></div>`;
  if (u.pathname.startsWith("/@")) return `<title>jawed - YouTube</title>${FAKE_CSS}<yt-flexible-actions-view-model><button>Subscribe</button></yt-flexible-actions-view-model>`;
  return "<title>YouTube</title><h1>fake YouTube</h1>";
}
await ctx.route("https://www.youtube.com/**", (r) => r.fulfill({ contentType: "text/html", body: `<!doctype html>${fakeYouTube(r.request().url())}` }));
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

await step("on a YouTube video page: the pill beside Subscribe links the kept video; cards get the buttons (in a lockup's text)", async () => {
  const p = await ctx.newPage();
  await p.goto(`https://www.youtube.com/watch?v=${video}`);
  await p.waitForFunction(() => document.querySelector("#owner .tk-x-pill .tk-x-dl")?.dataset.state === "kept", null, { timeout: 10000 });
  const href = await p.getAttribute("#owner .tk-x-pill a.tk-x-dl", "href");
  if (href !== `${server}/watch/${video}`) throw new Error(`the kept video links to ${href}`);
  await p.waitForFunction(() => /^Subscribe/.test(document.querySelector("#owner .tk-x-pill button")?.textContent), null, { timeout: 10000 });
  await p.screenshot({ path: join(work, "watch.png") });
  await p.hover("ytd-compact-video-renderer img");
  await p.waitForFunction(() => document.querySelector(".tk-x-float.on button")?.dataset.state === "kept", null, { timeout: 10000 });
  await p.screenshot({ path: join(work, "hover.png") });
  // YouTube's current card: the buttons go into its text (title, channel, views), where the hover preview, which
  // plays over the thumbnail, cannot cover them.
  await p.mouse.move(0, 0);
  await p.hover("yt-lockup-view-model img");
  await p.waitForFunction(() => document.querySelector(".ytLockupMetadataViewModelTextContainer > .tk-x-float.inline.on button")?.dataset.state === "kept", null, { timeout: 10000 });
  await p.screenshot({ path: join(work, "hover-lockup.png") });
  // A click shows what it did. The popup's step put this video on Watch later, and the button says so (a tick, the
  // colour); a click takes it off (a note), another puts it back (a note, and the server has it).
  const laterBtn = ".ytLockupMetadataViewModelTextContainer > .tk-x-float.inline.on button:nth-child(2)";
  const on = (want) => p.waitForFunction(([sel, w]) => document.querySelector(sel)?.classList.contains("tk-x-on") === w, [laterBtn, want], { timeout: 5000 });
  const tip = (re) => p.waitForFunction((src) => new RegExp(src).test(document.querySelector(".tk-x-tip:not([hidden])")?.textContent), re, { timeout: 5000 });
  await on(true);
  await p.click(laterBtn);
  await on(false);
  await tip("Taken off");
  await p.click(laterBtn);
  await on(true);
  await tip("Watch later list");
  const listed = await sw.evaluate(async ([srv, v]) => (await (await fetch(`${srv}/api/v1/videos/${v}`, { credentials: "include" })).json()).later, [server, video]);
  if (listed !== true) throw new Error(`the server's Watch later: ${listed}`);
  await p.screenshot({ path: join(work, "later-on.png") });
  await p.close();
});

await step("on a channel's and a playlist's page: Subscribe and Download all", async () => {
  for (const path of ["/@jawed", "/playlist?list=PLtestplaylist0001"]) {
    const p = await ctx.newPage();
    await p.goto(`https://www.youtube.com${path}`);
    await p.waitForFunction(() => /^Subscribe/.test(document.querySelector(".tk-x-pill button")?.textContent), null, { timeout: 10000 });
    if (!(await p.locator(".tk-x-pill button.tk-x-all").count())) throw new Error(`no Download all on ${path}`);
    await p.screenshot({ path: join(work, `page-${path.length}.png`) });
    await p.close();
  }
});

await ctx.close();
if (problems.length) {
  console.error(`\n${problems.length} problems (profile and screenshot kept in ${work}):\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
if (process.env.KEEP) console.log(`profile and popup screenshot kept in ${work}`);
else rmSync(work, { recursive: true, force: true });
console.log("\nthe extension works against", server);
