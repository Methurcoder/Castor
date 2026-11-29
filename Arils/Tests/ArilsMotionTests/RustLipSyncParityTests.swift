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
    let hann = LipSyncAnalyzer.portableHannWindow(count: LipSyncAnalyzer.windowSize)
    var nonzeroForms = 0
    for start in stride(from: 0, to: samples.count - LipSyncAnalyzer.windowSize, by: 2_311) {
        let window = Array(samples[start..<(start + LipSyncAnalyzer.windowSize)])
        for sampleRate in [rate, 22_050, 0, .nan] {
            let expected = LipSyncAnalyzer.portableAnalyze(window: window, sampleRate: sampleRate, hann: hann)
            let actual = analyzer.analyze(window: window, sampleRate: sampleRate, backend: .rust)
            #expect(expected.open.bitPattern == actual.open.bitPattern && expected.form.bitPattern == actual.form.bitPattern)
            if expected.form != 0 { nonzeroForms += 1 }
        }
    }
    #expect(nonzeroForms > 10)
}

@Test func rustAndPortableLipSyncTimelinesMatch() {
    let hann = LipSyncAnalyzer.portableHannWindow(count: LipSyncAnalyzer.windowSize)
    for (rate, frameRate) in [(48_000.0, 60.0), (24_000, 30)] {
        let samples = speech(seconds: 2.4, sampleRate: rate)
        let expected = LipSyncTimeline.analyze(samples: samples, sampleRate: rate, frameRate: frameRate) {
            LipSyncAnalyzer.portableAnalyze(window: $0, sampleRate: rate, hann: hann).form
        }
        let actual = LipSyncTimeline.analyze(samples: samples, sampleRate: rate, frameRate: frameRate, backend: .rust)
        #expect(expected == actual)
        #expect(expected.frames.contains { $0.open == 0 } && expected.frames.contains { $0.open > 0.5 })
    }
    #expect(LipSyncTimeline.analyze(samples: [], sampleRate: 48_000, backend: .rust).frames.isEmpty)
}
#endif
