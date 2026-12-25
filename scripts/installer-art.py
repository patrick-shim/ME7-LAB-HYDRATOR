# Draws the Windows installer's pictures in the app's own look:
#   src-tauri/installer/sidebar.bmp  the Welcome and Finish pages (164x314 at 150%)
#   src-tauri/installer/header.bmp   the top of every other page (150x57 at 150%)
# Run again after changing the colours or the icon:
#   py scripts/installer-art.py
# Needs Pillow and the Windows fonts Bahnschrift and Segoe UI.
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "src-tauri" / "installer"
ICON = Image.open(ROOT / "src-tauri" / "icons" / "icon.png").convert("RGBA")
FONTS = Path("C:/Windows/Fonts")

SCALE = 1.5  # 144 DPI; Windows scales the picture to the page
NIGHT = (7, 16, 34)          # --side-bg
GRID = (16, 27, 49)          # --bg-grid over --side-bg
TEXT = (255, 255, 255)
MUTED = (135, 150, 180)      # --side-muted
# The journey, from identity to iSOC (the app's --j-* colours).
JOURNEY = ["#3d8bff", "#39a4f2", "#4fb8d9", "#7f8cff", "#9d7bff", "#b86bf0", "#d86ac4", "#f0865e", "#f5b32e"]
STAGES = ["Identity", "Devices", "Network", "Data", "Signals", "Defender", "AI agents", "Perception", "iSOC"]


def px(v):
    return round(v * SCALE)


def rgb(hex_):
    return tuple(int(hex_[i:i + 2], 16) for i in (1, 3, 5))


def font(name, size, variation=None):
    f = ImageFont.truetype(str(FONTS / name), px(size))
    if variation:
        f.set_variation_by_name(variation)
    return f


def grid(draw, w, h, step):
    for x in range(0, w, px(step)):
        draw.line([(x, 0), (x, h)], fill=GRID)
    for y in range(0, h, px(step)):
        draw.line([(0, y), (w, y)], fill=GRID)


def spectrum(draw, x0, y0, x1, y1, vertical=False):
    """The journey colours blended along a bar."""
    n = (y1 - y0) if vertical else (x1 - x0)
    stops = [rgb(c) for c in JOURNEY]
    for i in range(n):
        t = i / max(n - 1, 1) * (len(stops) - 1)
        a, b = stops[int(t)], stops[min(int(t) + 1, len(stops) - 1)]
        f = t - int(t)
        c = tuple(round(a[k] + (b[k] - a[k]) * f) for k in range(3))
        if vertical:
            draw.line([(x0, y0 + i), (x1, y0 + i)], fill=c)
        else:
            draw.line([(x0 + i, y0), (x0 + i, y1)], fill=c)


def sidebar():
    w, h = px(164), px(314)
    im = Image.new("RGB", (w, h), NIGHT)
    d = ImageDraw.Draw(im)
    grid(d, w, h, 16)
    icon = ICON.resize((px(40), px(40)), Image.LANCZOS)
    im.paste(icon, (px(18), px(16)), icon)
    d.text((px(18), px(61)), "Microsoft", font=font("segoeui.ttf", 8.5), fill=MUTED)
    display = font("bahnschrift.ttf", 21, "SemiBold SemiCondensed")
    d.text((px(18), px(72)), "ME7 Lab", font=display, fill=TEXT)
    d.text((px(18), px(94)), "Hydrator", font=display, fill=TEXT)
    small = font("segoeui.ttf", 7.5)
    d.text((px(18), px(122)), "From identity to iSOC.", font=small, fill=MUTED)
    d.text((px(18), px(133)), "One tenant, one run.", font=small, fill=MUTED)
    # The journey as a timeline: a spectrum line with one stop per stage.
    top, bottom, x = px(164), px(296), px(24)
    spectrum(d, x - px(1), top, x + px(1) - 1, bottom, vertical=True)
    label = font("segoeui.ttf", 6.5)
    for i, (colour, stage) in enumerate(zip(JOURNEY, STAGES)):
        y = top + round((bottom - top) * i / (len(STAGES) - 1))
        r = px(3.2)
        d.ellipse([x - r, y - r, x + r, y + r], fill=rgb(colour), outline=NIGHT, width=px(1))
        d.text((x + px(9), y), stage, font=label, fill=MUTED if 0 < i < len(STAGES) - 1 else TEXT, anchor="lm")
    im.save(OUT / "sidebar.bmp")


def header():
    w, h = px(150), px(57)
    im = Image.new("RGB", (w, h), NIGHT)
    d = ImageDraw.Draw(im)
    grid(d, w, h, 12)
    spectrum(d, 0, h - px(3), w, h - 1)
    icon = ICON.resize((px(30), px(30)), Image.LANCZOS)
    im.paste(icon, (w - px(30) - px(12), px(11)), icon)
    display = font("bahnschrift.ttf", 11.5, "SemiBold SemiCondensed")
    d.text((px(12), px(7)), "Microsoft", font=font("segoeui.ttf", 6.5), fill=MUTED)
    d.text((px(12), px(16)), "ME7 Lab", font=display, fill=TEXT)
    d.text((px(12), px(29)), "Hydrator", font=display, fill=TEXT)
    im.save(OUT / "header.bmp")


sidebar()
header()
print("wrote", OUT / "sidebar.bmp", "and", OUT / "header.bmp")
