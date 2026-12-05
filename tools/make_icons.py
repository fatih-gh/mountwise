import io
import struct
import sys
from pathlib import Path

from PIL import Image, ImageDraw

SS = 8

BG_TOP = (59, 130, 246)
BG_BOTTOM = (30, 64, 175)
NAVY = (15, 23, 42)
WHITE = (255, 255, 255)
SLOT = (30, 64, 175)
LED = (52, 211, 153)
LOCK_BG = (13, 148, 136)
LOCK_RING = (30, 58, 138)

STATE_COLORS = {
    "stopped":   (120, 128, 140),
    "busy":      (217, 119, 6),
    "ok":        (22, 163, 74),
    "uploading": (37, 99, 235),
    "error":     (220, 38, 38),
}


def canvas(size):
    s = size * SS
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    return img, ImageDraw.Draw(img), s


def finish(img, size):
    return img.resize((size, size), Image.LANCZOS)


def cloud(draw, cx, cy, w, fill):
    h = w * 0.62
    base_top = cy - h * 0.05
    base_bottom = cy + h * 0.42
    r_base = (base_bottom - base_top) / 2
    left, right = cx - w / 2, cx + w / 2
    draw.rounded_rectangle([left, base_top, right, base_bottom], radius=r_base, fill=fill)
    r1 = w * 0.20
    draw.ellipse([cx - w * 0.30 - r1, base_top + r_base * 0.35 - r1 * 1.2,
                  cx - w * 0.30 + r1, base_top + r_base * 0.35 + r1 * 0.8], fill=fill)
    r2 = w * 0.27
    draw.ellipse([cx - w * 0.04 - r2, cy - h * 0.50 - r2 * 0.1,
                  cx - w * 0.04 + r2, cy - h * 0.50 + r2 * 1.9], fill=fill)
    r3 = w * 0.19
    draw.ellipse([cx + w * 0.25 - r3, cy - h * 0.22 - r3 * 0.2,
                  cx + w * 0.25 + r3, cy - h * 0.22 + r3 * 1.8], fill=fill)
    return base_top, base_bottom


def vertical_gradient(size_px, top, bottom):
    grad = Image.new("RGBA", (1, size_px))
    for y in range(size_px):
        t = y / max(1, size_px - 1)
        grad.putpixel((0, y), tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3)) + (255,))
    return grad.resize((size_px, size_px))


def padlock(draw, cx, cy, r, body, shackle_w):
    bw, bh = r * 1.25, r * 0.95
    bx0, by0 = cx - bw / 2, cy - bh * 0.15
    draw.rounded_rectangle([bx0, by0, bx0 + bw, by0 + bh], radius=r * 0.18, fill=body)
    sw = bw * 0.62
    draw.arc([cx - sw / 2, by0 - sw * 0.85, cx + sw / 2, by0 + sw * 0.35], 180, 360,
             fill=body, width=int(shackle_w))
    draw.line([cx - sw / 2 + shackle_w / 2 - 1, by0 - sw * 0.25, cx - sw / 2 + shackle_w / 2 - 1, by0],
              fill=body, width=int(shackle_w))
    draw.line([cx + sw / 2 - shackle_w / 2, by0 - sw * 0.25, cx + sw / 2 - shackle_w / 2, by0],
              fill=body, width=int(shackle_w))


