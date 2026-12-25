"""Makes the WebP pictures of the page: python convert.py <folder with the PNG files> <output folder>

The folder has the files of pictures.sh and features.sh, desk.png, studio-dark.png, studio-light.png,
studio-export.png and recording.png.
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

# The page with all features
save(load("window").convert("RGB").crop((1580, 330, 2860, 1290)), "window-pick")
save(load("window-result").convert("RGB").crop((0, 0, 1024, 768)), "window-result")
save(load("scroll").convert("RGB").crop((1480, 380, 2760, 1340)), "scroll")
save(load("magnifier").convert("RGB").crop((849, 480, 1649, 1080)), "magnifier")
save(load("menu").convert("RGB").crop((0, 280, 1760, 1600)), "menu", 1280)
save(load("look").convert("RGB").crop((0, 0, 2160, 1620)), "look", 1280)
save(load("record").convert("RGB").crop((760, 400, 1720, 1120)), "record-bar")
save(load("studio-export").convert("RGB").crop((1560, 130, 2380, 745)), "export")
save(load("pins").convert("RGB"), "pins", 1920)
save(load("history").convert("RGB").crop((0, 440, 2880, 1180)), "history", 1920)
for theme in ["dark", "light"]:
    save(load(f"shortcuts-{theme}").convert("RGB"), f"shortcuts-{theme}")
    save(load(f"editor-{theme}").convert("RGB"), f"editor-{theme}", 1600)
    save(load(f"background-{theme}").convert("RGB"), f"background-{theme}", 1600)
    save(load(f"general-{theme}").convert("RGB").crop((380, 930, 1388, 1686)), f"after-{theme}")
save(load("cloud-card-dark").convert("RGB").crop((0, 1200, 560, 1620)), "link")
for name in ["Chat", "Revenue", "Chart"]:
    save(load(f"square-{name}").convert("RGB"), f"square-{name.lower()}", 720)
# The tools have one field each in the sheet of samples.html, which starts at (189, 201) in the window.
tools = ["arrow", "text", "counter", "highlighter", "box", "ellipse", "line", "pencil", "blur", "blackout", "spotlight", "curve"]
for i, name in enumerate(tools):
    x, y = 189 + i % 4 * 540, 201 + i // 4 * 330
    window = load("tools-spotlight" if name == "spotlight" else "tools").convert("RGB")
    save(window.crop((x, y, x + 540, y + 330)), f"tool-{name}", quality=88)
