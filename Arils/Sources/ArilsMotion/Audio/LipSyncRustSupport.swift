import Foundation

import ArilsCore

#if DEBUG
/// Debug-only, thread-local one-shot failure switches for lip-sync Rust calls.
/// Each switch is consumed by the next call of that module on the same thread.
enum LipSyncTestHooks {
    private static let prefix = "castor.lipsync.hook."

    static func failNext(_ module: CoreModule) {
        Thread.current.threadDictionary[prefix + module.rawValue] = 0
    }

    static func consumeFailure(_ module: CoreModule) -> Bool {
        let key = prefix + module.rawValue
        let dictionary = Thread.current.threadDictionary
        guard dictionary[key] != nil else { return false }
        dictionary.removeObject(forKey: key)
        return true
    }
}
#endif

@inline(__always)
func lipSyncRustShouldFail(_ module: CoreModule) -> Bool {
    #if DEBUG
    LipSyncTestHooks.consumeFailure(module)
    #else
    false
    #endif
}
