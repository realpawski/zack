"""Draws zack.ico and logo.png: a Z that is also a lightning bolt."""
from PIL import Image, ImageDraw, ImageFilter
import os
S = 1024
here = os.path.dirname(os.path.abspath(__file__))
top, bottom = (34, 74, 92), (14, 18, 34)
back = Image.new("RGB", (1, S))
for y in range(S):
    k = y / S
    back.putpixel((0, y), tuple(int(a + (b - a) * k) for a, b in zip(top, bottom)))
back = back.resize((S, S)).convert("RGBA")
bolt = [(290, 235), (815, 235), (520, 610), (745, 610), (680, 785), (205, 785), (505, 405), (225, 405)]
glow = Image.new("RGBA", (S, S))
ImageDraw.Draw(glow).polygon(bolt, fill=(110, 235, 255, 210))
back = Image.alpha_composite(back, glow.filter(ImageFilter.GaussianBlur(70)))
d = ImageDraw.Draw(back)
d.polygon(bolt, fill=(245, 253, 255, 255))
d.line(bolt + bolt[:2], fill=(245, 253, 255, 255), width=34, joint="curve")
mask = Image.new("L", (S, S))
ImageDraw.Draw(mask).rounded_rectangle((24, 24, S - 24, S - 24), 240, fill=255)
back.putalpha(mask)
back.resize((256, 256), Image.LANCZOS).save(os.path.join(here, "logo.png"))
back.save(os.path.join(here, "zack.ico"), sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
