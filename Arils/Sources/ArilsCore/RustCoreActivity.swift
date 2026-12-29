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

    private static let captureKey = "castor.rustCoreActivity.capture"
    private final class ThreadCapture {
        var rust: [CoreModule: Int] = [:]
        var fallback: [CoreModule: Int] = [:]
    }

    public static func beginThreadCapture() {
        Thread.current.threadDictionary[captureKey] = ThreadCapture()
    }

    public static func endThreadCapture() {
        Thread.current.threadDictionary.removeObject(forKey: captureKey)
    }

    public static func threadCounts(_ module: CoreModule) -> (rust: Int, fallback: Int) {
        guard let capture = Thread.current.threadDictionary[captureKey] as? ThreadCapture else { return (0, 0) }
        return (capture.rust[module] ?? 0, capture.fallback[module] ?? 0)
    }

    private final class TaskCapture: @unchecked Sendable {
        var rust: [CoreModule: Int] = [:]
        var fallback: [CoreModule: Int] = [:]
    }
    @TaskLocal private static var taskCapture: TaskCapture?

    /// Counts what `body` itself runs. Async work can resume on another thread,
    /// where a thread capture would miss it or count another task's work.
    public static func taskCounts(
        _ module: CoreModule,
        isolation: isolated (any Actor)? = #isolation,
        during body: () async throws -> Void
    ) async rethrows -> (rust: Int, fallback: Int) {
        let capture = TaskCapture()
        try await $taskCapture.withValue(capture) { try await body() }
        return lock.withLock { (capture.rust[module] ?? 0, capture.fallback[module] ?? 0) }
    }

    private static func recordThreadRust(_ module: CoreModule) {
        if let capture = Thread.current.threadDictionary[captureKey] as? ThreadCapture {
            capture.rust[module, default: 0] += 1
        }
    }

    private static func recordThreadFallback(_ module: CoreModule) {
        if let capture = Thread.current.threadDictionary[captureKey] as? ThreadCapture {
            capture.fallback[module, default: 0] += 1
        }
    }

    public static func recordRust(_ module: CoreModule) {
        recordThreadRust(module)
        lock.lock()
        rustCounts[module, default: 0] += 1
        taskCapture?.rust[module, default: 0] += 1
        lock.unlock()
    }

    public static func recordFallback(_ module: CoreModule) {
        recordThreadFallback(module)
        lock.lock()
        fallbackCounts[module, default: 0] += 1
        taskCapture?.fallback[module, default: 0] += 1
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
    @inline(__always) public static func beginThreadCapture() {}
    @inline(__always) public static func endThreadCapture() {}
    public static func threadCounts(_ module: CoreModule) -> (rust: Int, fallback: Int) { (0, 0) }
    public static func taskCounts(
        _ module: CoreModule,
        isolation: isolated (any Actor)? = #isolation,
        during body: () async throws -> Void
    ) async rethrows -> (rust: Int, fallback: Int) {
        try await body()
        return (0, 0)
    }
    public static func reset() {}
    public static func lines() -> [String] { [] }
    public static func reportToStandardError() {}
    #endif
}
