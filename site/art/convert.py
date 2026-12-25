"""Makes the WebP pictures of the page: python convert.py <folder with the PNG files> <output folder>

The folder has the files of pictures.sh, desk.png, studio-dark.png, studio-light.png and
recording.png.
"""
import sys
from pathlib import Path
from PIL import Image

src, out = sys.argv[1], sys.argv[2]


def load(name):
    return Image.open(f"{src}/{name}.png")


def save(im, name, width=None, quality=84):
    if width and im.width > width:
        im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    im.save(f"{out}/{name}.webp", quality=quality, method=6)
    print(name, im.size)


save(load("desk").convert("RGB"), "desk", quality=86)
for name in ["area", "window", "recording"]:
    save(load(name).convert("RGB"), name, 1920)
for name in ["annotate", "studio", "cloud"]:
    for theme in ["dark", "light"]:
        save(load(f"{name}-{theme}").convert("RGB"), f"{name}-{theme}")
save(load("ocr").convert("RGB").crop((165, 560, 1965, 1560)), "ocr")
save(load("cards-hover-dark").convert("RGB").crop((0, 700, 1080, 1620)), "cards")
done, raw = load("result/Orders").convert("RGB"), load("Orders").convert("RGBA")
save(done, "after")
before = Image.new("RGBA", done.size, (0, 0, 0, 0))
before.paste(raw, ((done.width - raw.width) // 2, (done.height - raw.height) // 2))
save(before, "before")
save(Image.open(Path(__file__).with_name("wallpaper.png")).convert("RGB"), "wallpaper", 2200, 82)
