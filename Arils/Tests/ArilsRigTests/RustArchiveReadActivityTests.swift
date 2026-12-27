#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsPlayer

private func archiveReadActivity() -> (rust: Int, fallback: Int) {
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
struct RustArchiveReadActivityTests {
    @Test func rustArchiveReadCountsOneRustSuccessPerPublicCall() throws {
        #expect(CoreModule.rustByDefault.contains(.archiveRead))
        for name in archiveReadFixtureNames {
            let data = try archiveReadFixtureData(name)
            guard let expected = swiftArchiveRead(data) else {
                Issue.record("\(name): Swift read failed")
                continue
            }
            RustCoreActivity.reset()
            switch expected {
            case let .standard(swiftArchive):
                let actual = try AvatarArchive(data: data, backend: .rust)
                #expect(archiveReadCanonicalDump(.standard(actual))
                        == archiveReadCanonicalDump(.standard(swiftArchive)), "\(name)")
            case let .quality(swiftQuality):
                let actual = try QualityAvatarArchive(data: data, backend: .rust)
                #expect(archiveReadCanonicalDump(.quality(actual))
                        == archiveReadCanonicalDump(.quality(swiftQuality)), "\(name)")
            }
            #if DEBUG || CASTOR_RUST_COMPARE
            let counts = archiveReadActivity()
            #expect(counts.rust == 1 && counts.fallback == 0, "\(name): \(counts)")
            #endif
        }
    }

    @Test func rustArchiveReadAutomaticUsesRustByDefault() throws {
        guard ProcessInfo.processInfo.environment["CASTOR_RUST_MODULES"] == nil else { return }
        let data = try archiveReadFixtureData("small-std.arils")
        RustCoreActivity.reset()
        let archive = try AvatarArchive(data: data)
        #expect(archive.rig.parts.count == 2)
        #if DEBUG || CASTOR_RUST_COMPARE
        let counts = archiveReadActivity()
        #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
        #endif
    }

    #if DEBUG
    @Test func rustArchiveReadFallsBackOnForcedFailuresAndPreservesSwiftErrors() throws {
        let std = try archiveReadFixtureData("small-std.arils")
        let qualityData = try archiveReadFixtureData("small-quality.arils")
        let stdExpected = try AvatarArchive(data: std, backend: .swift)
        let qualityExpected = try QualityAvatarArchive(data: qualityData, backend: .swift)
        let stdDump = archiveReadCanonicalDump(.standard(stdExpected))
        let qualityDump = archiveReadCanonicalDump(.quality(qualityExpected))

        for fault in [RustArchiveReadFault.ffiFailure, .panicStatus, .unknownVersion, .truncatedBlob] {
            RustCoreActivity.reset()
            RustArchiveReadTestHooks.failNext(fault)
            let loaded = try AvatarArchive(data: std, backend: .rust)
            #expect(archiveReadCanonicalDump(.standard(loaded)) == stdDump, "\(fault)")
            var counts = archiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")

            RustCoreActivity.reset()
            RustArchiveReadTestHooks.failNext(fault)
            let loadedQuality = try QualityAvatarArchive(data: qualityData, backend: .rust)
            #expect(archiveReadCanonicalDump(.quality(loadedQuality)) == qualityDump, "\(fault)")
            counts = archiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")

            RustCoreActivity.reset()
            RustArchiveReadTestHooks.failNext(fault)
            #expect(AvatarArchive.readContents(data: std, backend: .rust) == nil)
            counts = archiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")
        }

        // A forced panic/FFI failure on data Swift also rejects still surfaces
        // exactly the Swift decoder's error.
        let broken = Data(std.prefix(std.count / 2))
        let swiftError: any Error
        do {
            _ = try AvatarArchive(data: broken, backend: .swift)
            Issue.record("broken data unexpectedly decoded")
            return
        } catch {
            swiftError = error
        }
        for fault in [RustArchiveReadFault.ffiFailure, .panicStatus] {
            RustCoreActivity.reset()
            RustArchiveReadTestHooks.failNext(fault)
            do {
                _ = try AvatarArchive(data: broken, backend: .rust)
                Issue.record("\(fault): broken data unexpectedly decoded")
            } catch {
                #expect(String(describing: error) == String(describing: swiftError), "\(fault)")
                #expect(error.localizedDescription == swiftError.localizedDescription, "\(fault)")
                let counts = archiveReadActivity()
                #expect(counts.rust == 0 && counts.fallback == 1, "\(fault): \(counts)")
            }
        }
        let swiftQualityError: any Error
        do {
            _ = try QualityAvatarArchive(data: broken, backend: .swift)
            Issue.record("broken quality data unexpectedly decoded")
            return
        } catch {
            swiftQualityError = error
        }
        RustCoreActivity.reset()
        RustArchiveReadTestHooks.failNext(.panicStatus)
        do {
            _ = try QualityAvatarArchive(data: broken, backend: .rust)
            Issue.record("broken quality data unexpectedly decoded")
        } catch {
            #expect(String(describing: error) == String(describing: swiftQualityError))
            #expect(error.localizedDescription == swiftQualityError.localizedDescription)
            let counts = archiveReadActivity()
            #expect(counts.rust == 0 && counts.fallback == 1)
        }
    }
    #endif
}

#endif
