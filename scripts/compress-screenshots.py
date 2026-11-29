#!/usr/bin/env python3
"""Shrink README screenshots in place: downscale to at most 2000 px wide, then
quantize to a 256-colour palette (UI screenshots have few colours), keeping each
PNG under the size budget. Usage: compress-screenshots.py <dir> [max_kb]."""

import sys
from pathlib import Path

from PIL import Image

MAX_WIDTH = 2000


def compress(path: Path, max_kb: int) -> tuple[int, bool]:
    """Returns (size in bytes, whether it fits the budget)."""
    img = Image.open(path).convert("RGB")
    width = min(img.width, MAX_WIDTH)
    while True:
        scaled = img if width == img.width else img.resize((width, round(img.height * width / img.width)), Image.LANCZOS)
        scaled.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).save(path, optimize=True)
        size = path.stat().st_size
        if size <= max_kb * 1024:
            return size, True
        if width <= 1000:
            return size, False
        width = int(width * 0.85)


def main() -> None:
    folder = Path(sys.argv[1])
    max_kb = int(sys.argv[2]) if len(sys.argv) > 2 else 400
    over = []
    for png in sorted(folder.glob("*.png")):
        size, ok = compress(png, max_kb)
        print(f"{png.name}: {size // 1024} KB" + ("" if ok else f" (over the {max_kb} KB budget even at 1000 px wide)"))
        if not ok:
            over.append(png.name)
    if over:
        sys.exit(f"{len(over)} screenshot(s) over budget: {', '.join(over)}")


if __name__ == "__main__":
    main()
