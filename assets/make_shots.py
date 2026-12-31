"""Turns the raw output of `cargo run --example preview -- <folder>` into PNG files next to this script."""
import glob, os, re, sys
from PIL import Image
here = sys.argv[2] if len(sys.argv) > 2 else os.path.dirname(os.path.abspath(__file__))
W, H = 1700, 1240
def sky(w, h):
    small = Image.new("RGB", (80, 60))
    for i in range(80 * 60):
        x, y = i % 80 / 80, i // 80 / 60
        g = max(0, 1 - ((x - .25) ** 2 + (y - .2) ** 2) ** .5 * 1.3)
        d = max(0, 1 - ((x - .9) ** 2 + (y - .85) ** 2) ** .5 * 1.2)
        small.putpixel((i % 80, i // 80), tuple(min(255, int(v)) for v in (28 + 45 * g + 120 * d, 45 + 125 * g + 10 * d, 70 + 130 * g + 90 * d)))
    return small.resize((w, h), Image.BICUBIC).convert("RGBA")
for f in glob.glob(os.path.join(sys.argv[1], "*.bgra")):
    name, w, h = re.match(r"(\w+)-(\d+)x(\d+)", os.path.basename(f)).groups()
    w, h = int(w), int(h)
    im = Image.frombytes("RGBa", (w, h), open(f, "rb").read(), "raw", "BGRa").convert("RGBA")
    im = im.crop(im.getbbox())
    back = sky(im.width + 80, im.height + 80)
    back.alpha_composite(im, (40, 40))
    back.convert("RGB").save(os.path.join(here, f"{name}.png"), optimize=True)
    print(name, back.size)
