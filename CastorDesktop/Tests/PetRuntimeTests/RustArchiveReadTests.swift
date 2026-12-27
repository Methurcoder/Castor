#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import Foundation
import Testing
@testable import PetRuntime

private func petSourceFixture(_ name: String) throws -> Data {
    let url = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("Fixtures")
        .appendingPathComponent(name)
    return try Data(contentsOf: url)
}

private func petSourceArchiveReadActivity() -> (rust: Int, fallback: Int) {
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: archiveRead ") {
        var rust = 0
        var fallback = 0
        for field in line.split(separator: " ") {
            if field.hasPrefix("rust=") { rust = Int(field.dropFirst(5)) ?? 0 }
            if field.hasPrefix("fallback=") { fallback = Int(field.dropFirst(9)) ?? 0 }
        }
        return (rust, fallback)
    }
    return (0, 0)
}

@Suite(.serialized)
struct RustArchiveReadPetSourceTests {
    @Test func rustArchiveReadPetSourceUsesRustOnceForSamples() throws {
        for name in ["small-std.arils", "small-quality.arils",
                     "small-std-legacy-all.arils", "small-quality-legacy-all.arils"] {
            let data = try petSourceFixture(name)
            let swiftAsset = try PetSource.loadAsset(data: data, backend: .swift)
            RustCoreActivity.reset()
            let rustAsset = try PetSource.loadAsset(data: data, backend: .rust)
            #expect(try rustAsset.data() == (try swiftAsset.data()), "\(name)")
            if name.contains("quality") {
                guard case .quality = rustAsset else {
                    Issue.record("\(name): expected Quality")
                    continue
                }
            } else {
                guard case .standard = rustAsset else {
                    Issue.record("\(name): expected standard archive")
                    continue
                }
            }
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = petSourceArchiveReadActivity()
            #expect(counts.rust == 1 && counts.fallback == 0, "\(name): \(counts)")
            #endif
        }
    }

    @Test func rustArchiveReadPetSourceAutomaticUsesRustByDefault() throws {
        guard ProcessInfo.processInfo.environment["CASTOR_RUST_MODULES"] == nil else { return }
        let data = try petSourceFixture("small-std.arils")
        RustCoreActivity.reset()
        let asset = try PetSource.loadAsset(data: data)
        guard case .standard = asset else {
            Issue.record("expected standard archive")
            return
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = petSourceArchiveReadActivity()
        #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
        #endif
    }

    @Test func rustArchiveReadPetSourceDoesNotSendJSONOrXMLToRust() throws {
        for name in ["small-mac.json", "small-win.json"] {
            let data = try petSourceFixture(name)
            RustCoreActivity.reset()
            let asset = try PetSource.loadAsset(data: data, backend: .rust)
            let encoded = try asset.data()
            let swiftAsset = try PetSource.loadAsset(data: data, backend: .swift)
            #expect(encoded == (try swiftAsset.data()), "\(name)")
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = petSourceArchiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 0, "\(name): \(counts)")
            #endif
        }

        let stdData = try petSourceFixture("small-std.arils")
        let plist = try PropertyListSerialization.propertyList(from: stdData, options: [], format: nil)
        let xml = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
        #expect(!xml.starts(with: Data("bplist00".utf8)))
        RustCoreActivity.reset()
        let asset = try PetSource.loadAsset(data: xml, backend: .rust)
        guard case .standard = asset else {
            Issue.record("XML archive did not load as a single archive")
            return
        }
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = petSourceArchiveReadActivity()
        #expect(counts.rust == 0 && counts.fallback == 0)
        #endif
    }

