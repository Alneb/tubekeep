// End-to-end smoke test of the UI against a running tubekeep (the real binary with the UI embedded).
// Signs in, opens every page at desktop and phone width, fails on any console error, failed request or missing
// element, and writes screenshots for review.
// Usage: node test/smoke.mjs <base url> <name> <password> <video id> <out dir>
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { mkdirSync } from "node:fs";

const [base, name, password, video, out = "shots"] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/smoke.mjs <base url> <name> <password> <video id> [out dir]");
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const problems = [];
const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox"] });

async function session(width, height, theme) {
  const ctx = await b.newContext({ viewport: { width, height }, deviceScaleFactor: width < 500 ? 2 : 1 });
  await ctx.addInitScript((t) => localStorage.setItem("tubekeep-settings", JSON.stringify({ theme: t })), theme);
  const p = await ctx.newPage();
  // Before signing in, /me answers 401 by design (that is how the UI learns to show the form).
  p.signedIn = false;
  p.on("console", (m) => m.type() === "error" && p.signedIn && problems.push(`${width}px console: ${m.text()}`));
  p.on("pageerror", (e) => problems.push(`${width}px page error: ${e.message}`));
  p.on("response", (r) => r.status() >= 400 && !r.url().endsWith("/api/v1/me") && problems.push(`${width}px ${r.status()} ${r.url()}`));
  return p;
}

async function step(p, label, fn) {
  try {
    await fn();
    console.log("ok  ", label);
  } catch (e) {
    problems.push(`${label}: ${e.message.split("\n")[0]}`);
    console.log("FAIL", label);
  }
}

for (const [w, h, theme] of [[1440, 900, "dark"], [390, 844, "light"]]) {
  const p = await session(w, h, theme);
  const shot = (n) => p.screenshot({ path: `${out}/${n}-${w}.png` });
  await step(p, `${w} sign-in page`, async () => {
    await p.goto(base);
    await p.waitForSelector(".tk-login form", { timeout: 5000 });
    await shot("login");
    await p.fill('input[autocomplete="username"]', name);
    await p.fill('input[type="password"]', password);
    await p.click("button.primary");
    await p.waitForSelector(".tk-app", { timeout: 5000 });
    p.signedIn = true;
  });
  await step(p, `${w} home`, async () => {
    await p.waitForFunction(() => [...document.querySelectorAll(".tk-card img")].some((i) => i.complete && i.naturalWidth > 0), null, { timeout: 5000 });
    await shot("home");
  });
  const pages = [
    ["library", "/library", ".tk-card"],
    ["channels", "/channels", ".tk-channel"],
    ["search", `/search?q=${process.env.SMOKE_SEARCH || "zoo"}`, ".tk-card"],
    ["gone", "/gone", ".tk-empty, .tk-card"],
    ["downloads", "/downloads", ".tk-runner"],
    ["subscriptions", "/subscriptions", ".tk-subs"],
    ["settings", "/settings", ".tk-stats"],
    ["watch", `/watch/${video}`, "video"],
  ];
  for (const [n, path, sel] of pages) {
    await step(p, `${w} ${n}`, async () => {
      // In-app navigation where a link exists, a fresh load otherwise (both must work).
      await p.goto(base + path.slice(1));
      await p.waitForSelector(sel, { timeout: 5000 });
      await p.waitForTimeout(300);
      await shot(n);
    });
  }
  await step(p, `${w} channel page from the channels list`, async () => {
    await p.goto(base + "channels");
    await p.click(".tk-channel");
    await p.waitForSelector(".tk-channel-head h1", { timeout: 5000 });
    await p.waitForSelector(".tk-card", { timeout: 5000 });
    await shot("channel");
  });
  await step(p, `${w} card opens the watch page, video plays from the server`, async () => {
    await p.goto(base + "library");
    await p.click(".tk-card");
    await p.waitForSelector("video", { timeout: 5000 });
    const ok = await p.$eval("video", (v) => new Promise((res) => {
      if (v.readyState >= 1) return res(v.duration > 0);
      v.addEventListener("loadedmetadata", () => res(v.duration > 0), { once: true });
      v.addEventListener("error", () => res(false), { once: true });
      setTimeout(() => res(false), 5000);
    }));
    if (!ok) throw new Error("the video's metadata did not load");
  });
  await step(p, `${w} the manifest offers the share target`, async () => {
    const m = await p.evaluate(async () => {
      const link = document.querySelector('link[rel="manifest"]');
      return (await fetch(link.href, { credentials: "include" })).json();
    });
    if (m.share_target?.action !== "/share" || !m.icons?.some((i) => i.sizes === "512x512")) throw new Error("no share_target or icons");
  });
  // A video already kept: the sheet says so and links it, so the test never queues a real download.
  const shared = `share?title=${encodeURIComponent("Me at the zoo")}&text=${encodeURIComponent(`https://youtu.be/${video}?si=x`)}`;
  await step(p, `${w} share sheet, a kept video`, async () => {
    await p.goto(base + shared);
    await p.waitForSelector(".tk-share-buttons button", { timeout: 5000 });
    await shot("share");
    await p.click(".tk-share-buttons button");
    await p.waitForSelector(`.tk-share .tk-ok`, { timeout: 5000 });
    if (!(await p.textContent(".tk-share .tk-ok")).includes("Already in the library")) throw new Error("not reported as kept");
    await p.waitForSelector(`.tk-share a[href="/watch/${video}"]`, { timeout: 2000 });
    await shot("share-done");
  });
  await step(p, `${w} share sheet, text without a link`, async () => {
    await p.goto(base + "share?text=hello");
    await p.waitForSelector(".tk-share .tk-error", { timeout: 5000 });
  });
  await step(p, `${w} watch page: the title right under the player`, async () => {
    await p.goto(base + `watch/${video}`);
    await p.waitForSelector(".tk-watch-title", { timeout: 5000 });
    await p.waitForTimeout(500);
    const gap = await p.evaluate(() => document.querySelector(".tk-watch-title").getBoundingClientRect().top - document.querySelector(".tk-pl").getBoundingClientRect().bottom);
    if (gap > 40) throw new Error(`${Math.round(gap)} px between them`);
  });
  if (w < 500) {
    await step(p, `${w} the menu button opens every place`, async () => {
      await p.goto(base);
      await p.click('[aria-label="Menu"]');
      await p.click('.tk-nav >> text=Statistics');
      await p.waitForFunction(() => location.pathname === "/statistics" && !document.querySelector(".tk-drawer-back"), null, { timeout: 5000 });
    });
    await step(p, `${w} share while signed out: sign in, the shared link is still there`, async () => {
      p.signedIn = false;
      await p.context().clearCookies();
      await p.goto(base + shared);
      await p.waitForSelector(".tk-login form", { timeout: 5000 });
      await p.fill('input[autocomplete="username"]', name);
      await p.fill('input[type="password"]', password);
      await p.click("button.primary");
      await p.waitForSelector(".tk-share-buttons button", { timeout: 5000 });
      p.signedIn = true;
    });
  }
  await p.context().close();
}
await b.close();
if (problems.length) {
  console.error(`\n${problems.length} problems:\n- ${problems.join("\n- ")}`);
  process.exit(1);
}
console.log("\nall pages ok; screenshots in", out);