def app_logo(size):
    img, d, s = canvas(size)
    pad = s * 0.04
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle([pad, pad, s - pad, s - pad], radius=s * 0.22, fill=255)
    img.paste(vertical_gradient(s, BG_TOP, BG_BOTTOM), (0, 0), mask)
    d = ImageDraw.Draw(img)

    small = size <= 20
    cx, cy = s * (0.50 if small else 0.44), s * (0.52 if small else 0.46)
    w = s * (0.74 if small else 0.62)
    base_top, base_bottom = cloud(d, cx, cy, w, WHITE)

    slot_h = max(s * 0.075, SS * 1.6)
    sy = base_bottom - (base_bottom - base_top) * 0.42 - slot_h / 2
    sx0, sx1 = cx - w * 0.30, cx + (w * 0.30 if size < 24 else w * 0.15)
    d.rounded_rectangle([sx0, sy, sx1, sy + slot_h], radius=slot_h / 2, fill=SLOT)
    if size >= 24:
        lr = slot_h * 0.32
        d.ellipse([sx1 - slot_h * 0.5 - lr, sy + slot_h / 2 - lr, sx1 - slot_h * 0.5 + lr, sy + slot_h / 2 + lr], fill=LED)

    if size >= 24:
        br = s * 0.165
        bx, by = s * 0.755, s * 0.755
        ring = s * 0.025
        d.ellipse([bx - br - ring, by - br - ring, bx + br + ring, by + br + ring], fill=LOCK_RING)
        d.ellipse([bx - br, by - br, bx + br, by + br], fill=LOCK_BG)
        padlock(d, bx, by + br * 0.08, br * 0.62, WHITE, max(SS, br * 0.16))
    return finish(img, size)


def glyph(d, kind, cx, cy, g, stroke):
    if kind == "ok":
        d.line([(cx - g * 0.75, cy), (cx - g * 0.2, cy + g * 0.55), (cx + g * 0.85, cy - g * 0.6)],
               fill=WHITE, width=int(stroke), joint="curve")
    elif kind == "uploading":
        d.polygon([(cx, cy - g * 0.95), (cx - g * 0.8, cy - g * 0.05), (cx + g * 0.8, cy - g * 0.05)], fill=WHITE)
        d.rectangle([cx - stroke / 2, cy - g * 0.2, cx + stroke / 2, cy + g * 0.85], fill=WHITE)
    elif kind == "error":
        d.rectangle([cx - stroke / 2, cy - g * 0.95, cx + stroke / 2, cy + g * 0.15], fill=WHITE)
        dot = stroke * 1.05
        d.ellipse([cx - dot / 2, cy + g * 0.42, cx + dot / 2, cy + g * 0.42 + dot], fill=WHITE)
    elif kind == "busy":
        r = stroke * 0.62
        for dx in (-g * 0.75, 0, g * 0.75):
            d.ellipse([cx + dx - r, cy - r, cx + dx + r, cy + r], fill=WHITE)
    elif kind == "stopped":
        d.line([(cx - g * 0.7, cy), (cx + g * 0.7, cy)], fill=WHITE, width=int(stroke))


def tray_icon(size, state):
    img, d, s = canvas(size)
    color = STATE_COLORS[state]
    cx, cy = s * 0.5, s * 0.56
    w = s * 0.98
    base_top, base_bottom = cloud(d, cx, cy, w, color)
    g = s * 0.205
    stroke = max(SS * 1.6, s * 0.11)
    glyph(d, state, cx, (base_top + base_bottom) / 2 - s * 0.075, g, stroke)
    return finish(img, size)


def write_ico(path, images):
    blobs = []
    for im in images:
        b = io.BytesIO()
        im.save(b, format="PNG", optimize=True)
        blobs.append((im.size[0], b.getvalue()))
    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries, data = b"", b""
    for size, png in blobs:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset + len(data))
        data += png
    Path(path).write_bytes(header + entries + data)


class SvgDraw:

    def __init__(self):
        self.parts = []

    @staticmethod
    def _c(fill):
        return "#%02X%02X%02X" % tuple(fill[:3])

    def rounded_rectangle(self, box, radius, fill):
        x0, y0, x1, y1 = box
        self.parts.append(f'<rect x="{x0:.2f}" y="{y0:.2f}" width="{x1 - x0:.2f}" height="{y1 - y0:.2f}" '
                          f'rx="{radius:.2f}" fill="{self._c(fill)}"/>')

    def ellipse(self, box, fill):
        x0, y0, x1, y1 = box
        self.parts.append(f'<ellipse cx="{(x0 + x1) / 2:.2f}" cy="{(y0 + y1) / 2:.2f}" rx="{(x1 - x0) / 2:.2f}" '
                          f'ry="{(y1 - y0) / 2:.2f}" fill="{self._c(fill)}"/>')

    def arc(self, box, start, end, fill, width):
        x0, y0, x1, y1 = (box[0] + width / 2, box[1] + width / 2, box[2] - width / 2, box[3] - width / 2)
        rx, ry, cy = (x1 - x0) / 2, (y1 - y0) / 2, (y0 + y1) / 2
        self.parts.append(f'<path d="M{x0:.2f} {cy:.2f} A{rx:.2f} {ry:.2f} 0 0 1 {x1:.2f} {cy:.2f}" fill="none" '
                          f'stroke="{self._c(fill)}" stroke-width="{width:.2f}"/>')

    def line(self, pts, fill, width):
        x0, y0, x1, y1 = pts
        self.parts.append(f'<line x1="{x0:.2f}" y1="{y0:.2f}" x2="{x1:.2f}" y2="{y1:.2f}" '
                          f'stroke="{self._c(fill)}" stroke-width="{width:.2f}"/>')


