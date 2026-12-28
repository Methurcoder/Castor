import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private struct SeededRandom {
    var state: UInt64
    init(_ seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58476D1CE4E5B9
        value = (value ^ (value >> 27)) &* 0x94D049BB133111EB
        return value ^ (value >> 31)
    }
    mutating func int(_ range: ClosedRange<Int>) -> Int {
        range.lowerBound + Int(next() % UInt64(range.count))
    }
}

private func waveFixture(format: Int, bits: Int, channels: Int, rate: Int, audio: [UInt8]) -> Data {
    var bytes: [UInt8] = []
    func u16(_ value: Int) {
        bytes.append(UInt8(truncatingIfNeeded: value))
        bytes.append(UInt8(truncatingIfNeeded: value >> 8))
    }
    func u32(_ value: Int) {
        for shift in stride(from: 0, to: 32, by: 8) { bytes.append(UInt8(truncatingIfNeeded: value >> shift)) }
    }
    bytes += Array("RIFF".utf8)
    u32(36 + audio.count + (audio.count & 1))
    bytes += Array("WAVEfmt ".utf8)
    u32(16)
    u16(format)
    u16(channels)
    u32(rate)
    u32(rate * channels * (bits / 8))
    u16(channels * (bits / 8))
    u16(bits)
    bytes += Array("data".utf8)
    u32(audio.count)
    bytes += audio
    if audio.count & 1 == 1 { bytes.append(0) }
    return Data(bytes)
}

#if CASTOR_RUST_CORE
private func waveCapture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    try body()
    return RustCoreActivity.threadCounts(.waveDecode)
}

@Test func waveDecodeRustMatchesSwiftForFixedSeedInputs() throws {
    var random = SeededRandom(0x5741_5645_5043_4D31)
    for _ in 0..<80 {
        let format = random.int(0...2) == 0 ? 3 : 1
        let bits = format == 3 ? 32 : [16, 24, 32][random.int(0...2)]
        let channels = random.int(1...4)
        let rate = [8000, 22050, 24000, 48000, 192000][random.int(0...4)]
        let sampleCount = random.int(1...12) * channels
        var audio: [UInt8] = []
        for sample in 0..<sampleCount {
            if format == 3 {
                // Mix finite floats, out-of-range values and occasional NaN/inf.
                let choice = random.int(0...99)
                let value: Float
                if choice == 0 {
                    value = .nan
                } else if choice == 1 {
                    value = .infinity
                } else if choice == 2 {
                    value = -1.0
                } else if choice == 3 {
                    value = 1.0
                } else {
                    value = Float(Int(random.int(-120...120))) / 100.0
                }
                let bitsValue = value.bitPattern
                for shift in stride(from: 0, to: 32, by: 8) {
                    audio.append(UInt8(truncatingIfNeeded: bitsValue >> UInt32(shift)))
                }
            } else {
                for _ in 0..<(bits / 8) { audio.append(UInt8(random.next() & 0xFF)) }
                _ = sample
            }
        }
        let data = waveFixture(format: format, bits: bits, channels: channels, rate: rate, audio: audio)
        let swiftResult = Result { try WavePCM(data: data, backend: .swift) }
        let rustResult = Result { try WavePCM(data: data, backend: .rust) }
        switch (swiftResult, rustResult) {
        case let (.success(swift), .success(rust)):
            #expect(swift.channels == rust.channels)
            #expect(swift.sampleRate == rust.sampleRate)
            #expect(swift.samples == rust.samples)
        case (.failure, .failure):
            break
        default:
            Issue.record("wave backend mismatch for format \(format) bits \(bits) channels \(channels)")
        }
    }
}

@Test func waveDecodeRecordsRustSuccessOnce() throws {
    let data = waveFixture(format: 1, bits: 16, channels: 1, rate: 24000, audio: [0, 128, 255, 127])
    var result: WavePCM?
    let counts = try waveCapture { result = try WavePCM(data: data, backend: .rust) }
    #expect(result?.samples == [-32768, 32767])
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 1 && counts.fallback == 0, "\(counts)")
    #endif
}

@Test func waveDecodeInvalidFileDoesNotCountFallback() {
    let counts = waveCapture {
        #expect(throws: WavePCM.DecodeError.self) {
            _ = try WavePCM(data: Data("RIFFinvalid".utf8), backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 0, "\(counts)")
    #endif
}

@Test func waveDecodeOverLimitFallsBackOnceAndKeepsSwiftError() {
    let data = Data(count: 4 * 1024 * 1024 + 1)
    let counts = waveCapture {
        #expect(throws: WavePCM.DecodeError.self) {
            _ = try WavePCM(data: data, backend: .rust)
        }
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(counts.rust == 0 && counts.fallback == 1, "\(counts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func waveDecodeHookFallsBackOnceAtSelectedCallIndex() throws {
    let data = waveFixture(format: 1, bits: 16, channels: 1, rate: 24000, audio: [0, 128])
    let swift = try WavePCM(data: data, backend: .swift)
    defer { RustPhase5TestHooks.clear(.waveDecode) }

    RustPhase5TestHooks.failNext(.waveDecode)
    var first: WavePCM?
    let failed = try waveCapture { first = try WavePCM(data: data, backend: .rust) }
    #expect(first?.samples == swift.samples)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failed.rust == 0 && failed.fallback == 1, "\(failed)")
    #endif

    RustPhase5TestHooks.failNext(.waveDecode, after: 1)
    var second: WavePCM?
    let passed = try waveCapture { second = try WavePCM(data: data, backend: .rust) }
    #expect(second?.samples == swift.samples)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #endif
    var third: WavePCM?
    let tripped = try waveCapture { third = try WavePCM(data: data, backend: .rust) }
    #expect(third?.samples == swift.samples)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")
    #endif
}
#endif
