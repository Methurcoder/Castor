#!/usr/bin/env python3
"""Static contract checks for the optional shared Rust GIF core.

These are source-level checks. The actual byte-for-byte backend comparison runs
in PetRuntimeTests with CASTOR_RUST_CORE=1 on macOS and Windows CI.
"""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
RUST_HEADER = ROOT / "CastorCoreRS" / "include" / "castor_gif.h"
SWIFT_HEADER = ROOT / "CastorDesktop" / "Sources" / "CCastorGIF" / "include" / "castor_gif.h"
RUST_LIB = ROOT / "CastorCoreRS" / "castor-gif" / "src" / "lib.rs"
RUST_FFI = ROOT / "CastorCoreRS" / "castor-gif" / "src" / "ffi.rs"
CARGO = ROOT / "CastorCoreRS" / "castor-gif" / "Cargo.toml"
SWIFT_GIF = ROOT / "CastorDesktop" / "Sources" / "PetRuntime" / "GIFEncoding.swift"
MANIFEST = ROOT / "CastorDesktop" / "Package.swift"
APP_BUILDER = ROOT / "scripts" / "build-castor-app.py"
BUILD_SCRIPT = ROOT / "scripts" / "build-castor-core-rs.py"


class RustCoreContractTests(unittest.TestCase):
    def test_checked_in_header_matches_canonical_header(self):
        self.assertEqual(RUST_HEADER.read_bytes(), SWIFT_HEADER.read_bytes())

    def test_crate_and_abi_versions_agree(self):
        cargo = CARGO.read_text()
        self.assertIn('version = "0.1.0"', cargo)
        self.assertIn('crate-type = ["staticlib", "rlib"]', cargo)
        self.assertIn(b"0.1.0\\0", RUST_FFI.read_bytes())

    def test_c_abi_surface_is_complete(self):
        header = RUST_HEADER.read_text()
        for symbol in (
            "castor_gif_writer_create",
            "castor_gif_writer_append",
            "castor_gif_writer_finish",
            "castor_gif_writer_size",
            "castor_gif_writer_destroy",
            "castor_gif_buffer_free",
            "castor_gif_core_version",
        ):
            self.assertIn(symbol, header)
            self.assertIn(symbol, RUST_FFI.read_text())

    def test_swift_fallback_is_always_available(self):
        swift = SWIFT_GIF.read_text()
        self.assertIn("private struct SwiftGIFWriter", swift)
        self.assertIn("#if CASTOR_RUST_CORE", swift)
        self.assertIn("import CCastorGIF", swift)
        self.assertIn("case swift(SwiftGIFWriter)", swift)
        self.assertIn("backend == .rust", swift)

    def test_package_gates_the_rust_target(self):
        manifest = MANIFEST.read_text()
        self.assertIn('Context.environment["CASTOR_RUST_CORE"] == "1"', manifest)
        self.assertIn('name: "CCastorGIF"', manifest)
        self.assertIn('.define("CASTOR_RUST_CORE")', manifest)
        self.assertIn("libcastor_gif.a", manifest)
        self.assertIn("castor_gif.lib", manifest)

    def test_windows_app_builder_stages_and_enables_the_core(self):
        builder = APP_BUILDER.read_text()
        self.assertIn("build-castor-core-rs.py", builder)
        self.assertIn("CASTOR_RUST_CORE", builder)
        self.assertIn("env=build_env", builder)

    def test_build_script_stages_a_platform_named_library(self):
        script = BUILD_SCRIPT.read_text()
        self.assertIn("libcastor_gif.a", script)
        self.assertIn("castor_gif.lib", script)
        self.assertIn("CCastorGIF", script)


if __name__ == "__main__":
    unittest.main()
