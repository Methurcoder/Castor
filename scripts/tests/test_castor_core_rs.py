#!/usr/bin/env python3
"""Static contract checks for the optional shared Rust core (CastorCoreRS).

These are source-level checks. The byte-for-byte backend comparisons run in
PetRuntimeTests (and the Arils test targets) with CASTOR_RUST_CORE=1 in CI.
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
RS = ROOT / "CastorCoreRS"
RUST_HEADERS = RS / "include"
STAGED_HEADERS = ROOT / "Arils" / "Sources" / "CCastorCore" / "include"
FFI = RS / "castor-ffi"
ARILS_MANIFEST = ROOT / "Arils" / "Package.swift"
DESKTOP_MANIFEST = ROOT / "CastorDesktop" / "Package.swift"
APP_BUILDER = ROOT / "scripts" / "build-castor-app.py"
BUILD_SCRIPT = ROOT / "scripts" / "build-castor-core-rs.py"


def exported_functions() -> set[str]:
    names = set()
    for source in (FFI / "src").glob("*.rs"):
        names |= set(re.findall(r'pub (?:unsafe )?extern "C" fn (\w+)', source.read_text()))
    return names


def declared_functions() -> set[str]:
    names = set()
    for header in RUST_HEADERS.glob("*.h"):
        text = re.sub(r"/\*.*?\*/", "", header.read_text(), flags=re.S)
        names |= set(re.findall(r"\b(castor_\w+)\s*\(", text))
    return names


class RustCoreContractTests(unittest.TestCase):
    def test_staged_headers_match_canonical_headers(self):
        for header in RUST_HEADERS.glob("*.h"):
            self.assertEqual(header.read_bytes(), (STAGED_HEADERS / header.name).read_bytes(), header.name)

    def test_every_export_is_declared_and_every_declaration_exported(self):
        self.assertEqual(exported_functions(), declared_functions())

    def test_only_castor_ffi_is_a_static_library(self):
        for cargo in RS.glob("*/Cargo.toml"):
            text = cargo.read_text()
            if cargo.parent == FFI:
                self.assertIn('crate-type = ["staticlib", "rlib"]', text)
                self.assertIn('name = "castor_core"', text)
            else:
                self.assertNotIn("staticlib", text, cargo)
                self.assertNotIn("no_mangle", "".join(p.read_text() for p in (cargo.parent / "src").glob("*.rs")), cargo)

    def test_no_third_party_crates(self):
        for cargo in RS.glob("*/Cargo.toml"):
            deps = cargo.read_text().split("[dependencies]")[1:] or [""]
            for line in deps[0].splitlines():
                if "=" in line and not line.startswith("["):
                    self.assertIn("path =", line, f"{cargo}: {line}")

    def test_swift_fallbacks_remain(self):
        gif = (ROOT / "CastorDesktop/Sources/PetRuntime/GIFEncoding.swift").read_text()
        self.assertIn("private struct SwiftGIFWriter", gif)
        self.assertIn("#if CASTOR_RUST_CORE", gif)
        player = (ROOT / "CastorDesktop/Sources/PetRuntime/PetPlayer.swift").read_text()
        self.assertIn("private func rasterize(", player)
        self.assertIn("#if CASTOR_RUST_CORE", player)

    def test_packages_gate_the_rust_target(self):
        arils = ARILS_MANIFEST.read_text()
        self.assertIn('Context.environment["CASTOR_RUST_CORE"] == "1"', arils)
        self.assertIn('name: "CCastorCore"', arils)
        self.assertIn("libcastor_core.a", arils)
        self.assertIn("castor_core.lib", arils)
        desktop = DESKTOP_MANIFEST.read_text()
        self.assertIn('.product(name: "CCastorCore", package: "Arils")', desktop)
        self.assertIn('.define("CASTOR_RUST_CORE")', desktop)

    def test_windows_app_builder_stages_and_enables_the_core(self):
        builder = APP_BUILDER.read_text()
        self.assertIn("build-castor-core-rs.py", builder)
        self.assertIn("CASTOR_RUST_CORE", builder)
        self.assertIn("env=build_env", builder)

    def test_build_script_stages_the_single_library(self):
        script = BUILD_SCRIPT.read_text()
        self.assertIn("libcastor_core.a", script)
        self.assertIn("castor_core.lib", script)
        self.assertIn('"-p", "castor-ffi"', script)


if __name__ == "__main__":
    unittest.main()
