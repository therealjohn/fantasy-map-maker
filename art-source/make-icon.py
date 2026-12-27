"""Draws the program's icon: a folded map with an island and a pin. Run from the project folder."""
import math
from PIL import Image, ImageDraw, ImageFilter

S = 1024


def ring(cx, cy, r, wobble, turn=0.0, squash=1.0):
    pts = []
    for i in range(240):
        a = i / 240 * math.tau
        k = 1 + wobble * (math.sin(a * 3 + turn) * 0.55 + math.sin(a * 5 + turn * 2.3) * 0.3 + math.sin(a * 9 + turn) * 0.15)
        pts.append((cx + math.cos(a) * r * k, cy + math.sin(a) * r * k * squash))
    return pts


def draw():
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # The page: three folds, each a little higher or lower than the next.
    left, right, top, bottom, step = 64, 960, 150, 874, 62
    xs = [left + (right - left) * i / 3 for i in range(4)]
    ys = [0, step, 0, step]
    page = [(x, top + y) for x, y in zip(xs, ys)] + [(x, bottom + y) for x, y in reversed(list(zip(xs, ys)))]
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).polygon(page, fill=255)
    mask = mask.filter(ImageFilter.GaussianBlur(9)).point(lambda v: 255 if v > 127 else 0).filter(ImageFilter.GaussianBlur(1.2))

    art = Image.new("RGBA", (S, S), (45, 104, 128, 255))
    d = ImageDraw.Draw(art)
    for grow, color in [(1.34, (66, 131, 152)), (1.18, (104, 168, 180)), (1.0, (222, 201, 146)), (0.93, (118, 152, 84))]:
        d.polygon(ring(470, 590, 292 * grow, 0.2, 0.7, 0.82), fill=color)
    for x, y, h in [(330, 640, 170), (455, 700, 215)]:
        d.polygon([(x - h * 0.62, y), (x, y - h), (x + h * 0.62, y)], fill=(98, 88, 84))
        d.polygon([(x, y - h), (x + h * 0.62, y), (x + h * 0.08, y)], fill=(70, 62, 62))
        d.polygon([(x - h * 0.2, y - h * 0.68), (x, y - h), (x + h * 0.2, y - h * 0.68), (x + h * 0.05, y - h * 0.6), (x - h * 0.06, y - h * 0.7)], fill=(244, 244, 242))
    shade = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(shade).rectangle([xs[1], 0, xs[2], S], fill=(0, 0, 0, 46))
    art.alpha_composite(shade)
    im.paste(art, (0, 0), mask)

    d = ImageDraw.Draw(im)
    cx, cy, r, tip = 690, 285, 172, 640
    a = math.asin(r / (tip - cy))
    side = (math.cos(a) * r, math.sin(a) * r)
    for grow, color in [(26, (24, 24, 27)), (0, (250, 250, 250))]:
        d.ellipse([cx - r - grow, cy - r - grow, cx + r + grow, cy + r + grow], fill=color)
        g = 1 + grow / r
        d.polygon([(cx - side[0] * g, cy + side[1] * g), (cx + side[0] * g, cy + side[1] * g), (cx, tip + grow * 1.6)], fill=color)
    d.ellipse([cx - 70, cy - 70, cx + 70, cy + 70], fill=(24, 24, 27))
    return im


icon = draw()
icon.resize((256, 256), Image.LANCZOS).save("crates/editor/assets/icon.png")
icon.save("crates/editor/assets/icon.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 48, 64, 128, 256)])
sheet = Image.new("RGBA", (640, 300), (128, 128, 128, 255))
for x, n in [(10, 256), (290, 128), (440, 48), (510, 32), (560, 16)]:
    small = icon.resize((n, n), Image.LANCZOS)
    sheet.alpha_composite(small, (x, 20))
sheet.save("out/gaps/icon.png")
