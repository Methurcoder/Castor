import Foundation
import ArilsCore

#if DEBUG
/// Test-only, thread-local one-shot failure switches. Each switch is
/// consumed by the next Rust entry point of that module on the same thread,
/// so parallel tests never share or steal each other's injected failure.
enum RustRigTestHooks {
    private static let prefix = "castor.rig.hook."

    private static func key(_ module: CoreModule) -> String { prefix + module.rawValue }
    private static let layersGetKey = prefix + "layers.get"

    static func failNext(_ module: CoreModule, after passes: Int = 0) {
        Thread.current.threadDictionary[key(module)] = max(0, passes)
    }

    static func failNextLayersGet() {
        Thread.current.threadDictionary[layersGetKey] = 0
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

    static func consumeFailure(_ module: CoreModule) -> Bool { take(key(module)) }
    static func consumeLayersGetFailure() -> Bool { take(layersGetKey) }
}

private func rustRigShouldFail(_ module: CoreModule) -> Bool {
    RustRigTestHooks.consumeFailure(module)
}

private func rustRigShouldFailLayersGet() -> Bool {
    RustRigTestHooks.consumeLayersGetFailure()
}
#else
@inline(__always) private func rustRigShouldFail(_ module: CoreModule) -> Bool { false }
@inline(__always) private func rustRigShouldFailLayersGet() -> Bool { false }
#endif

/// Runs one Rust FFI call for `module`, allowing a Debug test to make that
/// call report failure without touching global state.
@inline(__always)
func rustRigStatus(_ module: CoreModule, _ call: () -> Int32) -> Int32 {
    if rustRigShouldFail(module) { return 1 }
    return call()
}

@inline(__always)
func rustRigLayersGetStatus(_ call: () -> Int32) -> Int32 {
    if rustRigShouldFailLayersGet() { return 1 }
    return call()
}
