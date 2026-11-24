# Draws the app icon: a periodic-table element tile.
#   python make-icon.py <out_dir> [--preview]
# Writes element-<size>.png for every size below (each size drawn on its own,
# so small sizes drop the fine print instead of shrinking it into noise).
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

# ---- the element (edit per app) ----
SYMBOL = "Ro"
NAME = "Rotae"
NUMBER = "360"
MASS = "6.2832"
TOP = (0x8a, 0x6c, 0xf0)
BOTTOM = (0x4a, 0x22, 0x80)
# ------------------------------------

FONTS = Path("C:/Windows/Fonts")
BOLD = str(FONTS / "segoeuib.ttf")
SEMI = str(FONTS / "seguisb.ttf") if (FONTS / "seguisb.ttf").exists() else BOLD
SIZES = [16, 20, 24, 30, 32, 40, 44, 48, 50, 64, 71, 89, 107, 128, 142, 150, 256, 284, 310, 512, 1024]
SS = 4  # supersampling


def font(path, px):
    return ImageFont.truetype(path, max(1, round(px)))


def text_center(d, cx, cy, s, f, fill):
    l, t, r, b = d.textbbox((0, 0), s, font=f)
    d.text((cx - (l + r) / 2, cy - (t + b) / 2), s, font=f, fill=fill)


def render(size, bleed=False):
    # bleed: full square with no margin or rounded corners, for a layer the OS masks itself
    n = size * SS
    small = size < 64
    full = size >= 256
    m = 0 if bleed else n * (0.03 if small else 0.06)          # outer margin
    w = n - 2 * m
    rad = w * (0.20 if small else 0.22)
    outer = 0 if bleed else rad

    # gradient fill, diagonal
    g = 64
    grad = Image.new("RGBA", (g, g))
    gp = grad.load()
    for y in range(g):
        for x in range(g):
            t = (x + y) / (2 * (g - 1))
            gp[x, y] = tuple(round(TOP[i] + (BOTTOM[i] - TOP[i]) * t) for i in range(3)) + (255,)
    grad = grad.resize((n, n), Image.BICUBIC)
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([m, m, n - m, n - m], outer, fill=255)
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)

    ov = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(ov)
    white = (255, 255, 255, 255)
    soft = (255, 255, 255, 200)
    cx = n / 2

    if not small:
        # inner tile outline
        i = w * 0.075
        d.rounded_rectangle([m + i, m + i, n - m - i, n - m - i], rad * 0.62,
                            outline=(255, 255, 255, 110), width=max(SS, round(w * 0.010)))

    if small:
        text_center(d, cx, m + w * 0.50, SYMBOL, font(BOLD, w * 0.60), white)
    elif not full:
        fn = font(SEMI, w * 0.15)
        d.text((m + w * 0.15, m + w * 0.13), NUMBER, font=fn, fill=soft)
        text_center(d, cx, m + w * 0.53, SYMBOL, font(BOLD, w * 0.46), white)
        text_center(d, cx, m + w * 0.79, NAME, font(SEMI, w * 0.12), soft)
    else:
        fn = font(SEMI, w * 0.11)
        d.text((m + w * 0.15, m + w * 0.13), NUMBER, font=fn, fill=soft)
        text_center(d, cx, m + w * 0.49, SYMBOL, font(BOLD, w * 0.42), white)
        text_center(d, cx, m + w * 0.725, NAME, font(SEMI, w * 0.095), white)
        text_center(d, cx, m + w * 0.815, MASS, font(SEMI, w * 0.068), (255, 255, 255, 165))

    img = Image.alpha_composite(img, ov)
    return img.resize((size, size), Image.LANCZOS)


def main():
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for s in SIZES:
        render(s).save(out / f"element-{s}.png")
    if "--preview" in sys.argv:
        show = [512, 128, 48, 32, 16]
        sheet = Image.new("RGBA", (sum(show) + 20 * len(show), 532), (240, 240, 240, 255))
        x = 10
        for s in show:
            im = Image.open(out / f"element-{s}.png")
            sheet.paste(im, (x, 10), im)
            x += s + 20
        sheet.save(out / "preview.png")


def repo(out):
    """Writes every icon file in the repo from the per-size renders in `out`."""
    root = Path(__file__).resolve().parent.parent
    px = lambda n: Image.open(out / f"element-{n}.png").convert("RGBA")
    icons = root / "src-tauri" / "icons"
    for f in icons.glob("*.png"):
        n = Image.open(f).size[0]
        px(n).save(f)
    px(32).save(icons / "tray.png")
    ico_sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    big = px(256)
    big.save(icons / "icon.ico", sizes=[(n, n) for n in ico_sizes], append_images=[px(n) for n in ico_sizes if n != 256])
    px(1024).save(icons / "icon.icns", append_images=[px(n) for n in (16, 32, 64, 128, 256, 512)])
    px(1024).save(root / "brand" / "icon.png")
    px(256).save(root / "docs" / "media" / "logo.png")
    px(128).save(root / "website" / "favicon.png")
    render(1024, bleed=True).save(root / "mac" / "Resources" / "AppIcon.icon" / "Assets" / "tile.png")


if __name__ == "__main__":
    main()
    if "--repo" in sys.argv:
        repo(Path(sys.argv[1]))
