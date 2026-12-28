#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

/// Speech-like test audio: vowels with formants, a stop closure and noise.
private func speech(seconds: Double, sampleRate: Double) -> [Float] {
    var g: UInt32 = 0x1234_5678
    return (0..<Int(seconds * sampleRate)).map { n in
        g ^= g << 13; g ^= g >> 17; g ^= g << 5
        let t = Double(n) / sampleRate
        let syllable = sin(.pi * (t.truncatingRemainder(dividingBy: 0.25)) / 0.25)
        let closed = t.truncatingRemainder(dividingBy: 1.1) > 0.95 ? 0.0 : 1.0
        let formant = t.truncatingRemainder(dividingBy: 0.5) < 0.25 ? 2600.0 : 450.0
        let voice = 0.4 * sin(2 * .pi * 140 * t) + 0.25 * sin(2 * .pi * formant * t)
        let noise = Double(Int32(bitPattern: g)) / Double(Int32.max) * 0.02
        return Float((voice * syllable * closed + noise) * (t > seconds - 0.4 ? 0 : 1))
    }
}

@Test func rustAndPortableLipSyncAnalysisMatch() {
    let rate = 48_000.0
    let samples = speech(seconds: 1.5, sampleRate: rate)
    let analyzer = LipSyncAnalyzer()
    var nonzeroForms = 0
    for start in stride(from: 0, to: samples.count - LipSyncAnalyzer.windowSize, by: 2_311) {
        let window = Array(samples[start..<(start + LipSyncAnalyzer.windowSize)])
        for sampleRate in [rate, 22_050, 0, .nan] {
            let expected = LipSyncAnalyzer.portableAnalyze(window: window, sampleRate: sampleRate)
            let actual = analyzer.analyze(window: window, sampleRate: sampleRate, backend: .rust)
            #expect(expected.open.bitPattern == actual.open.bitPattern && expected.form.bitPattern == actual.form.bitPattern)
            if expected.form != 0 { nonzeroForms += 1 }
        }
    }
    #expect(nonzeroForms > 10)
}

@Test func rustAndPortableLipSyncTimelinesMatch() {
    for (rate, frameRate) in [(48_000.0, 60.0), (24_000, 30)] {
        let samples = speech(seconds: 2.4, sampleRate: rate)
        let expected = LipSyncTimeline.analyze(samples: samples, sampleRate: rate, frameRate: frameRate) {
            LipSyncAnalyzer.portableAnalyze(window: $0, sampleRate: rate).form
        }
        let actual = LipSyncTimeline.analyze(samples: samples, sampleRate: rate, frameRate: frameRate, backend: .rust)
        #expect(expected == actual)
        #expect(expected.frames.contains { $0.open == 0 } && expected.frames.contains { $0.open > 0.5 })
    }
    #expect(LipSyncTimeline.analyze(samples: [], sampleRate: 48_000, backend: .rust).frames.isEmpty)
}

@Test func rustAndSwiftLipSyncTimelineHandleOddInputsAlike() {
    let rate = 24_000.0
    let clip = (0..<6_000).map { index in
        Float(sin(2 * Double.pi * 180 * Double(index) / rate)) * 0.35
    }
    var withNaN = clip
    withNaN[500] = .nan
    var withInfinity = clip
    withInfinity[500] = .infinity
    let cases: [(String, [Float], Double, Double)] = [
        ("silence", [Float](repeating: 0, count: 6_000), rate, 60),
        ("one sample", [0.3], rate, 60),
        ("NaN", withNaN, rate, 60),
        ("infinity", withInfinity, rate, 60),
        ("low rate", Array(clip.prefix(500)), 100, 60),
        ("high rate", clip, 768_000, 60),
        ("loud", clip.map { $0 * 1e20 }, rate, 60),
        ("1 fps", clip, rate, 1),
        ("1000 fps", clip, rate, 1_000),
    ]
    for (name, samples, sampleRate, frameRate) in cases {
        let swift = LipSyncTimeline.analyze(samples: samples, sampleRate: sampleRate,
                                            frameRate: frameRate, backend: .swift)
        let rust = LipSyncTimeline.analyze(samples: samples, sampleRate: sampleRate,
                                           frameRate: frameRate, backend: .rust)
        #expect(swift.frames.count == rust.frames.count, "\(name) frame count")
        for (index, pair) in zip(swift.frames, rust.frames).enumerated() {
            let (expected, actual) = pair
            #expect(expected.open.isNaN == actual.open.isNaN, "\(name) \(index) open NaN")
            #expect(expected.form.isNaN == actual.form.isNaN, "\(name) \(index) form NaN")
            if !expected.open.isNaN {
                #expect(abs(expected.open - actual.open) <= 1e-5, "\(name) \(index) open")
            }
            if !expected.form.isNaN {
                #expect(abs(expected.form - actual.form) <= 1e-5, "\(name) \(index) form")
            }
        }
    }
}
#endif
