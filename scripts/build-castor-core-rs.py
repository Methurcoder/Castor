#!/usr/bin/env python3
"""Build the shared Rust core and stage it for SwiftPM.

CastorCoreRS/castor-ffi is the only static library (castor_core); it holds
every C entry point, so the app links one copy of the Rust standard library.
This script copies the archive and the C headers into Arils/Sources/CCastorCore.
SwiftPM links it only when CASTOR_RUST_CORE=1 is set; without it every target
uses its Swift implementation, so no Rust toolchain is required.

This script never uploads or publishes anything.
"""
import argparse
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
    parser.add_argument("--target", help="Rust target triple (defaults to the host)")
    parser.add_argument("--debug", action="store_true", help="Build the debug profile")
    args = parser.parse_args()

    cargo = find_cargo(args.cargo)
    profile = "debug" if args.debug else "release"
    command = [cargo, "build", "--manifest-path", str(MANIFEST), "-p", "castor-ffi"]
    if not args.debug:
        command.append("--release")
    if args.target:
        command += ["--target", args.target]
    subprocess.run(command, check=True, cwd=ROOT / "CastorCoreRS")

    target_root = ROOT / "CastorCoreRS" / "target"
    if args.target:
        target_root = target_root / args.target
    library = target_root / profile / static_library_name(args.target)
    if not library.is_file():
        raise SystemExit(f"Rust static library was not produced: {library}")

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
    print("Build Swift with CASTOR_RUST_CORE=1 to link the Rust backend.")


if __name__ == "__main__":
    main()
