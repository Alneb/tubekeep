// Pictures of every page for looking at the design: light and dark, on a computer and on a phone, and a few palettes.
// Usage: npm run shots -- <base url> <name> <password> <video id> [out dir]   (a running tubekeep with some videos)
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { mkdirSync } from "node:fs";

const [base, name, password, video, out = "shots"] = process.argv.slice(2);
if (!video) {
  console.error("usage: node test/shots.mjs <base url> <name> <password> <video id> [out dir]");
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox"] });

let signedIn;
async function page(w, h, settings) {
  const phone = w < 900 && h < 900;
  const ctx = await b.newContext({ viewport: { width: w, height: h }, storageState: signedIn, hasTouch: phone, isMobile: phone, deviceScaleFactor: phone ? 2 : 1 });
  await ctx.addInitScript((s) => localStorage.setItem("tubekeep-settings", s), JSON.stringify(settings));
  return ctx.newPage();
}
{
  const p = await page(1440, 900, { theme: "light" });
  await p.goto(base);
  await p.waitForSelector(".tk-login form");
  await p.screenshot({ path: `${out}/sign-in-light.png` });
  await p.fill('input[autocomplete="username"]', name);
  await p.fill('input[type="password"]', password);
  await p.click("button.primary");
  await p.waitForSelector(".tk-app", { timeout: 30000 });
  signedIn = await p.context().storageState();
  await p.context().close();
}

const PAGES = [["home", ""], ["library", "library"], ["channels", "channels"], ["watch", `watch/${video}`], ["downloads", "downloads"], ["subscriptions", "subscriptions"],
  ["playlists", "playlists"], ["statistics", "statistics"], ["background", "background"], ["problems", "problems"], ["search", "search?q=full:water"], ["settings", "settings"]];
async function shoot(p, file, path) {
  await p.goto(base + path);
  await p.waitForSelector(".tk-content > *");
  await p.waitForLoadState("networkidle").catch(() => {}); // the live events keep it busy on some pages
  await p.evaluate(() => Promise.all([document.fonts.ready, ...[...document.images].filter((i) => i.loading !== "lazy").map((i) => i.decode().catch(() => {}))]));
  await p.waitForTimeout(400);
  await p.screenshot({ path: `${out}/${file}.png` });
  console.log("wrote", file);
}
for (const theme of ["light", "dark"])
  for (const [kind, w, h] of [["", 1440, 900], ["-phone", 390, 844]]) {
    const p = await page(w, h, { theme });
    for (const [n, path] of PAGES) await shoot(p, `${n}${kind}-${theme}`, path);
    await p.context().close();
  }
for (const [file, w, h, settings, path] of [
  ["watch-1280-top", 1280, 800, { theme: "light", layout: "top" }, `watch/${video}`],
  ["watch-1920-dark", 1920, 1080, { theme: "dark" }, `watch/${video}`],
  ["watch-phone-sideways", 844, 390, { theme: "dark" }, `watch/${video}`],
  ["home-top-dim", 1440, 900, { theme: "dim", layout: "top" }, ""],
  ["library-collapsed-harbour", 1440, 900, { theme: "light", palette: "harbour", navCollapsed: true }, "library"],
  ["library-pictures-pine", 1440, 900, { theme: "dark", palette: "pine", view: "grid" }, "library"],
  ["home-cherry", 1440, 900, { theme: "light", palette: "cherry" }, ""],
  ["statistics-citrus", 1440, 900, { theme: "light", palette: "citrus" }, "statistics"],
  ["settings-dim-reef", 1440, 900, { theme: "dim", palette: "reef" }, "settings"],
]) {
  const p = await page(w, h, settings);
  await shoot(p, file, path);
  await p.context().close();
}
await b.close();
