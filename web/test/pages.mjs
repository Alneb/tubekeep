// Pages in a real browser, against the real binary: a phone on its side (the notch at the left, at the right, none:
// nothing to read or press under it, the tabs beside the page, the whole frame of a video), long lists, a shaky
// connection, and what one page must not leave on the next. Lists and failures are made up on the way to the page.
// Usage: node test/pages.mjs <base url> <name> <password> <video id>
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";

const [address, name, password, video] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/pages.mjs <base url> <name> <password> <video id>");
  process.exit(2);
}
const base = address.replace(/\/*$/, "/");
const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox"] });
let failed = 0;
const errors = [];
const check = (label, ok, got = "") => {
  if (!ok) failed++;
  console.log(ok ? "ok  " : "FAIL", label, ok ? "" : JSON.stringify(got));
};
let state;
async function open(width, height, extra = {}) {
  const ctx = await b.newContext({ viewport: { width, height }, storageState: state, ...extra });
  const p = await ctx.newPage();
  p.setDefaultTimeout(10000);
  p.on("pageerror", (e) => errors.push(e.message));
  if (state) return p;
  await p.goto(base);
  await p.fill('input[autocomplete="username"]', name);
  await p.fill('input[type="password"]', password);
  await p.click("button.primary");
  await p.waitForSelector(".tk-app", { timeout: 30000 });
  state = await ctx.storageState();
  return p;
}
const PHONE = { hasTouch: true, isMobile: true, deviceScaleFactor: 2 };

// ---- a phone on its side. An iPhone reports the notch's width at both sides.
async function sideways(width, height, inset, angle) {
  const p = await open(width, height, PHONE);
  const cdp = await p.context().newCDPSession(p);
  await cdp.send("Emulation.setSafeAreaInsetsOverride", { insets: { top: 0, bottom: inset ? 21 : 0, left: inset, right: inset } });
  const turn = (a) => cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: true, screenOrientation: { type: a === 90 ? "landscapePrimary" : "landscapeSecondary", angle: a } });
  const visit = async (path) => {
    await p.goto(base + path);
    await p.waitForSelector(".tk-content > *");
    await turn(angle); // a load in a new process forgets it
    await p.waitForTimeout(900);
  };
  return { p, turn, visit };
}
// What can be read or pressed and lies, even partly, where the notch is. What scrolls sideways may.
const under = (p, l, r) => p.evaluate(([l, r]) => {
  const out = [];
  for (const el of document.querySelectorAll("a, button, input, textarea, select, h1, h2, p, b, small, .tk-title, .tk-sub")) {
    const a = el.getBoundingClientRect();
    if (!a.width || !a.height || a.top >= innerHeight || a.bottom <= 0 || !el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) continue;
    if (el.closest(".tk-chips, .tk-settings-nav, .tk-row, .tk-nav, .tk-chapters, [popover]")) continue;
    if (a.left < l - 1 || a.right > innerWidth - r + 1) out.push(`${el.tagName} ${(el.getAttribute("aria-label") ?? el.textContent).trim().slice(0, 24)} ${Math.round(a.left)}-${Math.round(a.right)}`);
  }
  return out.slice(0, 5);
}, [l, r]);

await open(1000, 700).then((p) => p.context().close());
for (const [w, h, inset, angle] of [[844, 390, 0, 90], [852, 393, 59, 90], [852, 393, 59, 270]]) {
  const at = `sideways, ${inset ? `notch at the ${angle === 90 ? "left" : "right"}` : "no notch"}`;
  const { p, turn, visit } = await sideways(w, h, inset, angle);
  const [l, r] = !inset ? [0, 0] : angle === 90 ? [inset, 0] : [0, inset];
  for (const path of ["", "library", "channels", "search?q=a", "downloads", "subscriptions", "playlists", "history", "statistics", "background", "settings", `watch/${video}`]) {
    await visit(path);
    const bad = await under(p, path === "" || !path.startsWith("watch") ? l && l - 29 : l, r && !path.startsWith("watch") ? r - 29 : r); // the tabs' room reaches in; their icons do not
    const wide = await p.evaluate(() => { const m = document.querySelector(".tk-main"); return m.scrollWidth > m.clientWidth + 1; });
    check(`${at}: /${path.replace(video, "…")}: nothing under the notch, nothing wider than the page`, !bad.length && !wide, { bad, wide });
  }
  // the whole frame, whatever its shape
  const frames = await p.evaluate(() => {
    const v = document.querySelector("video"), a = v.getBoundingClientRect(), fit = getComputedStyle(v).objectFit;
    return { fit, l: a.left, r: innerWidth - a.right, t: a.top, b: innerHeight - a.bottom };
  });
  check(`${at}: the picture's box is the screen without the notch`, ["contain", "fill"].includes(frames.fit) && Math.abs(frames.l - inset) <= 1 && Math.abs(frames.r - inset) <= 1 && frames.t >= 0 && frames.b >= -0.5, frames);
  await visit("library");
  const tabs = () => p.evaluate(() => {
    const t = document.querySelector(".tk-tabs"), a = t.getBoundingClientRect(), m = document.querySelector(".tk-main").getBoundingClientRect();
    const icons = [...t.querySelectorAll("a > span")].map((x) => x.getBoundingClientRect());
    return { l: a.left, r: a.right, w: a.width, main: m.width, height: m.height, icons: [Math.min(...icons.map((i) => i.left)), Math.max(...icons.map((i) => i.right))], names: [...t.querySelectorAll("a")].every((x) => x.textContent.trim()) };
  });
  let t = await tabs();
  const left = angle === 90;
  check(`${at}: the tabs stand at the ${left ? "left" : "right"}, icons clear of the notch, the page has the rest`,
    (left ? t.l === 0 && t.icons[0] >= l : t.r === w && t.icons[1] <= w - r) && t.w <= Math.max(56, inset + 31) && t.main === w - t.w && t.height === h && t.names, t);
  if (inset && left) {
    await turn(270); // the page keeps its size: no resize event
    await p.waitForTimeout(600);
    t = await tabs();
    check("turned the other way round, the tabs follow the notch", t.r === w && t.icons[1] <= w - inset, t);
  }
  await p.context().close();
}

// ---- long lists
const card = (i) => ({ id: `v${String(i).padStart(10, "0")}`, title: `Video ${i}`, channel_id: "UCx", channel_name: "X", upload_date: "2024-01-01", duration_s: 60, kind: "video", counts: {}, thumb_url: "/none" });
{
  const p = await open(3840, 2160);
  const pages = [];
  await p.route(/\/api\/v1\/videos\?/, async (route) => {
    const n = +new URL(route.request().url()).searchParams.get("page");
    pages.push(n);
    // One came in meanwhile: each page begins with the last one of the page before.
    const from = (n - 1) * 48 - (n > 1 ? 1 : 0);
    const items = n > 4 ? [] : Array.from({ length: 48 }, (_, i) => ({ ...sample, ...card(from + i) }));
    await route.fulfill({ json: { items, total: 192, page: n, size: 48 } });
  });
  await p.route(/\/api\/v1\/mine/, (route) => route.fulfill({ json: {} }));
  const sample = (await (await p.request.get(`${base}api/v1/videos?page=1&size=1`)).json()).items[0];
  await p.goto(base + "library");
  await p.waitForSelector(".tk-vrow:not(.head), .tk-card");
  await p.waitForTimeout(1500);
  const n1 = pages.length;
  for (let i = 0; i < 12; i++) { await p.evaluate(() => { const m = document.querySelector(".tk-main"); m.scrollTo(0, m.scrollHeight); }); await p.waitForTimeout(250); }
  const titles = await p.locator(".tk-main .tk-title").allTextContents();
  check("a list goes on to its end on a very large screen, each video once", n1 >= 1 && new Set(titles).size === titles.length && titles.length >= 189 && pages.length <= 6, { pages, n: titles.length, one: new Set(titles).size });
  await p.context().close();
}

// ---- the connection comes back
{
  const p = await open(1200, 800);
  let down = true;
  await p.route(/\/api\/v1\/queue$/, (route) => (down ? route.fulfill({ status: 502, json: { error: "gone for a moment" } }) : route.continue()));
  await p.goto(base + "downloads");
  await p.waitForSelector(".tk-error");
  down = false;
  const gone = await p.waitForSelector(".tk-error", { state: "detached", timeout: 25000 }).then(() => true, () => false);
  check("the queue's error goes when the queue can be read again", gone);
  await p.context().close();
}

check("no page errors", !errors.length, errors);
await b.close();
console.log(failed ? `${failed} FAILED` : "all passed");
process.exit(failed ? 1 : 0);