    @Test func rustArchiveReadPetSourceFallsBackWhenRustRejectsSwiftAcceptedData() throws {
        // Integer 1 at a Float location: Swift reads it, Rust rejects it.
        let std = try petSourceFixture("small-std.arils")
        var plist = try #require(PropertyListSerialization.propertyList(
            from: std, format: nil) as? [String: Any])
        var rig = try #require(plist["rig"] as? [String: Any])
        var parts = try #require(rig["parts"] as? [Any])
        var part = try #require(parts[0] as? [String: Any])
        part["opacity"] = 1
        parts[0] = part
        rig["parts"] = parts
        plist["rig"] = rig
        let mutatedStd = try PropertyListSerialization.data(
            fromPropertyList: plist, format: .binary, options: 0)
        #expect(mutatedStd.starts(with: Data("bplist00".utf8)))
        let swiftStd = try PetSource.loadAsset(data: mutatedStd, backend: .swift)
        RustCoreActivity.reset()
        let rustStd = try PetSource.loadAsset(data: mutatedStd, backend: .rust)
        #expect(try rustStd.data() == (try swiftStd.data()))
        #if DEBUG || CASTOR_RUST_COMPARE
        var counts = petSourceArchiveReadActivity()
        #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
        #endif

        // Preferred presentation mode "$null": Swift defaults to twoD, Rust
        // rejects the null marker.
        let quality = try petSourceFixture("small-quality.arils")
        var qplist = try #require(PropertyListSerialization.propertyList(
            from: quality, format: nil) as? [String: Any])
        qplist["preferredPresentationMode"] = "$null"
        let mutatedQuality = try PropertyListSerialization.data(
            fromPropertyList: qplist, format: .binary, options: 0)
        let swiftQuality = try PetSource.loadAsset(data: mutatedQuality, backend: .swift)
        guard case .quality = swiftQuality else {
            Issue.record("expected Swift to accept the legacy-quality mutation")
            return
        }
        RustCoreActivity.reset()
        let rustQuality = try PetSource.loadAsset(data: mutatedQuality, backend: .rust)
        guard case .quality = rustQuality else {
            Issue.record("expected Rust fallback to keep Quality")
            return
        }
        #expect(try rustQuality.data() == (try swiftQuality.data()))
        #if DEBUG || CASTOR_RUST_COMPARE
        counts = petSourceArchiveReadActivity()
        #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
        #endif
    }

    @Test func rustArchiveReadPetSourceValidationAfterRustIsAuthoritative() throws {
        let quality = try petSourceFixture("small-quality.arils")
        var plist = try #require(PropertyListSerialization.propertyList(
            from: quality, format: nil) as? [String: Any])
        plist["formatVersion"] = 999
        let badVersion = try PropertyListSerialization.data(
            fromPropertyList: plist, format: .binary, options: 0)
        let swiftError: any Error
        do {
            _ = try PetSource.loadAsset(data: badVersion, backend: .swift)
            Issue.record("unsupported quality version unexpectedly loaded")
            return
        } catch {
            swiftError = error
        }
        RustCoreActivity.reset()
        do {
            _ = try PetSource.loadAsset(data: badVersion, backend: .rust)
            Issue.record("unsupported quality version unexpectedly loaded through Rust")
        } catch {
            #expect(String(describing: error) == String(describing: swiftError))
            #expect(error.localizedDescription == swiftError.localizedDescription)
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = petSourceArchiveReadActivity()
            // Rust decoded the archive; the later Swift validation rejected it
            // without falling back or reading a second time.
            #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
            #endif
        }
    }

    @Test func rustArchiveReadPetSourceRejectedDataReturnsTheSameErrorAsSwift() throws {
        let std = try petSourceFixture("small-std.arils")
        let broken = Data(std.prefix(std.count / 2))
        let swiftError: any Error
        do {
            _ = try PetSource.loadAsset(data: broken, backend: .swift)
            Issue.record("truncated archive unexpectedly loaded")
            return
        } catch {
            swiftError = error
        }
        RustCoreActivity.reset()
        do {
            _ = try PetSource.loadAsset(data: broken, backend: .rust)
            Issue.record("truncated archive unexpectedly loaded through Rust")
        } catch {
            #expect(String(describing: error) == String(describing: swiftError))
            #expect(error.localizedDescription == swiftError.localizedDescription)
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = petSourceArchiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
            #endif
        }
    }

    // Saved-pet activity tests share this serialized suite so resets of the
    // process-wide RustCoreActivity counters never race another suite.
    @Test func rustSavedPetReadPetSourceUsesRustOnceForJSONSamples() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadPetSourceUsesRustOnceForJSONSamples()
    }

    @Test func rustSavedPetReadPetSourceAutomaticFollowsDefault() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadPetSourceAutomaticFollowsDefault()
    }

    @Test func rustSavedPetReadPetSourceDoesNotSendNonJSONOrBplistToSavedPetReader() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadPetSourceDoesNotSendNonJSONOrBplistToSavedPetReader()
    }

    @Test func rustSavedPetReadPetSourceIgnoresUnknownEvasionStyleAndCountsRust() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadPetSourceIgnoresUnknownEvasionStyleAndCountsRust()
    }

    @Test func rustSavedPetReadRejectsSwiftOnlyLaxButFallsBack() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadRejectsSwiftOnlyLaxButFallsBack()
    }

    #if DEBUG
    @Test func rustSavedPetReadFallsBackOnForcedFaultsAndPreservesSwiftErrors() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadFallsBackOnForcedFaultsAndPreservesSwiftErrors()
    }

    @Test func rustSavedPetReadDecodeRejectsCorruptBlobsWithoutTrapping() throws {
        try RustSavedPetReadPetSourceCases.rustSavedPetReadDecodeRejectsCorruptBlobsWithoutTrapping()
    }
    #endif
}

#endif
