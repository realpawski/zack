"""Turns the raw output of the preview into the pictures of the README.

    cargo run --release --example preview -- <folder>
    python assets/make_shots.py <folder>
"""
import glob, os, re, sys
from PIL import Image, ImageDraw

HERE = sys.argv[2] if len(sys.argv) > 2 else os.path.dirname(os.path.abspath(__file__))
HUB = ["music", "mixer", "timer", "list", "clipboard", "shelf", "discord"]


def sky(w, h):
    """The same evening sky as in examples/preview.rs."""
    small = Image.new("RGB", (96, 64))
    for i in range(96 * 64):
        x, y = i % 96 / 96, i // 96 / 64
        a, b, c = (1 / ((x - p) ** 2 + (y - q) ** 2 + .05) ** 2 for p, q in ((0, 0), (.75, .3), (1, 1.1)))
        small.putpixel((i % 96, i // 96), tuple(int((a * p + b * q + c * r) / (a + b + c)) for p, q, r in ((108, 196, 255), (92, 150, 188), (255, 246, 178))))
    return small.resize((w, h), Image.BICUBIC).convert("RGBA")


def stage(im, w, h, x=None, y=None):
    """Puts a window on the sky and rounds the corners of the picture."""
    back = sky(w, h)
    back.alpha_composite(im, ((w - im.width) // 2 if x is None else x, (h - im.height) // 2 if y is None else y))
    mask = Image.new("L", (w * 2, h * 2))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, w * 2 - 1, h * 2 - 1), 72, fill=255)
    back.putalpha(mask.resize((w, h), Image.LANCZOS))
    return back


windows = {}
for f in glob.glob(os.path.join(sys.argv[1], "*.bgra")):
    name, w, h = re.match(r"([\w-]+)-(\d+)x(\d+)", os.path.basename(f)).groups()
    im = Image.frombytes("RGBa", (int(w), int(h)), open(f, "rb").read(), "raw", "BGRa").convert("RGBA")
    windows[name] = im.crop(im.getbbox())

for name, im in windows.items():
    if name in HUB:
        out = stage(im, 1320, 660, y=0)  # hangs from the upper edge
    elif name == "banner":
        out = stage(im, 1320, 660, y=90)
    elif name == "bar":
        high = 640
        out = stage(im, im.width + 80, high, y=high - im.height - 24)
        peek = windows["windows"]  # over the second app, the one with three windows
        out.alpha_composite(peek, (out.width // 2 - 138 - peek.width // 2, high - im.height - 24 - peek.height + 30))
    elif name == "recorder-setup":
        live = windows["recorder-arrange"]  # next to each other, as on the screen
        out = stage(im, 2340, im.height + 120, x=60)
        out.alpha_composite(live, (out.width - 60 - live.width, (out.height - live.height) // 2))
        name = "recorder"
    elif name in ("planner", "search"):
        out = stage(im, max(2000, im.width + 160), im.height + 120)
    elif name in ("downloader", "board"):
        w = max(im.width + 90, 2070)
        out = stage(im, w, w * 2 // 3)  # next to each other, so the same shape
    elif name == "panel":
        out = stage(im, 1400, 1160)
    elif name == "settings":
        out = stage(im, 1400, 1160, x=150, y=60)  # the settings go on to the right
    else:
        continue
    out.save(os.path.join(HERE, name + ".webp"), quality=90, method=6)
    print(name, out.size)
