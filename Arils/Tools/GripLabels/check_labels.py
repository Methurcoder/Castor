#!/usr/bin/env python3
"""Audit explicit point label files only. No image decoding or ML dependencies."""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys

SCHEMA = "castor-grip-points-v1"
REGIONS = {"other", "torso", "limb", "sleeve", "hem", "hair", "face", "detail", "overlap"}
LABELS = ("free", "fixed", "unsure")
SPLITS = ("train", "dev", "test", "unassigned")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read_labels(path):
    with path.open("rb") as f:
        data = f.read(500_001)
    require(len(data) <= 500_000, "JSON が大きすぎます")
    doc = json.loads(data.decode("utf-8"))
    require(isinstance(doc, dict) and doc.get("schema") == SCHEMA, "形式が違います")
    image, group, split = doc["image"], doc["group"], doc["split"]
    require(isinstance(group, str) and re.fullmatch("[a-zA-Z0-9_-]{1,64}", group), "キャラ ID が不正です")
    require(split in SPLITS, "用途が不正です")
    w, h, digest = image["width"], image["height"], image["sha256"]
    require(type(w) is int and type(h) is int and 0 < min(w, h) and max(w, h) <= 8192
            and w * h <= 12_000_000, "画像寸法が不正です")
    require(isinstance(digest, str) and re.fullmatch("[0-9a-f]{64}", digest), "SHA-256 が不正です")
    points = doc["points"]
    require(isinstance(points, list) and 0 < len(points) <= 2000, "点数が不正です")
    seen = set()
    counts = Counter()
    for number, p in enumerate(points, 1):
        x, y, label = p["x"], p["y"], p["label"]
        require(type(x) is int and type(y) is int and 0 <= x < w and 0 <= y < h,
                f"{number} 点目が範囲外です")
        require((x, y) not in seen, f"{number} 点目の座標が重複しています")
        require(label in LABELS and p["region"] in REGIONS, f"{number} 点目の分類が不正です")
        seen.add((x, y))
        counts[label] += 1
    return digest, group, split, counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("labels", type=Path, nargs="+", help="*.grip.json")
    parser.add_argument("--ready", action="store_true", help="未割り当て、各用途の不足もエラーにする")
    args = parser.parse_args()
    images, groups = set(), {}
    totals = {s: Counter() for s in SPLITS}
    errors = []
    for path in args.labels:
        try:
            digest, group, split, counts = read_labels(path)
            require(digest not in images, "同じ画像が複数あります。最新版だけを指定してください")
            require(groups.get(group, split) == split, f"同一キャラ {group} が複数の用途に入っています")
            images.add(digest)
            groups[group] = split
            totals[split].update(counts)
            totals[split]["images"] += 1
        except (ValueError, OSError, KeyError, TypeError, RecursionError) as exc:
            errors.append(f"{path.name}  {exc}")
    print("用途  キャラ数  画像数  伸ばせる  固定  保留")
    for split, counts in totals.items():
        print(split, sum(s == split for s in groups.values()), counts["images"],
              *(counts[label] for label in LABELS))
        if args.ready:
            if split == "unassigned" and counts:
                errors.append("未割り当ての画像があります")
            if split != "unassigned" and not (counts["free"] and counts["fixed"]):
                errors.append(f"{split}  伸ばせる点と固定点が両方必要です")
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())
