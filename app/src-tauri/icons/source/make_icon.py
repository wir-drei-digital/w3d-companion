"""Builds the app icon from Widi's head, seen from the front.

    python3 make_icon.py [path/to/widi-einrichtung.png]

With a sprite, cuts the head out of it and writes widi-head.png (the sprite is
the pixel figure `widi-einrichtung.png`, Widi from the front on black). Then writes

    icon-source.png        the head on an ink plate, the input of `npm run tauri icon`
    icon-source-bare.png   the head alone on a clear ground, to choose from

Pixels are only ever enlarged by a whole factor with nearest neighbour.
Needs Pillow.
"""

import sys
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
INK = (0x14, 0x12, 0x0F, 255)
CANVAS = 1536
PLATE = 1296  # leaves the margin macOS expects around an icon
RADIUS = 290
HEAD = (300, 252, 634, 472)  # helmet and both ears in the sprite


def cut_head(sprite: Path) -> Image.Image:
    head = Image.open(sprite).convert("RGBA").crop(HEAD)
    px = head.load()
    w, h = head.size
    # Below the ears the tips of a tool and of an arm reach into the box.
    for y in range(h - 10, h):
        for x in list(range(0, 40)) + list(range(w - 34, w)):
            px[x, y] = (0, 0, 0, 255)
    # The black ground around the head becomes clear. It is found from the
    # edge inwards, so the black lines of the face stay.
    dark = Image.new("L", (w + 2, h + 2), 255)
    dark.paste(head.convert("RGB").point(lambda v: v).convert("L").point(lambda v: 255 if v < 40 else 0), (1, 1))
    ImageDraw.floodfill(dark, (0, 0), 128)
    ground = dark.crop((1, 1, w + 1, h + 1)).point(lambda v: 0 if v == 128 else 255)
    head.putalpha(ground)
    return head.crop(ground.getbbox())


def enlarge(head: Image.Image, factor: int) -> Image.Image:
    return head.resize((head.width * factor, head.height * factor), Image.NEAREST)


def centred(canvas: Image.Image, head: Image.Image) -> Image.Image:
    canvas.alpha_composite(head, ((canvas.width - head.width) // 2, (canvas.height - head.height) // 2))
    return canvas


def on_plate(head: Image.Image) -> Image.Image:
    icon = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    inset = (CANVAS - PLATE) // 2
    # The plate is drawn four times as large and reduced, so its corners are smooth.
    big = Image.new("L", (PLATE * 4, PLATE * 4), 0)
    ImageDraw.Draw(big).rounded_rectangle((0, 0, PLATE * 4 - 1, PLATE * 4 - 1), RADIUS * 4, fill=255)
    plate = Image.new("RGBA", (PLATE, PLATE), INK)
    plate.putalpha(big.resize((PLATE, PLATE), Image.LANCZOS))
    icon.alpha_composite(plate, (inset, inset))
    return centred(icon, enlarge(head, 3))


def bare(head: Image.Image) -> Image.Image:
    return centred(Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0)), enlarge(head, 4))


if __name__ == "__main__":
    if len(sys.argv) > 1:
        cut_head(Path(sys.argv[1])).save(HERE / "widi-head.png")
    head = Image.open(HERE / "widi-head.png").convert("RGBA")
    on_plate(head).save(HERE / "icon-source.png")
    bare(head).save(HERE / "icon-source-bare.png")
