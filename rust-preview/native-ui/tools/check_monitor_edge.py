"""Read-only screenshot check for an isolated light 1px PiP bottom rim.

Use a full screenshot with one row outside the monitor still visible. RECT is
left top right bottom, with right/bottom excluded, in physical screenshot pixels.
This tool never captures a screen, moves a window or edits the input image.
"""
import argparse
import json
from pathlib import Path

from PIL import Image


def bottom_rim(image, rect):
    left, top, right, bottom = rect
    if not (0 <= left < right <= image.width and 0 <= top < bottom < image.height):
        raise ValueError("RECT must include a visible row immediately below the monitor")
    if right - left < 40 or bottom - top < 8:
        raise ValueError("Monitor rectangle too small")
    pixels = image.convert("RGB")
    # Ignore only the rounded corners; a native straight rim spans this area.
    inset = min(12, (right - left) // 10)
    start, end = left + inset, right - inset
    suspects = []
    for y in range(bottom - 2, bottom):
        matched = 0
        for x in range(start, end):
            current = pixels.getpixel((x, y))
            above = pixels.getpixel((x, y - 1))
            below = pixels.getpixel((x, y + 1))
            bright = min(current) >= 180 and max(current) - min(current) <= 36
            isolated = all(max(abs(a - b) for a, b in zip(current, neighbour)) >= 24
                           for neighbour in (above, below))
            matched += bright and isolated
        fraction = matched / (end - start)
        if fraction >= 0.85:
            suspects.append({"y": y, "fraction": round(fraction, 4)})
    return {"rect": list(rect), "isolated_light_bottom_rim": bool(suspects), "rows": suspects}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--rect", type=int, nargs=4, required=True,
                        metavar=("LEFT", "TOP", "RIGHT", "BOTTOM"))
    args = parser.parse_args()
    with Image.open(args.image) as image:
        result = bottom_rim(image, args.rect)
    print(json.dumps(result, ensure_ascii=False))
    return 1 if result["isolated_light_bottom_rim"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
