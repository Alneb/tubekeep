"""Draws the app icons in web/public and extension/icons (the tubekeep mark: a play triangle on the accent colour). Run by hand
after changing the mark: python3 web/scripts/icons.py. `maskable` keeps the mark inside the safe circle."""
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "public"
EXT = Path(__file__).resolve().parents[2] / "extension" / "icons"
ACCENT, FG, BG = (138, 164, 255), (11, 13, 18), (16, 18, 22)


def icon(size: int, maskable: bool) -> Image.Image:
    s = 4  # drawn large, then scaled down: smooth edges
    n = size * s
    im = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    if maskable:
        d.rectangle((0, 0, n, n), fill=ACCENT)
        pad, w, h = n * 0.5, n * 0.58, n * 0.4  # the safe zone is the inner 80 % circle
        box = (pad - w / 2, pad - h / 2, pad + w / 2, pad + h / 2)
    else:
        m = n * 0.06
        box = (m, n * 0.2, n - m, n * 0.8)  # the 26×18 badge of the top bar, wider than tall
        d.rounded_rectangle(box, radius=n * 0.13, fill=ACCENT)
    x0, y0, x1, y1 = box
    cx, cy, t = (x0 + x1) / 2, (y0 + y1) / 2, (y1 - y0) * 0.34
    d.polygon([(cx - t * 0.8, cy - t), (cx + t, cy), (cx - t * 0.8, cy + t)], fill=FG)
    return im.resize((size, size), Image.LANCZOS)


for size in (192, 512):
    icon(size, False).save(OUT / f"icon-{size}.png")
    icon(size, True).save(OUT / f"icon-maskable-{size}.png")
icon(180, True).convert("RGB").save(OUT / "apple-touch-icon.png")
icon(64, False).save(OUT / "favicon.png")
for size in (16, 32, 48, 128):
    icon(size, False).save(EXT / f"icon-{size}.png")
print("icons written to", OUT, "and", EXT)
