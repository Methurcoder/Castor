import Foundation

struct Random: RandomNumberGenerator {
    var state: UInt64
    init(_ seed: Int, _ salt: String) {
        state = 0xcbf29ce484222325 ^ UInt64(bitPattern: Int64(seed)) &* 0x9E3779B97F4A7C15
        for byte in salt.utf8 { state = (state ^ UInt64(byte)) &* 0x100000001b3 }
    }
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9; z = (z ^ (z >> 27)) &* 0x94D049BB133111EB
        return z ^ (z >> 31)
    }
    mutating func int(_ range: ClosedRange<Int>) -> Int { Int.random(in: range, using: &self) }
    mutating func chance(_ percent: Int) -> Bool { int(0...99) < percent }
    mutating func pick<T>(_ items: [T]) -> T { items[int(0...items.count - 1)] }
    mutating func unit() -> Double { Double.random(in: 0..<1, using: &self) }
}

/// What the inputs covered, so a run that only made trivial cases is visible.
@MainActor var seen: [String: Int] = [:]
@MainActor func note(_ name: String) { seen[name, default: 0] += 1 }

@MainActor let showsAll = ProcessInfo.processInfo.environment["TALK_SHOW"] == "1"
@MainActor func emit(_ seed: Int, _ step: String, _ value: String) {
    if showsAll { print("\(seed) \(step) \(value.debugDescription)"); return }
    var hash: UInt64 = 0xcbf29ce484222325
    for byte in value.utf8 { hash = (hash ^ UInt64(byte)) &* 0x100000001b3 }
    print("\(seed) \(step) \(String(hash, radix: 16))")
}
/// Every bit of a Double, so -0 and the last digit count.
func bits(_ value: Double) -> String { String(value.bitPattern, radix: 16) }

