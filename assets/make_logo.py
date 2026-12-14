"""Generates the kitfox pixel-art logo: assets/logo.svg, docs/logo.png, docs/social.png.
Run: uv run --with pillow python assets/make_logo.py"""
import os
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
PAL = {"O": "#ff8a4c", "D": "#b94e22", "W": "#fff1e4", "K": "#1c1720", "P": "#ffc2a3", "E": "#ffffff"}
HALF = [
    "..D.....",
    ".DOD....",
    ".DOOD...",
    ".DOPOD..",
    ".DOPPOD.",
    "DOOOOOOO",
    "DOOOOOOO",
    "DOEKOOOO",
    "DOOKOOOO",
    "DOOOOOWW",
    "DODOOWWW",
    ".DOWWWWW",
    ".DDWWWWK",
    "..DDWWWW",
    "....DDDD",
]
GRID = [r + r[::-1] for r in HALF]
H, W = len(GRID), len(GRID[0])

def svg() -> str:
    rects = []
    for y, row in enumerate(GRID):
        x = 0
        while x < W:
            c = row[x]
            if c == ".":
                x += 1
                continue
            x2 = x
            while x2 < W and row[x2] == c:
                x2 += 1
            rects.append(f'<rect x="{x}" y="{y}" width="{x2 - x}" height="1" fill="{PAL[c]}"/>')
            x = x2
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" shape-rendering="crispEdges">'
            + "".join(rects) + "</svg>\n")

def fox_img(scale: int) -> Image.Image:
    im = Image.new("RGBA", (W * scale, H * scale), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    for y, row in enumerate(GRID):
        for x, c in enumerate(row):
            if c != ".":
                d.rectangle([x * scale, y * scale, (x + 1) * scale - 1, (y + 1) * scale - 1], fill=PAL[c])
    return im

(ROOT / "assets" / "logo.svg").write_text(svg())
fox_img(32).save(ROOT / "docs" / "logo.png")

# social preview 1280x640
BG = "#141218"
im = Image.new("RGB", (1280, 640), BG)
fox = fox_img(24)
im.paste(fox, (90, (640 - fox.height) // 2 - 10), fox)
d = ImageDraw.Draw(im)
bold = os.path.expanduser("~/.local/share/fonts/JetBrainsMonoNF/JetBrainsMonoNerdFont-Bold.ttf")
reg = os.path.expanduser("~/.local/share/fonts/JetBrainsMonoNF/JetBrainsMonoNerdFont-Medium.ttf")
d.text((520, 200), "kitfox", font=ImageFont.truetype(bold, 120), fill="#f4f1ee")
d.text((524, 345), "Watch your agent browse.", font=ImageFont.truetype(reg, 31), fill="#ff8a4c")
d.text((524, 392), "Up to 94% fewer tokens,", font=ImageFont.truetype(reg, 31), fill="#ff8a4c")
d.text((524, 439), "3-5x faster page reads.", font=ImageFont.truetype(reg, 31), fill="#ff8a4c")
im.save(ROOT / "docs" / "social.png")

# preview sheet for checking the pixel art
chk = Image.new("RGB", (16 * 20 * 2 + 60, 16 * 20 + 40), BG)
chk.paste(fox_img(20), (20, 20), fox_img(20))
small = fox_img(4)
chk.paste(small, (400, 20), small)
chk.save(Path("/tmp/claude-1000/frames/logo-check.png"))
print("ok", W, H)
