import ArilsCore
import Foundation

extension PackageZIP {
    /// Extracts a package ZIP that has already passed `PackageZIP.validate`.
    ///
    /// When `zipExtract` is selected, the Rust kernel streams the archive into
    /// `folder` (which must be absent or an empty real directory). If the
    /// kernel fails for a Rust-side reason (panic, limit, allocation), it has
    /// already removed everything it wrote and this method records one
    /// `recordFallback(.zipExtract)` and retries with `fallback` (ditto on
    /// macOS, PowerShell on Windows). Non-ASCII filenames, corrupt archives
    /// and CRC/size mismatches are handed to `fallback` without counting a
    /// fallback; a destination that is not empty (or is a link or file) is
    /// refused without calling `fallback` so existing files are never
    /// overwritten. When `zipExtract` is not selected, `fallback` runs
    /// directly.
    public static func extract(
        _ archive: URL,
        to folder: URL,
        fallback: @Sendable (URL, URL) async throws -> Void
    ) async throws {
        try await extract(archive, to: folder, backend: .automatic, fallback: fallback)
    }

    static func extract(
        _ archive: URL,
        to folder: URL,
        backend: CoreBackend,
        fallback: @Sendable (URL, URL) async throws -> Void
    ) async throws {
        try Task.checkCancellation()
        #if CASTOR_RUST_CORE
        if backend.runsRust(.zipExtract) {
            if rustPhase5ShouldFail(.zipExtract) {
                RustCoreActivity.recordFallback(.zipExtract)
            } else {
                // The kernel call is synchronous (streaming extraction); no
                // suspension point precedes the activity accounting, and the
                // OS fallback below runs only after the Rust call has cleaned
                // up every file and directory it wrote.
                switch Phase5InstallRust.extractZIP(archive: archive, destination: folder) {
                case .success:
                    RustCoreActivity.recordRust(.zipExtract)
                    return
                case .invalid, .delegate:
                    // The kernel cleaned up anything it wrote; the fallback is
                    // the existing OS extractor and produces its usual result
                    // or error. Neither case counts a Rust fallback.
                    break
                case .invalidDestination:
                    // Never hand a non-empty or linked destination to an
                    // extractor that might overwrite existing files.
                    throw ZIPError.invalid
                case .failed:
                    RustCoreActivity.recordFallback(.zipExtract)
                }
            }
        }
        #endif
        try Task.checkCancellation()
        try await fallback(archive, folder)
    }
}
