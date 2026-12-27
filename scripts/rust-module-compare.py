#!/usr/bin/env python3
"""Compare each Rust core module against the all-Swift core on real inputs.

Builds (or uses) Release binaries compiled with `-DCASTOR_RUST_COMPARE`, so a
Release build can still select modules with `CASTOR_RUST_MODULES=<module>`.
The all-off baseline runs with `CASTOR_RUST_MODULES=` (empty) and each module
label runs with exactly that module. Outputs, frame counts and the per-module
Rust/fallback counters printed by the developer tools are checked.

    python3 scripts/rust-module-compare.py --images /path/to/cutouts --out /outside/repo/run
    python3 scripts/rust-module-compare.py --images ... --out ... --modules raster --jobs 5

The requested modules are validated against the CoreModule cases parsed from
Arils/Sources/ArilsCore/Math/CoreBackend.swift, so phase-3 names work as soon
as they exist. With no --modules argument the approved six modules are
compared; --modules all selects every CoreModule case. Ten flat-backdrop
variants of the baseline cut-outs are generated inside --out and compared as
ordinary rig outputs; a "subject not found" refusal on both sides counts as
the same result.

Exit status: 0 when every requested module matched the all-off baseline with
no fallback; 1 when anything differed or a check failed.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
import os
import re
import shutil
import statistics
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APPROVED_MODULES = ["gif", "spring", "sway", "deformation", "raster", "motion"]
FLAT_BACKDROP_RGB = (158, 199, 219)  # same sRGB fill as RigReal's onBackdrop
SUBJECT_NOT_FOUND_MARKERS = ("キャラクターを切り抜けませんでした", "subjectNotFound")

# Same ten read-only cut-outs as scripts/rust-migration-baseline.py.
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
GIF_IMAGES = ["00003", "00040", "00118"]
TUG_IMAGE = "00040"
PET_IMAGE = "00118"
EXPECTED_TUG_FRAMES = 66
EXPECTED_PET_FRAMES = 90
SNAPSHOT_MODES = {
    "pose-20-10": ["--pose", "20", "10"],
    "pose-0-0-eyes-0.2": ["--pose", "0", "0", "--eyes", "0.2"],
    "pose-0-0-eyes-0": ["--pose", "0", "0", "--eyes", "0"],
    "gaze-1-0": ["--gaze", "1", "0"],
    "pose-20-10-wide": ["--pose", "20", "10", "--wide-head"],
    "pose-m20-m10": ["--pose", "-20", "-10"],
}
ACTIVITY = re.compile(r"^rust-core: ([A-Za-z0-9_]+) rust=(\d+) fallback=(\d+)$", re.M)

def read_core_modules(repo: Path) -> list[str]:
    """CoreModule cases in declaration order; new phase-3 names need no edit here."""
    text = (repo / "Arils/Sources/ArilsCore/Math/CoreBackend.swift").read_text()
    block = re.search(r"public enum CoreModule[^{]*\{(.*?)\n\}", text, re.S)
    if not block:
        return list(APPROVED_MODULES)
    cases: list[str] = []
    for line in block.group(1).splitlines():
        line = line.strip()
        if line.startswith("case "):
            cases += [name.strip() for name in line[5:].split(",") if name.strip()]
    return cases


def _read_rgba_png(path: Path) -> tuple[int, int, list[bytearray]]:
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, width, height = 8, bytearray(), None, None
    while pos < len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        kind = data[pos + 4:pos + 8]
        chunk = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlace = struct.unpack(">IIBBBBB", chunk)
            if depth != 8 or color != 6 or interlace != 0:
                raise ValueError("only 8-bit non-interlaced RGBA PNGs are supported")
        elif kind == b"IDAT":
            idat += chunk
        elif kind == b"IEND":
            break
    if width is None or height is None:
        raise ValueError("missing IHDR")
    raw = zlib.decompress(bytes(idat))
    stride, bpp = width * 4, 4
    rows, previous, pos = [], bytearray(stride), 0
    for _ in range(height):
        filter_type = raw[pos]
        pos += 1
        current = bytearray(raw[pos:pos + stride])
        pos += stride
        if filter_type == 1:
            for i in range(bpp, stride):
                current[i] = (current[i] + current[i - bpp]) & 255
        elif filter_type == 2:
            for i in range(stride):
                current[i] = (current[i] + previous[i]) & 255
        elif filter_type == 3:
            for i in range(stride):
                left = current[i - bpp] if i >= bpp else 0
                current[i] = (current[i] + ((left + previous[i]) >> 1)) & 255
        elif filter_type == 4:
            for i in range(stride):
                left = current[i - bpp] if i >= bpp else 0
                up = previous[i]
                corner = previous[i - bpp] if i >= bpp else 0
                estimate = left + up - corner
                pa, pb, pc = abs(estimate - left), abs(estimate - up), abs(estimate - corner)
                predictor = left if pa <= pb and pa <= pc else (up if pb <= pc else corner)
                current[i] = (current[i] + predictor) & 255
        elif filter_type != 0:
            raise ValueError(f"unknown PNG filter {filter_type}")
        rows.append(current)
        previous = current
    return width, height, rows


def _write_rgba_png(path: Path, width: int, height: int, rows: list[bytearray]) -> None:
    def chunk(kind: bytes, payload: bytes) -> bytes:
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload) & 0xffffffff)
    raw = b"".join(b"\x00" + bytes(row) for row in rows)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 6))
        + chunk(b"IEND", b"")
    )


def make_flat_backdrop(source: Path, destination: Path) -> None:
    """Composite a cut-out over a plain coloured backdrop, without Pillow."""
    width, height, rows = _read_rgba_png(source)
    red, green, blue = FLAT_BACKDROP_RGB
    flat: list[bytearray] = []
    for row in rows:
        out = bytearray(len(row))
        for i in range(0, len(row), 4):
            alpha = row[i + 3]
            inverse = 255 - alpha
            out[i] = (row[i] * alpha + red * inverse + 127) // 255
            out[i + 1] = (row[i + 1] * alpha + green * inverse + 127) // 255
            out[i + 2] = (row[i + 2] * alpha + blue * inverse + 127) // 255
            out[i + 3] = 255
        flat.append(out)
    destination.parent.mkdir(parents=True, exist_ok=True)
    _write_rgba_png(destination, width, height, flat)


def refusal_reason(text: str) -> str | None:
    if any(marker in text for marker in SUBJECT_NOT_FOUND_MARKERS):
        return "subjectNotFound"
    return None


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def hash_tree(directory: Path) -> dict[str, str]:
    return {
        str(path.relative_to(directory)): sha256(path)
        for path in sorted(directory.rglob("*"))
        if path.is_file()
    }


def build_compare_binaries(repo: Path, out: Path) -> Path:
    library_names = ("castor_core.lib",) if sys.platform == "win32" else ("libcastor_core.a",)
    if not any((repo / "Arils/Sources/CCastorCore/lib" / name).is_file() for name in library_names):
        raise SystemExit("Rust static library is not staged; run: RUSTUP_TOOLCHAIN=stable python3 scripts/build-castor-core-rs.py")
    env = os.environ.copy()
    env["CASTOR_RUST_CORE"] = "1"
    scratch_arils = out / "build" / "arils"
    scratch_desktop = out / "build" / "desktop"
    flag = ["-Xswiftc", "-DCASTOR_RUST_COMPARE"]
    log = out / "build" / "build.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    commands = [
        (scratch_arils, ["swift", "build", "--package-path", str(repo / "Arils"), "--scratch-path", str(scratch_arils),
                         "-c", "release", "--product", "arils-motion-eval", *flag]),
        (scratch_desktop, ["swift", "build", "--package-path", str(repo / "CastorDesktop"), "--scratch-path", str(scratch_desktop),
                           "-c", "release", "--product", "pet-rig", *flag]),
        (scratch_desktop, ["swift", "build", "--package-path", str(repo / "CastorDesktop"), "--scratch-path", str(scratch_desktop),
                           "-c", "release", "--product", "pet-snapshot", *flag]),
    ]
    with log.open("w") as handle:
        for _, command in commands:
            handle.write("$ " + " ".join(command) + "\n")
            handle.flush()
            subprocess.run(command, check=True, env=env, stdout=handle, stderr=subprocess.STDOUT)
    bins = out / "bin"
    bins.mkdir(parents=True, exist_ok=True)
    for scratch, triple in ((scratch_arils, "arils-motion-eval"), (scratch_desktop, "pet-rig"), (scratch_desktop, "pet-snapshot")):
        shown = subprocess.check_output(
            ["swift", "build", "--package-path", str(repo / ("Arils" if scratch == scratch_arils else "CastorDesktop")),
             "--scratch-path", str(scratch), "-c", "release", "--show-bin-path"], text=True, env=env).strip()
        built = Path(shown) / (triple + (".exe" if sys.platform == "win32" else ""))
        if not built.is_file():
            raise SystemExit(f"missing built tool: {built}")
        target = bins / (triple + (".exe" if sys.platform == "win32" else ""))
        shutil.copy2(built, target)
    return bins


def parse_activity(text: str) -> dict[str, dict[str, int]]:
    counts: dict[str, dict[str, int]] = {}
    for module, rust, fallback in ACTIVITY.findall(text):
        entry = counts.setdefault(module, {"rust": 0, "fallback": 0})
        entry["rust"] += int(rust)
        entry["fallback"] += int(fallback)
    return counts


def command_specs() -> list[dict]:
    specs: list[dict] = []
    for image_id, filename in BASELINE_IMAGES:
        specs.append({"id": f"rig/{image_id}", "phase": 0, "image": image_id, "filename": filename, "kind": "rig"})
        specs.append({"id": f"flat-rig/{image_id}", "phase": 0, "image": image_id, "filename": filename,
                      "kind": "rig", "flat": True})
    for image_id, _ in BASELINE_IMAGES:
        for mode, flags in SNAPSHOT_MODES.items():
            specs.append({"id": f"{mode}/{image_id}", "phase": 1, "image": image_id, "mode": mode, "flags": flags, "kind": "snapshot"})
    for image_id in GIF_IMAGES:
        specs.append({"id": f"gif/{image_id}", "phase": 1, "image": image_id, "kind": "gif", "look": False})
        specs.append({"id": f"gif-look-around/{image_id}", "phase": 1, "image": image_id, "kind": "gif", "look": True})
    specs.append({"id": "tug/00040", "phase": 1, "image": TUG_IMAGE, "kind": "tug"})
    specs.append({"id": "pet/00118", "phase": 1, "image": PET_IMAGE, "kind": "pet"})
    specs.append({"id": "motion", "phase": 1, "kind": "motion"})
    return specs


def tool_name(name: str) -> str:
    return name + (".exe" if sys.platform == "win32" else "")


def run_label(label: str, bins: Path, out: Path, images_dir: Path, jobs: int, module_env: str | None) -> dict:
    """Run every command for one label. `module_env` is None to leave the env unset."""
    label_root = out / "runs" / label
    if label_root.exists():
        shutil.rmtree(label_root)
    label_root.mkdir(parents=True)
    env = os.environ.copy()
    env["CASTOR_RUST_CORE"] = "1"
    env.pop("CASTOR_RASTER_BACKEND", None)
    env.pop("CASTOR_GIF_VALIDATION_DIR", None)
    if module_env is None:
        env.pop("CASTOR_RUST_MODULES", None)
    else:
        env["CASTOR_RUST_MODULES"] = module_env
    specs = command_specs()
    results: dict[str, dict] = {}
    activity: dict[str, dict[str, int]] = {}

    def execute(spec: dict) -> tuple[str, dict]:
        command_dir = label_root / spec["id"]
        command_dir.mkdir(parents=True, exist_ok=True)
        if spec["kind"] == "rig":
            out_file = command_dir / "character.arils"
            source = (out / "flat-inputs" / f"{spec['image']}.png") if spec.get("flat") else (images_dir / spec["filename"])
            cmd = [str(bins / tool_name("pet-rig")), str(source), str(out_file)]
        elif spec["kind"] == "snapshot":
            archive = label_root / f"rig/{spec['image']}/character.arils"
            cmd = [str(bins / tool_name("pet-snapshot")), str(archive), str(command_dir / "out"), "260", "340", *spec["flags"]]
        elif spec["kind"] == "gif":
            archive = label_root / f"rig/{spec['image']}/character.arils"
            cmd = [str(bins / tool_name("pet-snapshot")), str(archive), str(command_dir / "gif"), "260", "340", "--gif"]
            if spec["look"]:
                cmd.append("--look-around")
        elif spec["kind"] == "tug":
            archive = label_root / f"rig/{spec['image']}/character.arils"
            frames = command_dir / "frames"
            cmd = [str(bins / tool_name("pet-rig")), "--tug", str(archive), str(frames), "--at", "512,760"]
        elif spec["kind"] == "pet":
            archive = label_root / f"rig/{spec['image']}/character.arils"
            frames = command_dir / "frames"
            cmd = [str(bins / tool_name("pet-rig")), "--pet", str(archive), str(frames)]
        elif spec["kind"] == "motion":
            json_file = command_dir / "out.json"
            cmd = [str(bins / tool_name("arils-motion-eval")), "--json", str(json_file)]
        else:
            raise AssertionError(spec["kind"])
        started = time.perf_counter()
        time_bin = "/usr/bin/time" if Path("/usr/bin/time").is_file() else None
        full = [time_bin, "-l", *cmd] if time_bin else cmd
        proc = subprocess.run(full, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        elapsed = (time.perf_counter() - started) * 1000
        rss_match = re.search(r"(\d+)\s+maximum resident set size", proc.stderr)
        peak_rss = int(rss_match.group(1)) if rss_match else None
        counts = parse_activity(proc.stderr)
        refusal = None
        if proc.returncode != 0:
            # The time -l output is noise in error reports; keep the tool text.
            error_text = "\n".join(line for line in (proc.stdout + "\n" + proc.stderr).splitlines()
                                   if "rust-core:" not in line and "maximum resident set size" not in line
                                   and "peak memory footprint" not in line and not line.strip().startswith("0.0"))
            refusal = refusal_reason(proc.stdout + "\n" + proc.stderr)
        else:
            error_text = ""
        files = hash_tree(command_dir)
        error = None
        if proc.returncode != 0 and refusal is None:
            error = f"exit {proc.returncode}: {error_text.strip()[-300:]}"
        if spec["kind"] in ("tug", "pet") and refusal is None:
            count = sum(1 for name in files if name.endswith(".png"))
            expected = EXPECTED_TUG_FRAMES if spec["kind"] == "tug" else EXPECTED_PET_FRAMES
            if count != expected:
                error = (error + "; " if error else "") + f"produced {count} frames, expected {expected}"
        return spec["id"], {
            "files": files, "ms": elapsed, "rss": peak_rss, "activity": counts, "error": error,
            "refusal": refusal, "stdout_tail": proc.stdout[-400:], "stderr_tail": proc.stderr[-400:],
        }

    for phase in (0, 1):
        phase_specs = [spec for spec in specs if spec["phase"] == phase]
        with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
            futures = [pool.submit(execute, spec) for spec in phase_specs]
            for future in concurrent.futures.as_completed(futures):
                key, value = future.result()
                results[key] = value
                for module, counts in value["activity"].items():
                    target = activity.setdefault(module, {"rust": 0, "fallback": 0})
                    target["rust"] += counts["rust"]
                    target["fallback"] += counts["fallback"]
    times = [entry["ms"] for entry in results.values()]
    rss_values = [entry["rss"] for entry in results.values() if entry["rss"] is not None]
    return {
        "label": label,
        "activity": activity,
        "ms_median": round(statistics.median(times), 1),
        "ms_total": round(sum(times), 1),
        "peak_rss_bytes": max(rss_values) if rss_values else None,
        "median_rss_bytes": int(statistics.median(rss_values)) if rss_values else None,
        "commands": {key: {"files": value["files"], "ms": round(value["ms"], 1), "rss": value["rss"],
                           "activity": value["activity"], "error": value["error"], "refusal": value["refusal"]}
                     for key, value in sorted(results.items())},
    }


def compare_outputs(baseline: dict, candidate: dict) -> list[str]:
    problems = []
    keys = sorted(set(baseline["commands"]) | set(candidate["commands"]))
    for key in keys:
        left_entry = baseline["commands"].get(key, {})
        right_entry = candidate["commands"].get(key, {})
        if left_entry.get("error"):
            problems.append(f"{key}: baseline failed: {left_entry['error']}")
        if right_entry.get("error"):
            problems.append(f"{key}: candidate failed: {right_entry['error']}")
        left_refusal = left_entry.get("refusal")
        right_refusal = right_entry.get("refusal")
        if left_refusal != right_refusal:
            problems.append(f"{key}: refusal differs (baseline {left_refusal}, candidate {right_refusal})")
        left = left_entry.get("files")
        right = right_entry.get("files")
        if left is None or right is None:
            problems.append(f"{key}: missing on one side")
            continue
        if left != right:
            differing = sorted(set(left) ^ set(right))
            differing += sorted(name for name in set(left) & set(right) if left[name] != right[name])
            problems.append(f"{key}: differs in {len(differing)} file(s), first {differing[:3]}")
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", type=Path, default=ROOT)
    parser.add_argument("--images", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="Fresh output folder outside the repository")
    parser.add_argument("--modules", default=None,
                        help="Comma-separated modules, 'all' for every CoreModule case, or 'default' to run an "
                             "already enabled build without env override (requires --baseline-bin-dir built with "
                             "CASTOR_RUST_COMPARE); default: APPROVED_MODULES")
    parser.add_argument("--jobs", type=int, default=5, help="Parallel commands (1...5)")
    parser.add_argument("--bin-dir", type=Path, help="Use these Release tools instead of building COMPARE tools")
    parser.add_argument("--baseline-bin-dir", type=Path, help="Tools for the all-off baseline (default: --bin-dir or built tools)")
    args = parser.parse_args()
    repo = args.repo.resolve()
    out = args.out.resolve()
    if repo in out.parents or out == repo:
        raise SystemExit("--out must be outside the repository")
    if out.exists():
        raise SystemExit(f"--out already exists: {out}")
    if not args.images.is_dir():
        raise SystemExit(f"images folder missing: {args.images}")
    jobs = max(1, min(5, args.jobs))
    if jobs != args.jobs:
        raise SystemExit("--jobs must be between 1 and 5")
    known_modules = read_core_modules(repo)
    raw_modules = args.modules if args.modules is not None else ",".join(APPROVED_MODULES)
    if raw_modules.strip() == "all":
        modules = list(known_modules)
    else:
        modules = [item.strip() for item in raw_modules.split(",") if item.strip()]
    if not modules:
        raise SystemExit("no modules requested")
    unknown = [module for module in modules if module not in ("default",) and module not in known_modules]
    if unknown:
        raise SystemExit(f"unknown module(s): {unknown}; known CoreModule cases: {', '.join(known_modules)}")
    out.mkdir(parents=True)
    images_dir = args.images.resolve()
    flat_inputs = out / "flat-inputs"
    flat_inputs.mkdir()
    for image_id, filename in BASELINE_IMAGES:
        source = images_dir / filename
        if not source.is_file():
            raise SystemExit(f"missing baseline image: {source}")
        try:
            make_flat_backdrop(source, flat_inputs / f"{image_id}.png")
        except Exception as error:
            raise SystemExit(f"could not prepare flat backdrop for {source}: {error}")
    if args.bin_dir:
        bin_dir = args.bin_dir.resolve()
    else:
        print("Building Release tools with -DCASTOR_RUST_COMPARE ...", flush=True)
        bin_dir = build_compare_binaries(repo, out)
    if args.baseline_bin_dir:
        baseline_bin_dir = args.baseline_bin_dir.resolve()
    elif "default" in modules:
        raise SystemExit("'default' needs --baseline-bin-dir (an all-off CASTOR_RUST_COMPARE build)")
    else:
        baseline_bin_dir = bin_dir
    for name in ("pet-rig", "pet-snapshot", "arils-motion-eval"):
        for directory in {bin_dir, baseline_bin_dir}:
            if not (directory / tool_name(name)).is_file():
                raise SystemExit(f"missing tool: {directory / tool_name(name)}")

    started = time.time()
    uptime = subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()
    print(f"Load before measuring: {uptime}", flush=True)
    print("Running all-off baseline ...", flush=True)
    baseline = run_label("all-off", baseline_bin_dir, out, images_dir, jobs, "")
    baseline_errors = {key: entry["error"] for key, entry in baseline["commands"].items() if entry.get("error")}
    if baseline_errors:
        raise SystemExit(f"all-off baseline commands failed: {baseline_errors}")
    if baseline["activity"]:
        raise SystemExit(f"all-off baseline unexpectedly reported Rust activity: {baseline['activity']}")
    report: dict = {"baseline": {"activity": baseline["activity"], "ms_median": baseline["ms_median"],
                                 "ms_total": baseline["ms_total"], "peak_rss_bytes": baseline["peak_rss_bytes"],
                                 "median_rss_bytes": baseline["median_rss_bytes"]},
                    "modules": {}, "jobs": jobs, "uptime_before": uptime,
                    "bin_dir": str(bin_dir), "baseline_bin_dir": str(baseline_bin_dir)}
    failed = False
    for module in modules:
        print(f"Running {module} ...", flush=True)
        if module == "default":
            candidate = run_label("default", bin_dir, out, images_dir, jobs, None)
        else:
            candidate = run_label(module, bin_dir, out, images_dir, jobs, module)
        differences = compare_outputs(baseline, candidate)
        activity = candidate["activity"]
        activity_problems = []
        fallback_modules = {m: counts["fallback"] for m, counts in activity.items() if counts.get("fallback", 0)}
        if fallback_modules:
            activity_problems.append(f"fallback recorded: {fallback_modules}")
        if module == "default":
            # A normal Release build (no DEBUG/CASTOR_RUST_COMPARE) has the counters
            # compiled out; when they are present (COMPARE build), require them.
            if activity and not any(counts.get("rust", 0) for counts in activity.values()):
                activity_problems.append("default build reported activity but ran no Rust module")
        else:
            if not activity:
                activity_problems.append("no Rust activity lines (not a DEBUG/CASTOR_RUST_COMPARE build?)")
            if not activity.get(module, {}).get("rust", 0):
                activity_problems.append(f"module {module} never ran in Rust: {activity}")
        status = "same" if not differences and not activity_problems else "different"
        if status != "same":
            failed = True
        report["modules"][module] = {
            "status": status,
            "differences": differences,
            "activity_problems": activity_problems,
            "activity": activity,
            "ms_median": candidate["ms_median"],
            "ms_total": candidate["ms_total"],
            "peak_rss_bytes": candidate["peak_rss_bytes"],
            "median_rss_bytes": candidate["median_rss_bytes"],
        }
        print(f"  {module}: {status}; activity={activity}; median={candidate['ms_median']} ms total={candidate['ms_total']} ms peak_rss={candidate['peak_rss_bytes']}")
        for problem in differences:
            print("    diff:", problem)
        for problem in report["modules"][module]["activity_problems"]:
            print("    activity:", problem)
    report["elapsed_s"] = round(time.time() - started, 1)
    (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print(f"Wrote {out / 'report.json'}")
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
