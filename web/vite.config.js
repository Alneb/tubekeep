import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// One knob for the size of everything, `--u` (styles/tokens.css): "38px" becomes calc(38 * var(--u)). Lines of up
// to 3px stay as they are, text never gets under 12px, and what is written "PX" is left alone.
// Larger things need more room: what a page drops below a width ("@media (max-width: 1480px)") it drops earlier
// at a larger size. Phone rules (up to 860px) are not touched. The sizes: tokens.css, Settings → Look → Size.
const SIZES = [["small", 0.935], ["normal", 1.1], ["large", 1.287], ["larger", 1.463]];
const scale = {
  postcssPlugin: "tubekeep-scale",
  AtRule: {
    media(at) {
      const width = Number(/^\(max-width: (\d+)px\)$/.exec(at.params)?.[1]);
      if (at.sized || !(width > 860)) return;
      if (at.toString().includes("[data-size=")) return; // a component's styles come by twice
      for (const [size, u] of SIZES) {
        const copy = at.clone({ params: `(max-width: ${Math.round(width * u)}px)` });
        copy.sized = true;
        // A component's own styles: <html> is outside it.
        const on = at.source?.input.file?.includes(".svelte") ? `:global(:where([data-size="${size}"]))` : `:where([data-size="${size}"])`;
        copy.walkRules((r) => (r.selectors = r.selectors.map((s) => `${on} ${s}`)));
        at.before(copy);
      }
      at.remove();
    },
  },
  Declaration(d) {
    if (d.scaled || !d.value.includes("px")) return;
    d.scaled = true;
    const text = /^font/.test(d.prop);
    d.value = d.value.replace(/url\([^)]*\)|(?<![\w.#-])(-?[\d.]+)px\b/g, (all, n) =>
      n === undefined || Math.abs(n) <= 3 ? all : text ? `max(${Math.min(n, 12)}px, ${n} * var(--u))` : `calc(${n} * var(--u))`);
  },
};

// Built into web/dist and embedded in the tubekeep binary (hashed assets cached forever, index.html never).
// In development, API calls go to a running tubekeep (TK_SERVER, default tubekeep's own 127.0.0.1:8090).
export default defineConfig({
  plugins: [svelte()],
  base: "/",
  css: { postcss: { plugins: [scale] } },
  // The styles name their fonts relative to themselves: a shared page has the same files under /s/app/.
  experimental: { renderBuiltUrl: (f, { hostType }) => (hostType === "css" ? { relative: true } : undefined) },
  build: { outDir: "dist", emptyOutDir: true, target: "es2022" },
  server: {
    fs: { allow: [".", "../extension"] }, // lib/share.js imports the extension's pure helpers
    proxy: Object.fromEntries(
      ["/api", "/media", "/thumb", "/channel-art", "/subs"].map((p) => [p, process.env.TK_SERVER || "http://127.0.0.1:8090"]),
    ),
  },
});
