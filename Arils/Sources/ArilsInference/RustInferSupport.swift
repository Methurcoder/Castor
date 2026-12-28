import ArilsCore
import Foundation

/// Internal marker thrown when a Rust inference kernel reports failure. The
/// public entry point catches only this and restarts the whole call in Swift;
/// model errors and shape errors propagate unchanged.
enum RustInferFailure: Error {
    case failed
}

#if DEBUG
/// Test-only, thread-local one-shot failure switches for the inference
/// modules. Each switch is consumed by the next Rust hand-off of that module
/// on the same thread, so parallel tests never share or steal each other's
/// injected failure. `after` selects the zero-based hand-off index that fails:
/// 0 fails the first hand-off, 1 lets one pass and fails the second, and so on.
public enum RustInferTestHooks {
    private static let prefix = "castor.infer.hook."

    private static func key(_ module: CoreModule) -> String { prefix + module.rawValue }
    private static func countKey(_ module: CoreModule) -> String { prefix + "count." + module.rawValue }

    public static func failNext(_ module: CoreModule, after passes: Int = 0) {
        Thread.current.threadDictionary[key(module)] = max(0, passes)
    }

    /// Test-only hand-off counter: while counting is active, every
    /// `rustInferShouldFail` hand-off for `module` increments the count.
    public static func startCounting(_ module: CoreModule) {
        Thread.current.threadDictionary[countKey(module)] = 0
    }

    public static func stopCounting(_ module: CoreModule) {
        Thread.current.threadDictionary.removeObject(forKey: countKey(module))
    }

    public static func handoffCount(_ module: CoreModule) -> Int {
        Thread.current.threadDictionary[countKey(module)] as? Int ?? 0
    }

    private static func take(_ key: String) -> Bool {
        let dictionary = Thread.current.threadDictionary
        guard let remaining = dictionary[key] as? Int else { return false }
        if remaining > 0 {
            dictionary[key] = remaining - 1
            return false
        }
        dictionary.removeObject(forKey: key)
        return true
    }

    public static func consumeFailure(_ module: CoreModule) -> Bool {
        let dictionary = Thread.current.threadDictionary
        let countingKey = countKey(module)
        if let count = dictionary[countingKey] as? Int {
            dictionary[countingKey] = count + 1
        }
        return take(key(module))
    }
}
#endif

/// Whether a Debug test injection asks this hand-off of `module` to fail.
/// Always false in Release builds.
@inline(__always)
public func rustInferShouldFail(_ module: CoreModule) -> Bool {
    #if DEBUG
    return RustInferTestHooks.consumeFailure(module)
    #else
    return false
    #endif
}
