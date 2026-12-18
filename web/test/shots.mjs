// Design-review screenshots of the built UI (web/dist): every theme at desktop width, and a phone.
// Usage: npm run build && npm run shots -- <out dir>
import { chromium } from "playwright-core";
import { chromiumPath } from "./chromium.mjs";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join } from "node:path";

const out = process.argv[2] || "shots";
const dist = new URL("../dist/", import.meta.url).pathname;
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css" };
const server = createServer(async (req, res) => {
  const path = req.url.startsWith("/assets/") ? join(dist, req.url) : join(dist, "index.html");
  try {
    res.writeHead(200, { "content-type": types[extname(path)] || "application/octet-stream" });
    res.end(await readFile(path));
  } catch {
    res.writeHead(404).end();
  }
}).listen(0);
const base = `http://127.0.0.1:${server.address().port}/`;

const b = await chromium.launch({ executablePath: chromiumPath(), args: ["--no-sandbox"] });
const shots = [
  ["dark", 1440, 900], ["dim", 1440, 900], ["light", 1440, 900], ["dark", 390, 844],
];
for (const [theme, w, h] of shots) {
  const p = await b.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: w < 500 ? 2 : 1 });
  await p.addInitScript((t) => localStorage.setItem("tubekeep-settings", JSON.stringify({ theme: t })), theme);
  await p.goto(base);
  await p.waitForSelector(".tk-card");
  const file = `${out}/home-${theme}-${w}.png`;
  await p.screenshot({ path: file });
  console.log("wrote", file);
  await p.close();
}
await b.close();
server.close();
