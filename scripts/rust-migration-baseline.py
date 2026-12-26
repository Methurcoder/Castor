#!/usr/bin/env python3
"""Record deterministic outputs, timings and peak memory for the Rust migration.

Runs the release CLI tools from one build of this repository on ten read-only
cut-out pictures from the local image corpus. Outputs and full summaries stay
outside Git (--out); the summaries are reduced to hashes and numbers for the
checked-in baseline table.

    python3 scripts/rust-migration-baseline.py --label 14d2755 \
        --images /path/to/cutouts --out /path/outside/repo/baseline-14d2755
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
IMAGE_DIR = None

# Ten mixed cut-outs (standing, sitting, chibi, animal ears, long hair). The
# dataset is read-only and lives outside this repository.
BASELINE_IMAGES = [
    ("00003", "train-00000-of-00042_00003.png"),
    ("00012", "train-00000-of-00042_00012.png"),
    ("00019", "train-00016-of-00042_00019.png"),
    ("00027", "train-00020-of-00042_00027.png"),
    ("00040", "train-00007-of-00042_00040.png"),
    ("00118", "train-00030-of-00042_00118.png"),
    ("00155", "train-00011-of-00042_00155.png"),
    ("00230", "train-00013-of-00042_00230.png"),
    ("00280", "train-00022-of-00042_00280.png"),
    ("00301", "train-00008-of-00042_00301.png"),
]
SNAPSHOT_MODES = ["pose-20-10", "pose-0-0-eyes-0", "gaze-1-0", "gif"]


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run_once(command: list[str], cwd: Path) -> tuple[float, int | None, int | None, str]:
    started = time.perf_counter()
    proc = subprocess.run(["/usr/bin/time", "-l", *command], cwd=cwd,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    elapsed = time.perf_counter() - started
    output = proc.stdout + proc.stderr
    if proc.returncode != 0:
        raise RuntimeError(f"{' '.join(command)} failed ({proc.returncode}): {output[-2000:]}")
    rss = re.search(r"(\d+)\s+maximum resident set size", output)
    footprint = re.search(r"(\d+)\s+peak memory footprint", output)
    return elapsed * 1000, int(rss.group(1)) if rss else None, int(footprint.group(1)) if footprint else None, output


def measure(label: str, command_factory, output_path_factory, repeat: int, out_root: Path,
            work_dir: Path, saved_out: Path | None = None) -> dict:
    """Run one command `repeat` times. Each run gets a fresh output directory."""
    hashes = []
    times_ms = []
    rss_values = []
    footprint_values = []
    for run in range(repeat):
        run_dir = work_dir / f"run-{run}"
        if run_dir.exists():
            shutil.rmtree(run_dir)
        run_dir.mkdir(parents=True)
        command = command_factory(run_dir)
        output_path = output_path_factory(run_dir)
        elapsed, rss, footprint, output = run_once(command, work_dir)
        if not output_path.is_file():
            raise RuntimeError(f"missing output {output_path} for {label}; stdout={output[-1000:]}")
        hashes.append(sha256(output_path))
        times_ms.append(elapsed)
        if rss is not None:
            rss_values.append(rss)
        if footprint is not None:
            footprint_values.append(footprint)
        if saved_out is not None and run == 0:
            saved_out.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(output_path, saved_out)
        shutil.rmtree(run_dir)
    result = {
        "sha256": hashes[0],
        "stable": len(set(hashes)) == 1,
        "run_sha256": hashes,
        "run_ms": [round(v, 3) for v in times_ms],
        "median_ms": round(statistics.median(times_ms), 3),
    }
    if rss_values:
        result["median_maxrss_bytes"] = int(statistics.median(rss_values))
    if footprint_values:
        result["median_peak_footprint_bytes"] = int(statistics.median(footprint_values))
    if saved_out is not None:
        result["saved_output"] = str(saved_out)
    return result


def main() -> None:
    global IMAGE_DIR
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", type=Path, default=ROOT)
    parser.add_argument("--images", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="Fresh output folder outside the repository")
    parser.add_argument("--label", required=True)
    parser.add_argument("--repeat", type=int, default=5)
    parser.add_argument("--bin-dir", type=Path,
                        help="Folder holding pet-rig, pet-snapshot and arils-motion-eval "
                             "(defaults to the release build folders in --repo)")
    args = parser.parse_args()
    repo = args.repo.resolve()
    out = args.out.resolve()
    if repo in out.parents or out == repo:
        raise SystemExit("--out must be outside the repository")
    if out.exists():
        raise SystemExit(f"--out already exists: {out}")
    if not args.images.is_dir():
        raise SystemExit(f"images folder missing: {args.images}")
    image_dir = args.images.resolve()
    IMAGE_DIR = image_dir
    if args.bin_dir:
        bin_dir = args.bin_dir.resolve()
        rig_bin = bin_dir / "pet-rig"
        snapshot_bin = bin_dir / "pet-snapshot"
        motion_bin = bin_dir / "arils-motion-eval"
    else:
        rig_bin = repo / "CastorDesktop/.build/release/pet-rig"
        snapshot_bin = repo / "CastorDesktop/.build/release/pet-snapshot"
        motion_bin = repo / "Arils/.build/release/arils-motion-eval"
    for binary in (rig_bin, snapshot_bin, motion_bin):
        if not binary.is_file():
            raise SystemExit(f"missing release binary: {binary}")
    out.mkdir(parents=True)
    work_root = out / "work"
    work_root.mkdir()
    summary: dict = {"label": args.label, "repeat": args.repeat, "images": {}}

    # Motion evaluation has no image input; measure it once.
    motion_work = work_root / "motion"
    motion_work.mkdir()
    motion_out = out / "outputs" / "motion"
    motion_out.mkdir(parents=True)
    motion_state = {"saved": None}

    def motion_cmd(_run_dir: Path) -> list[str]:
        return [str(motion_bin), "--json", str(motion_state["saved"])]

    def motion_path(_run_dir: Path) -> Path:
        return motion_state["saved"]

    motion_runs = []
    motion_hashes = []
    motion_times = []
    motion_rss = []
    motion_fp = []
    for _ in range(args.repeat):
        target = motion_out / "out.json"
        if target.exists():
            target.unlink()
        motion_state["saved"] = target
        elapsed, rss, fp, _ = run_once(motion_cmd(motion_work), motion_work)
        motion_hashes.append(sha256(target))
        motion_times.append(elapsed)
        if rss is not None: motion_rss.append(rss)
        if fp is not None: motion_fp.append(fp)
    summary["motion"] = {
        "sha256": motion_hashes[0], "stable": len(set(motion_hashes)) == 1,
        "run_sha256": motion_hashes, "run_ms": [round(v, 3) for v in motion_times],
        "median_ms": round(statistics.median(motion_times), 3),
        "median_maxrss_bytes": int(statistics.median(motion_rss)) if motion_rss else None,
        "median_peak_footprint_bytes": int(statistics.median(motion_fp)) if motion_fp else None,
        "saved_output": str(motion_out / "out.json"),
    }

    for image_id, filename in BASELINE_IMAGES:
        image = image_dir / filename
        if not image.is_file():
            raise SystemExit(f"missing baseline image: {image}")
        image_out = out / "outputs" / image_id
        work_dir = work_root / image_id
        work_dir.mkdir(parents=True)
        summary["images"][image_id] = {"source": filename, "modes": {}}

        # pet-rig: create the character archive.
        archive_dir = work_dir / "rig"
        archive_dir.mkdir()

        def rig_cmd(run_dir: Path) -> list[str]:
            return [str(rig_bin), str(image), str(run_dir / "character.arils")]

        def rig_path(run_dir: Path) -> Path:
            return run_dir / "character.arils"

        archive = image_out / "character.arils"
        rig_result = measure("rig", rig_cmd, rig_path, args.repeat, out, archive_dir, saved_out=archive)
        summary["images"][image_id]["modes"]["rig"] = rig_result
        if not archive.is_file():
            raise RuntimeError(f"missing saved archive for {image_id}")

        for mode in SNAPSHOT_MODES:
            mode_dir = work_dir / mode
            mode_dir.mkdir()
            suffix = "gif" if mode == "gif" else "ppm"
            extra = {
                "pose-20-10": ["--pose", "20", "10"],
                "pose-0-0-eyes-0": ["--pose", "0", "0", "--eyes", "0"],
                "gaze-1-0": ["--gaze", "1", "0"],
                "gif": ["--gif"],
            }[mode]

            def snap_cmd(run_dir: Path, extra=extra) -> list[str]:
                return [str(snapshot_bin), str(archive), str(run_dir / "out"), "260", "340", *extra]

            def snap_path(run_dir: Path) -> Path:
                return run_dir / f"out.{suffix}"

            target = image_out / f"{mode}.{suffix}"
            result = measure(mode, snap_cmd, snap_path, args.repeat, out, mode_dir, saved_out=target)
            summary["images"][image_id]["modes"][mode] = result
            shutil.rmtree(mode_dir)
        shutil.rmtree(work_dir)

    (out / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")
    print(json.dumps({"label": args.label, "out": str(out), "summary": str(out / "summary.json")}, ensure_ascii=False))
    print("motion", summary["motion"]["sha256"], summary["motion"]["stable"], summary["motion"]["median_ms"])
    for image_id, info in summary["images"].items():
        parts = []
        for mode, result in info["modes"].items():
            parts.append(f"{mode}:{result['sha256'][:12]}{'' if result['stable'] else '!'} {result['median_ms']:.0f}ms")
        print(image_id, " | ".join(parts))


if __name__ == "__main__":
    main()
