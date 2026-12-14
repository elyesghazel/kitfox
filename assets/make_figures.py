"""Draws docs/bench.png (measured chart) and docs/snapshot.png (terminal card).
Run: uv run --with pillow python assets/make_figures.py"""
import os
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FD = os.path.expanduser("~/.local/share/fonts/JetBrainsMonoNF/JetBrainsMonoNerdFont-")
f = lambda w, s: ImageFont.truetype(FD + w + ".ttf", s)
BG, FG, MUTED, ORANGE, GREY = "#141218", "#f4f1ee", "#9a938d", "#ff8a4c", "#5a5560"

# measured with `kitfox bench` (Zen 1.25.1b, 1280x720, median of 10); tokens are estimates
PAGES = [  # name, snapshot tokens, screenshot tokens, snapshot ms, screenshot ms
    ("2048", 72, 1229, 5.0, 19.2),
    ("Order form", 158, 1229, 4.6, 22.9),
    ("Wikipedia article", 1233, 1229, 16.8, 61.1),
]

def bars(d, x0, y0, title, unit, rows, width=470):
    d.text((x0, y0), title, font=f("Bold", 22), fill=FG)
    top = max(max(r[1], r[2]) for r in rows)
    y = y0 + 52
    for name, a, b in rows:
        d.text((x0, y), name, font=f("Medium", 17), fill=MUTED)
        for k, (val, col, lab) in enumerate(((a, ORANGE, "kitfox"), (b, GREY, "screenshot"))):
            by = y + 28 + k * 30
            w = max(3, int(width * val / top))
            d.rounded_rectangle([x0, by, x0 + w, by + 22], 4, fill=col)
            txt = f"{val:g} {unit}"
            d.text((x0 + w + 10, by + 1), txt, font=f("Medium", 16), fill=FG)
        y += 112

im = Image.new("RGB", (1280, 610), BG)
d = ImageDraw.Draw(im)
d.text((60, 36), "Snapshot vs screenshot", font=f("Bold", 30), fill=FG)
d.text((60, 78), "same page, same browser, measured with `kitfox bench`", font=f("Medium", 17), fill=MUTED)
bars(d, 60, 130, "Tokens per view (estimated)", "tok", [(n, a, b) for n, a, b, _, _ in PAGES])
bars(d, 680, 130, "Time to read the page (measured)", "ms", [(n, c, e) for n, _, _, c, e in PAGES])
d.text((60, 540), "Text-heavy pages cost about the same per view. Whole Wikipedia article: ~30,092 tokens as one snapshot", font=f("Medium", 15), fill=MUTED)
d.text((60, 566), "vs ~52,847 for screenshots of all 43 screens (43% fewer). Image tokens = w*h/750, text = chars/3.2. Zen 1.25.1b, i5-8250U.", font=f("Medium", 15), fill=MUTED)
im.save(ROOT / "docs" / "bench.png")

# terminal card with a real snapshot (wrapped for the image)
LINES = [
    ("$ kitfox snapshot", ORANGE),
    ("page: kitfox form", FG), ("url: http://127.0.0.1:8765/form.html", MUTED),
    ("view: 1280x720, scroll 0 of 1899 (4 screens), 12 refs", MUTED), ("---", MUTED),
    ("# Order a fondue", FG), ("Fill in the form. Read the [terms @e1] first.", FG),
    ('[@e2 textbox "Name" [required]] [@e3 textbox "Email" (email)]', FG),
    ('[@e4 textbox "Password" (password)]', FG),
    ('[@e5 combobox "Cheese" = "Gruyere" {Gruyere|Vacherin|Raclette}]', FG),
    ('@e6 checkbox "Subscribe to news" [unchecked]', FG),
    ('@e7 radio "Small" [unchecked]    @e8 radio "Large" [checked]', FG),
    ('@e9 textbox "Notes"', FG), ('@e10 button "Send order"', FG),
    ("", FG),
    ('$ kitfox type @e2 Ada && kitfox click "Send order"', ORANGE),
]
fs = 19
lh = 30
W, H = 940, 70 + lh * len(LINES) + 30
card = Image.new("RGB", (W, H), BG)
c = ImageDraw.Draw(card)
c.rounded_rectangle([0, 0, W - 1, H - 1], 14, fill="#1b1820", outline="#2e2a35")
for i, col in enumerate(("#ff5f57", "#febc2e", "#28c840")):
    c.ellipse([22 + i * 26, 22, 36 + i * 26, 36], fill=col)
c.text((W - 330, 20), "what the agent reads: ~158 tokens", font=f("Medium", 15), fill=MUTED)
y = 62
for t, col in LINES:
    c.text((32, y), t, font=f("Medium", fs), fill=col)
    y += lh
card.save(ROOT / "docs" / "snapshot.png")
print("ok")
