import Foundation

/// Counts how often each Rust module is actually selected and how often an
/// error or panic makes its wrapper fall back to Swift.
///
/// The counters exist only in Debug builds and Release builds compiled with
/// `-DCASTOR_RUST_COMPARE`; normal Release and the app compile them out.
/// Development tools print the non-zero entries to standard error when they
/// exit.
public enum RustCoreActivity {
    #if DEBUG || CASTOR_RUST_COMPARE
    private static let lock = NSLock()
    nonisolated(unsafe) private static var rustCounts: [CoreModule: Int] = [:]
    nonisolated(unsafe) private static var fallbackCounts: [CoreModule: Int] = [:]

    public static func recordRust(_ module: CoreModule) {
        lock.lock()
        rustCounts[module, default: 0] += 1
        lock.unlock()
    }

    public static func recordFallback(_ module: CoreModule) {
        lock.lock()
        fallbackCounts[module, default: 0] += 1
        lock.unlock()
    }

    public static func reset() {
        lock.lock()
        rustCounts = [:]
        fallbackCounts = [:]
        lock.unlock()
    }

    /// `rust-core: <module> rust=<n> fallback=<m>` for every module seen.
    public static func lines() -> [String] {
        lock.lock()
        let rust = rustCounts, fallback = fallbackCounts
        lock.unlock()
        let modules = Set(rust.keys).union(fallback.keys).sorted { $0.rawValue < $1.rawValue }
        return modules.map { "rust-core: \($0.rawValue) rust=\(rust[$0] ?? 0) fallback=\(fallback[$0] ?? 0)" }
    }

    public static func reportToStandardError() {
        let output = lines()
        guard !output.isEmpty else { return }
        FileHandle.standardError.write(Data((output.joined(separator: "\n") + "\n").utf8))
    }
    #else
    @inline(__always) public static func recordRust(_ module: CoreModule) {}
    @inline(__always) public static func recordFallback(_ module: CoreModule) {}
    public static func reset() {}
    public static func lines() -> [String] { [] }
    public static func reportToStandardError() {}
    #endif
}
