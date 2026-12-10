"""Draws api-man's icon, crates/app/assets/icon.png: the in-app logo (accent
square, Phosphor's lightning bolt) on the macOS icon grid. Needs Pillow.

    python3 scripts/make-icon.py \
        ~/.cargo/registry/src/*/egui-phosphor-*/res/Phosphor-Fill.ttf \
        crates/app/assets/icon.png
"""
import sys
from PIL import Image, ImageDraw, ImageFilter, ImageFont

font_path, out = sys.argv[1], sys.argv[2]
S = 2048  # drawn at 2x, then scaled down for smooth edges
scale = S / 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))

# macOS grid: an 824 px body with 100 px margins, ~185 px corners.
inset, radius = 100 * scale, 185 * scale
box = (inset, inset, S - inset, S - inset)

# Shadow under the body.
shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(shadow).rounded_rectangle((box[0], box[1] + 14 * scale, box[2], box[3] + 14 * scale), radius, fill=(0, 0, 0, 90))
shadow = shadow.filter(ImageFilter.GaussianBlur(18 * scale))
img.alpha_composite(shadow)

# Body: the app's accent, lighter at the top.
top, bottom = (0x8b, 0x93, 0xf8), (0x4d, 0x55, 0xc4)
gradient = Image.new("RGBA", (S, S))
gd = ImageDraw.Draw(gradient)
for y in range(S):
    t = min(max((y - box[1]) / (box[3] - box[1]), 0), 1)
    gd.line([(0, y), (S, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle(box, radius, fill=255)
img.paste(gradient, (0, 0), mask)

# A faint rim, so the edge holds up on dark backgrounds.
ImageDraw.Draw(img).rounded_rectangle(box, radius, outline=(255, 255, 255, 40), width=round(3 * scale))

# The bolt, centred on its ink, with a soft shadow.
font = ImageFont.truetype(font_path, round(560 * scale))
glyph = ""
left, t, right, b = font.getbbox(glyph)
x = S / 2 - (left + right) / 2
y = S / 2 - (t + b) / 2
bolt_shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(bolt_shadow).text((x, y + 10 * scale), glyph, font=font, fill=(20, 22, 70, 110))
img.alpha_composite(bolt_shadow.filter(ImageFilter.GaussianBlur(14 * scale)))
ImageDraw.Draw(img).text((x, y), glyph, font=font, fill=(255, 255, 255, 255))

img.resize((1024, 1024), Image.LANCZOS).save(out, optimize=True)
