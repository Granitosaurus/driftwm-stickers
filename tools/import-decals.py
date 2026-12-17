#!/usr/bin/env python3
"""import-decals: carry stickers placed with the old compositor decals over to widget stickers.

    import-decals.py [--decals FILE] [--registry FILE] [--dry-run]

The decal version of driftwm-stickers kept its stickers in driftwm's own state file
(~/.local/state/driftwm/decals.json). The widget version keeps them in
~/.local/state/driftwm-stickers/placed.json and `driftwm-stickers restore` opens them.
This converts one into the other:

  * a decal's `position` is the image's centre in the Y-up canvas coordinates that
    `driftwm msg move` takes, so it is copied as it is;
  * a decal was drawn at (pixel size x `scale`), so the sticker's longest side is
    round(longest pixel side x scale);
  * `flip` carries over.

Stickers whose image is gone are listed and skipped. Nothing is written over an existing
registry, and the decals file is never touched.
"""
import argparse
import json
import os
import struct
import sys
from pathlib import Path


def image_size(path):
    """(width, height) of a PNG or JPEG, read from the header; None if it is neither."""
    with open(path, "rb") as f:
        head = f.read(26)
        if head[:8] == b"\x89PNG\r\n\x1a\n":
            return struct.unpack(">II", head[16:24])
        if head[:2] != b"\xff\xd8":
            return None
        f.seek(2)
        while True:
            marker = f.read(2)
            if len(marker) < 2 or marker[0] != 0xFF:
                return None
            if marker[1] in (0xD8, 0x01) or 0xD0 <= marker[1] <= 0xD7:
                continue
            (length,) = struct.unpack(">H", f.read(2))
            if marker[1] in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                h, w = struct.unpack(">HH", f.read(5)[1:5])
                return (w, h)
            f.seek(length - 2, 1)


def sticker_name(path, user_dir):
    """The name the menu gives this file, so `restore` can find it again if it moves."""
    try:
        rel = Path(path).relative_to(user_dir)
    except ValueError:
        return None
    return str(rel.with_suffix(""))


def main():
    state_home = Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state"))
    data_home = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share"))
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--decals", default=state_home / "driftwm/decals.json")
    ap.add_argument(
        "--registry",
        default=Path(os.environ.get("DRIFTWM_STICKERS_STATE", state_home / "driftwm-stickers")) / "placed.json",
    )
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()
    user_dir = Path(os.environ.get("DRIFTWM_STICKERS_DIR", data_home / "driftwm-stickers"))
    registry = Path(args.registry)

    decals = json.loads(Path(args.decals).read_text()).get("decals", [])
    if registry.exists() and registry.stat().st_size > 0 and not args.dry_run:
        sys.exit(f"{registry} already exists; move it away first (nothing was written)")

    placed, skipped = [], []
    for d in decals:
        path = d["path"]
        size = image_size(path) if os.path.isfile(path) else None
        if size is None:
            skipped.append(path)
            continue
        longest = max(1, round(max(size) * d["scale"]))
        placed.append(
            {
                "id": f"decal{d['id']}",
                "name": sticker_name(path, user_dir),
                "file": path,
                "x": round(d["position"][0]),
                "y": round(d["position"][1]),
                "size": longest,
                "flip": bool(d.get("flip", False)),
            }
        )

    print(f"{len(placed)} of {len(decals)} stickers converted")
    for p in placed:
        print(f"  {Path(p['file']).name:32} at {p['x']:>7} {p['y']:>7}  longest side {p['size']:>4}{'  flipped' if p['flip'] else ''}")
    for s in skipped:
        print(f"  skipped (image missing or unreadable): {s}", file=sys.stderr)
    if args.dry_run:
        print("dry run: nothing written")
        return
    registry.parent.mkdir(parents=True, exist_ok=True)
    registry.write_text(json.dumps(placed, indent=2) + "\n")
    print(f"wrote {registry}")


if __name__ == "__main__":
    main()
