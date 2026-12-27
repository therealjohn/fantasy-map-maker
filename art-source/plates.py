"""Draws the nameplates that labels can have, which need no source picture.

Run from the project folder: python art-source/plates.py
Everything that must keep its shape is within 12% of either end; a label stretches the rest.
"""
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

W, H = 2600, 540  # drawn at twice the final size
noise = np.random.default_rng(2)


def grain(across, down, amount):
    small = Image.fromarray((noise.random((H // down + 1, W // across + 1)) * 255).astype("uint8"))
    return (np.asarray(small.resize((W, H), Image.BICUBIC), float) / 255 - 0.5) * amount


def layer(picture, shapes, top, bottom, grains=((60, 10, 14), (12, 4, 12))):
    mask = Image.new("L", (W, H))
    for shape in shapes:
        ImageDraw.Draw(mask).polygon(shape, fill=255)
    box = mask.getbbox()
    t = np.clip((np.arange(H) - box[1]) / (box[3] - box[1]), 0, 1)[:, None, None]
    color = np.broadcast_to(np.array(top) * (1 - t) + np.array(bottom) * t, (H, W, 3))
    color = color + sum(grain(*g) for g in grains)[..., None]
    part = Image.fromarray(color.clip(0, 255).astype("uint8")).convert("RGBA")
    part.putalpha(mask)
    picture.alpha_composite(part)


def glow(picture, draw, blur):
    part = Image.new("RGBA", (W, H))
    draw(ImageDraw.Draw(part))
    picture.alpha_composite(part.filter(ImageFilter.GaussianBlur(blur)))


def save(picture, name):
    picture.resize((W // 2, H // 2), Image.LANCZOS).save(f"crates/render/assets/{name}.webp", quality=92, method=6)


def stone():
    p = Image.new("RGBA", (W, H))
    box = lambda i: [(150 + i, 55 + i), (W - 150 - i, 55 + i), (W - 150 - i, H - 55 - i), (150 + i, H - 55 - i)]
    tip = lambda i: [[(18 + i * 2, H // 2), (165, 60 + i), (165, H - 60 - i)], [(W - 18 - i * 2, H // 2), (W - 165, 60 + i), (W - 165, H - 60 - i)]]
    layer(p, tip(0), (58, 38, 28), (38, 25, 19))
    layer(p, tip(20), (164, 96, 54), (112, 60, 34))
    layer(p, [box(0)], (54, 37, 28), (38, 25, 19))
    layer(p, [box(13)], (146, 92, 60), (100, 60, 41))
    layer(p, [box(32)], (58, 60, 68), (42, 44, 52))
    layer(p, [box(44)], (176, 180, 188), (112, 116, 126), ((170, 26, 22), (36, 10, 14)))
    glow(p, lambda d: d.line([(204, 109), (W - 204, 109)], fill=(238, 242, 250, 170), width=8), 3)
    for x in (104, W - 104):
        d = ImageDraw.Draw(p)
        d.ellipse((x - 50, H // 2 - 50, x + 50, H // 2 + 50), fill=(24, 26, 44, 255))
        d.ellipse((x - 38, H // 2 - 38, x + 38, H // 2 + 38), fill=(34, 98, 214, 255))
        glow(p, lambda d: d.ellipse((x - 26, H // 2 - 30, x + 10, H // 2 + 4), fill=(175, 218, 255, 235)), 8)
    save(p, "nameplate")


def parchment():
    p = Image.new("RGBA", (W, H))
    tail = lambda i: [
        [(20 + i * 3, 150 + i), (290, 150 + i), (290, H - 40 - i), (20 + i * 3, H - 40 - i), (110 + i, (H + 110) // 2)],
        [(W - 20 - i * 3, 150 + i), (W - 290, 150 + i), (W - 290, H - 40 - i), (W - 20 - i * 3, H - 40 - i), (W - 110 - i, (H + 110) // 2)],
    ]
    fold = [[(190, H - 100), (290, H - 100), (290, H - 40)], [(W - 190, H - 100), (W - 290, H - 100), (W - 290, H - 40)]]
    box = lambda i: [(190 + i, 60 + i), (W - 190 - i, 60 + i), (W - 190 - i, H - 100 - i), (190 + i, H - 100 - i)]
    ink = ((52, 34, 20), (44, 28, 16))
    layer(p, tail(0), *ink)
    layer(p, tail(12), (196, 160, 106), (160, 124, 78))
    layer(p, fold, (70, 46, 28), (52, 34, 20))
    layer(p, [box(0)], *ink)
    layer(p, [box(12)], (240, 219, 172), (212, 182, 128), ((190, 40, 20), (30, 12, 10)))
    for y in (92, H - 132):
        glow(p, lambda d: d.line([(222, y), (W - 222, y)], fill=(128, 88, 48, 190), width=6), 1)
    save(p, "nameplate-parchment")


stone()
parchment()