def svg_logo():
    s = 256.0
    d = SvgDraw()
    pad = s * 0.04
    cx, cy, w = s * 0.44, s * 0.46, s * 0.62
    base_top, base_bottom = cloud(d, cx, cy, w, WHITE)
    slot_h = s * 0.075
    sy = base_bottom - (base_bottom - base_top) * 0.42 - slot_h / 2
    sx0, sx1 = cx - w * 0.30, cx + w * 0.15
    d.rounded_rectangle([sx0, sy, sx1, sy + slot_h], radius=slot_h / 2, fill=SLOT)
    lr = slot_h * 0.32
    d.ellipse([sx1 - slot_h * 0.5 - lr, sy + slot_h / 2 - lr, sx1 - slot_h * 0.5 + lr, sy + slot_h / 2 + lr], fill=LED)
    br, bx, by, ring = s * 0.165, s * 0.755, s * 0.755, s * 0.025
    d.ellipse([bx - br - ring, by - br - ring, bx + br + ring, by + br + ring], fill=LOCK_RING)
    d.ellipse([bx - br, by - br, bx + br, by + br], fill=LOCK_BG)
    padlock(d, bx, by + br * 0.08, br * 0.62, WHITE, br * 0.16)
    body = "\n  ".join(d.parts)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">
  <title>Mountwise</title>
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{SvgDraw._c(BG_TOP)}"/>
      <stop offset="1" stop-color="{SvgDraw._c(BG_BOTTOM)}"/>
    </linearGradient>
  </defs>
  <rect x="{pad:.2f}" y="{pad:.2f}" width="{s - 2 * pad:.2f}" height="{s - 2 * pad:.2f}" rx="{s * 0.22:.2f}" fill="url(#bg)"/>
  {body}
</svg>
"""


def main(out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    app_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    write_ico(out / "app.ico", [app_logo(n) for n in app_sizes])
    for n in (512, 256, 128, 64):
        app_logo(n).save(out / f"logo-{n}.png", optimize=True)
    (out / "logo.svg").write_text(svg_logo())

    tray_sizes = [16, 20, 24, 32, 40, 48]
    for state in STATE_COLORS:
        write_ico(out / f"tray-{state}.ico", [tray_icon(n, state) for n in tray_sizes])
        tray_icon(32, state).save(out / f"tray-{state}.png", optimize=True)

    sheet = Image.new("RGBA", (980, 330), (243, 244, 246, 255))
    x = 10
    for n in (16, 24, 32, 48, 64, 128, 256):
        sheet.alpha_composite(app_logo(n), (x, 10 + (256 - n) // 2))
        x += n + 14
    for row, bg in enumerate([(243, 244, 246, 255), (32, 32, 32, 255)]):
        y = 280 + row * 0 if False else 276
        band = Image.new("RGBA", (480, 50), bg)
        bx = 8
        for state in STATE_COLORS:
            for n in (16, 24, 32):
                band.alpha_composite(tray_icon(n, state), (bx, (50 - n) // 2))
                bx += n + 6
            bx += 10
        sheet.alpha_composite(band, (10 + row * 490, y))
    if "--preview" in sys.argv:
        sheet.save(out / "preview.png")


if __name__ == "__main__":
    main(next((a for a in sys.argv[1:] if not a.startswith("--")), "assets"))
