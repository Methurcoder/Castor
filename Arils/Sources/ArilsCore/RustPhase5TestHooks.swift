import Foundation

/// Which side of a local network send a Debug test injection fails on.
/// `.beforeSending` simulates a Rust failure before any byte is sent (the
/// Swift fallback may retry). `.afterSending` simulates a failure after the
/// request bytes were sent (the caller must not resend, matching a dropped
/// connection).
public enum RustPhase5SendStage: String, Sendable {
    case beforeSending
    case afterSending
}

#if DEBUG
/// Debug-only, thread-local one-shot failure switches for phase 5 modules
/// (`CastorCore` conversation/settings/agent code and `CastorDesktop`
/// install/settings code). A switch is consumed by the next hand-off of that
/// module on the same thread, so parallel tests never share or steal each
/// other's injected failure.
///
/// `after` selects the zero-based call index that fails: 0 fails the first
/// call, 1 lets one pass and fails the second, and so on. Non-network kernels
/// use `failNext` / `consumeFailure`; network kernels call
/// `consumeSendFailure` at their before-send and after-send points using the
/// matching `RustPhase5SendStage`. Each stage has its own counter, so a stage
/// configured with `after: 1` fires on the second call at that stage.
public enum RustPhase5TestHooks {
    private static let prefix = "castor.phase5.hook."

    private static func key(_ module: CoreModule) -> String {
        prefix + module.rawValue
    }

    private static func key(_ module: CoreModule, _ stage: RustPhase5SendStage) -> String {
        prefix + stage.rawValue + "." + module.rawValue
    }

    /// Makes the hand-off at zero-based index `passes` fail. The module is
    /// cleared from the thread once the failure fires.
    public static func failNext(_ module: CoreModule, after passes: Int = 0) {
        Thread.current.threadDictionary[key(module)] = max(0, passes)
    }

    /// Makes the network hand-off at zero-based index `passes` fail at
    /// `stage` (before or after the request bytes are sent).
    public static func failNextSend(_ module: CoreModule, after passes: Int = 0, stage: RustPhase5SendStage) {
        Thread.current.threadDictionary[key(module, stage)] = max(0, passes)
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
        take(key(module))
    }

    public static func consumeSendFailure(_ module: CoreModule, stage: RustPhase5SendStage) -> Bool {
        take(key(module, stage))
    }

    /// Removes any configured failures for `module` on the current thread.
    public static func clear(_ module: CoreModule) {
        let dictionary = Thread.current.threadDictionary
        dictionary.removeObject(forKey: key(module))
        for stage in [RustPhase5SendStage.beforeSending, .afterSending] {
            dictionary.removeObject(forKey: key(module, stage))
        }
    }
}
#endif

/// Whether a Debug test injection asks this phase 5 hand-off of `module` to
/// fail. Always false in Release builds.
@inline(__always)
public func rustPhase5ShouldFail(_ module: CoreModule) -> Bool {
    #if DEBUG
    return RustPhase5TestHooks.consumeFailure(module)
    #else
    _ = module
    return false
    #endif
}

/// Whether a Debug test injection asks this send point of `module` to fail.
/// Always false in Release builds. Call once before sending and once after
/// sending (with `.beforeSending` / `.afterSending`).
@inline(__always)
public func rustPhase5ShouldFailSend(_ module: CoreModule, stage: RustPhase5SendStage) -> Bool {
    #if DEBUG
    return RustPhase5TestHooks.consumeSendFailure(module, stage: stage)
    #else
    _ = (module, stage)
    return false
    #endif
}
