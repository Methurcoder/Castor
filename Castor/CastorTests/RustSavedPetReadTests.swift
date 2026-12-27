import AppKit
import Arils
import CastorCore
import Foundation
import PetRuntime
import Testing
@testable import Castor

private func appSavedPetActivity() -> (rust: Int, fallback: Int) {
    for line in RustCoreActivity.lines() where line.hasPrefix("rust-core: savedPetRead ") {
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

private func withTemporaryPetFile(
    _ data: Data,
    _ body: (URL) throws -> Void
) throws {
    let manager = FileManager.default
    let base = manager.temporaryDirectory
        .appendingPathComponent("castor-saved-pet-rust-\(UUID().uuidString)")
    defer { try? manager.removeItem(at: base) }
    let file = PetCharacterStore.fileURL(in: base)
    try manager.createDirectory(
        at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: file)
    try body(base)
}

private func samplePNG() -> Data {
    Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAEklEQVR4nGP4YCTXgIwZSBcAAMORHAGxU9i3AAAAAElFTkSuQmCC")!
}

@MainActor
struct SavedPetReadIntegrationTests {
    @Test func petCharacterStoreLoadUsesRustOnlyWhenSelected() throws {
        let document = RigDocument.starter(
            imageName: "絵/a.png", imageSize: CGSize(width: 40, height: 50))
        let payload = SavedPetCharacter(
            document: document,
            imageData: Data([9, 8, 7, 255, 254]),
            arilsArchiveData: Data([1, 2, 3]),
            qualityArchiveData: Data([4, 5]),
            evasionStyle: .robot)
        let data = try JSONEncoder().encode(payload)
        try withTemporaryPetFile(data) { base in
            RustCoreActivity.reset()
            let rust = try #require(PetCharacterStore.load(in: base, backend: .rust))
            #expect(rust.document == document)
            #expect(rust.imageData == payload.imageData)
            #expect(rust.arilsArchiveData == payload.arilsArchiveData)
            #expect(rust.qualityArchiveData == payload.qualityArchiveData)
            #expect(rust.evasionStyle?.rawValue == "robot")
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let counts = appSavedPetActivity()
                #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
            }
            #endif

            RustCoreActivity.reset()
            let swift = try #require(PetCharacterStore.load(in: base, backend: .swift))
            #expect(swift.document == document)
            #expect(swift.evasionStyle?.rawValue == "robot")
            #if DEBUG || CASTOR_RUST_COMPARE
            let swiftCounts = appSavedPetActivity()
            #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
            #endif

            if ProcessInfo.processInfo.environment["CASTOR_RUST_MODULES"] == nil {
                RustCoreActivity.reset()
                let automatic = try #require(PetCharacterStore.load(in: base))
                #expect(automatic.evasionStyle?.rawValue == "robot")
                #if DEBUG || CASTOR_RUST_COMPARE
                let automaticCounts = appSavedPetActivity()
                if CoreBackend.automatic.runsRust(.savedPetRead) {
                    #expect(automaticCounts.rust == 1 && automaticCounts.fallback == 0,
                            "\(automaticCounts)")
                } else {
                    #expect(automaticCounts.rust == 0 && automaticCounts.fallback == 0,
                            "\(automaticCounts)")
                }
                #endif
            }
        }
    }

    @Test func petCharacterStoreDecodedImportedPetMatchesSwiftThroughRust() throws {
        let rect = CGRect(x: 0, y: 0, width: 4, height: 4)
        let part = AvatarPart(
            id: "portableSurface", kind: .body, rect: rect, zOrder: 0,
            mesh: .grid(rect: rect, columns: 1, rows: 1))
        let archive = AvatarArchive(
            rig: AvatarRig(imageWidth: 4, imageHeight: 4, parts: [part],
                           parameters: StandardParameters.all),
            texturePNGs: [part.id: samplePNG()])
        let payload = SavedPetCharacter(
            document: RigDocument.starter(
                imageName: nil, imageSize: CGSize(width: 4, height: 4)),
            imageData: samplePNG(),
            arilsArchiveData: try archive.data(),
            evasionStyle: .cool)
        let data = try JSONEncoder().encode(payload)

        let swift = try PetCharacterStore.decodedImportedPet(data, backend: .swift)
        RustCoreActivity.reset()
        let rust = try PetCharacterStore.decodedImportedPet(data, backend: .rust)
        #expect(rust.document == swift.document)
        #expect(rust.imageData == swift.imageData)
        #expect(rust.arilsArchiveData == swift.arilsArchiveData)
        #expect(rust.qualityArchiveData == nil)
        #expect(rust.evasionStyle?.rawValue == "cool")
        #expect(rust.image != nil)
        #if DEBUG || CASTOR_RUST_COMPARE
        if SavedPetRead.isRustLinked {
            let counts = appSavedPetActivity()
            #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
        }
        #endif
    }

    @Test func petCharacterStoreEvasionStyleUnknownFailsAndPreservesSwiftErrors() throws {
        // Same payload with a valid vs unknown evasionStyle.
        let alien = Data("""
            {"document":{"version":1,"imageName":null,"imageSize":[4,4],"parts":[]},\
            "imageData":"AQID","evasionStyle":"alien"}
            """.utf8)

        // load() returns nil for an unknown style with both backends.
        try withTemporaryPetFile(alien) { base in
            RustCoreActivity.reset()
            #expect(PetCharacterStore.load(in: base, backend: .swift) == nil)
            RustCoreActivity.reset()
            #expect(PetCharacterStore.load(in: base, backend: .rust) == nil)
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let counts = appSavedPetActivity()
                #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
            }
            #endif
        }

        // decodedImportedPet throws the exact same Swift error through both.
        var swiftError: (any Error)?
        do {
            _ = try PetCharacterStore.decodedImportedPet(alien, backend: .swift)
        } catch { swiftError = error }
        #expect(swiftError != nil)
        RustCoreActivity.reset()
        do {
            _ = try PetCharacterStore.decodedImportedPet(alien, backend: .rust)
            Issue.record("unknown evasionStyle unexpectedly decoded")
        } catch {
            #expect(String(describing: error) == String(describing: swiftError!))
            #expect(error.localizedDescription == swiftError!.localizedDescription)
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let counts = appSavedPetActivity()
                #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
            }
            #endif
        }

        // Null/missing evasionStyle decodes as nil through Rust as well.
        let plain = Data("""
            {"document":{"version":1,"imageName":null,"imageSize":[4,4],"parts":[]},\
            "imageData":"AQID","evasionStyle":null}
            """.utf8)
        try withTemporaryPetFile(plain) { base in
            RustCoreActivity.reset()
            let decoded = try #require(PetCharacterStore.load(in: base, backend: .rust))
            #expect(decoded.evasionStyle == nil)
            #expect(decoded.imageData == Data([1, 2, 3]))
            #expect(decoded.document?.parts.isEmpty == true)
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let counts = appSavedPetActivity()
                #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
            }
            #endif
        }
    }

    @Test func petCharacterStoreMalformedJSONFallsBackWithIdenticalError() throws {
        // Malformed JSON object (starts with `{`): Rust rejects, Swift owns error.
        let broken = Data("{\"imageData\":".utf8)
        try withTemporaryPetFile(broken) { base in
            RustCoreActivity.reset()
            #expect(PetCharacterStore.load(in: base, backend: .rust) == nil)
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let counts = appSavedPetActivity()
                #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
            }
            #endif
        }
        try withTemporaryPetFile(broken) { base in
            #expect(PetCharacterStore.load(in: base, backend: .swift) == nil)
        }

        var swiftError: (any Error)?
        do {
            _ = try PetCharacterStore.decodedImportedPet(broken, backend: .swift)
        } catch { swiftError = error }
        RustCoreActivity.reset()
        do {
            _ = try PetCharacterStore.decodedImportedPet(broken, backend: .rust)
            Issue.record("broken JSON unexpectedly decoded")
        } catch {
            #expect(String(describing: error) == String(describing: swiftError!))
            #expect(error.localizedDescription == swiftError!.localizedDescription)
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let fallbackCounts = appSavedPetActivity()
                #expect(fallbackCounts.rust == 0 && fallbackCounts.fallback == 1,
                        "\(fallbackCounts)")
            }
            #endif
        }

        // Non-JSON data never reaches savedPetRead or records a fallback.
        for garbage in [Data([1, 2, 3]), Data(), Data("not json".utf8)] {
            RustCoreActivity.reset()
            var errorRust: (any Error)?
            var errorSwift: (any Error)?
            do { _ = try PetCharacterStore.decodedImportedPet(garbage, backend: .rust) }
            catch { errorRust = error }
            do { _ = try PetCharacterStore.decodedImportedPet(garbage, backend: .swift) }
            catch { errorSwift = error }
            #expect(errorRust!.localizedDescription == errorSwift!.localizedDescription)
            if case DecodingError.dataCorrupted(let a) = errorRust!,
               case DecodingError.dataCorrupted(let b) = errorSwift! {
                #expect(a.debugDescription == b.debugDescription)
            } else {
                Issue.record("garbage did not fail with dataCorrupted")
            }
            #if DEBUG || CASTOR_RUST_COMPARE
            if SavedPetRead.isRustLinked {
                let garbageCounts = appSavedPetActivity()
                #expect(garbageCounts.rust == 0 && garbageCounts.fallback == 0,
                        "\(garbageCounts)")
            }
            #endif
        }
    }
}
