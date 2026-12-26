#!/usr/bin/env python3
"""Build the shared Rust core and stage it for SwiftPM.

CastorCoreRS/castor-ffi is the only static library (castor_core); it holds
every C entry point, so the app links one copy of the Rust standard library.
This script copies the archive and the C headers into Arils/Sources/CCastorCore.
Once staged, SwiftPM and Xcode link it (CASTOR_RUST_CORE=0 opts out); without
it every target uses its Swift implementation, so no Rust toolchain is required.
Several Apple --target values are merged into one universal archive.
Source paths are remapped so the archive carries no local home directory.

This script never uploads or publishes anything.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "CastorCoreRS" / "Cargo.toml"
RUST_HEADERS = ROOT / "CastorCoreRS" / "include"
STAGE = ROOT / "Arils" / "Sources" / "CCastorCore"
STAGE_LIB = STAGE / "lib"
STAGE_HEADERS = STAGE / "include"
LIBRARY_NAMES = ("libcastor_core.a", "castor_core.lib")


def find_cargo(explicit: str | None) -> str:
    if explicit:
        return explicit
    cargo = shutil.which("cargo")
    if cargo:
        return cargo
    local = Path.home() / ".cargo" / "bin" / ("cargo.exe" if sys.platform == "win32" else "cargo")
    if local.is_file():
        return str(local)
    raise SystemExit("cargo was not found. Install Rust or pass --cargo.")


def static_library_name(target: str | None) -> str:
    if (target and "windows" in target and "msvc" in target) or (not target and sys.platform == "win32"):
        return "castor_core.lib"
    return "libcastor_core.a"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cargo", help="Path to cargo")
    parser.add_argument("--target", action="append", default=[],
                        help="Rust target triple (repeat for a universal Apple archive; defaults to the host)")
    parser.add_argument("--debug", action="store_true", help="Build the debug profile")
    args = parser.parse_args()

    cargo = find_cargo(args.cargo)
    profile = "debug" if args.debug else "release"
    targets = args.target or [None]
    if len(targets) > 1 and not all(t and "apple" in t for t in targets):
        raise SystemExit("Only Apple targets can be merged into one archive.")
    env = os.environ.copy()
    remaps = [f"--remap-path-prefix={ROOT}=/Castor"]
    home = Path.home()
    for folder, alias in ((home / ".cargo", "/cargo"), (home / ".rustup", "/rustup")):
        remaps.append(f"--remap-path-prefix={folder}={alias}")
    env["RUSTFLAGS"] = " ".join(filter(None, [env.get("RUSTFLAGS", ""), *remaps]))
    libraries = []
    for target in targets:
        command = [cargo, "build", "--manifest-path", str(MANIFEST), "-p", "castor-ffi"]
        if not args.debug:
            command.append("--release")
        if target:
            command += ["--target", target]
        subprocess.run(command, check=True, cwd=ROOT / "CastorCoreRS", env=env)
        target_root = ROOT / "CastorCoreRS" / "target"
        if target:
            target_root = target_root / target
        built = target_root / profile / static_library_name(target)
        if not built.is_file():
            raise SystemExit(f"Rust static library was not produced: {built}")
        libraries.append(built)
    library = libraries[0]
    if len(libraries) > 1:
        universal = ROOT / "CastorCoreRS" / "target" / "universal" / profile / library.name
        universal.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["lipo", "-create", *map(str, libraries), "-output", str(universal)], check=True)
        library = universal

    STAGE_LIB.mkdir(parents=True, exist_ok=True)
    for stale in LIBRARY_NAMES:
        path = STAGE_LIB / stale
        if path.exists() and path.name != library.name:
            path.unlink()
    shutil.copy2(library, STAGE_LIB / library.name)

    STAGE_HEADERS.mkdir(parents=True, exist_ok=True)
    for header in sorted(RUST_HEADERS.glob("*.h")):
        shutil.copy2(header, STAGE_HEADERS / header.name)

    print(f"Staged {library.name} in {STAGE_LIB}")
    print("SwiftPM and Xcode now link the Rust backend (set CASTOR_RUST_CORE=0 to opt out).")


if __name__ == "__main__":
    main()
