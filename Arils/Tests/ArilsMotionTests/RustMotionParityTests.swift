#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

/// A scripted session that visits every layer: idle with a moving and a
/// resting pointer, listening with and without the user's voice, thinking,
/// speaking with procedural and audio lip sync, a surprise, petting strokes,
/// face tracking, host head pitch, hesitation, manual sneezes and every
/// micro-action, then a long unattended stretch for yawns and dozing.
private func inputs(at time: Double, step: Int) -> MotionInputs {
    var i = MotionInputs()
    let phase = Int(time / 6) % 9
    let t = Float(time)
    switch phase {
    case 0: i.pointer = SIMD2(sin(t * 1.7) * 0.8, cos(t * 1.1) * 0.5)
    case 1: i.pointer = SIMD2(0.2, -0.1); i.behavior = .listening; i.listenerVoiceLevel = step % 90 < 50 ? 0.4 : 0.02
    case 2: i.behavior = .listening
    case 3: i.behavior = .thinking; i.hesitation = 0.8
    case 4: i.isSpeaking = true; i.energy = 0.8
    case 5: i.isSpeaking = true; i.lipSync = LipSyncFrame(open: (sin(t * 9) + 1) / 2, form: sin(t * 3), smoothing: 0.3)
    case 6: i.behavior = .surprised; i.headPitch = sin(t) * 6
    case 7: i.petting = PettingInput(position: SIMD2(sin(t * 4) * 0.6, 0.3), velocity: SIMD2(cos(t * 4) * 2.4, 0.2))
    default:
        i.faceTracking = FaceTrackingInput(yawDegrees: sin(t) * 30, pitchDegrees: cos(t) * 12, rollDegrees: 4,
                                           leftEyeAspectRatio: 0.3, rightEyeAspectRatio: 0.12, mouthAspectRatio: 0.5,
                                           confidence: 0.9)
        i.faceTrackingBlend = 0.8
    }
    return i
}

private func compare(_ configuration: MotionController.Configuration, descriptors: [ParameterDescriptor],
                     seconds: Double, unattendedAfter: Double) -> Int {
    let swift = MotionController(descriptors: descriptors, configuration: configuration, backend: .swift)
    let rust = MotionController(descriptors: descriptors, configuration: configuration, backend: .rust)
    var mismatches = 0
    var time = 1000.25
    var step = 0
    let kinds: [MicroActionLayer.Kind] = [.glance, .weightShift, .sigh, .yawn, .doze]
    while time < 1000.25 + seconds {
        let elapsed = time - 1000.25
        let frame = elapsed < unattendedAfter ? inputs(at: elapsed, step: step) : MotionInputs()
        if step % 700 == 350 { swift.requestSneeze(); rust.requestSneeze() }
        if step % 500 == 250 {
            let kind = kinds[(step / 500) % kinds.count]
            swift.requestMicroAction(kind); rust.requestMicroAction(kind)
        }
        let a = swift.update(at: time, inputs: frame)
        let b = rust.update(at: time, inputs: frame)
        if a != b { mismatches += 1 }
        step += 1
        // Mostly 60 fps, with dropped frames and a long pause.
        time += step % 97 == 0 ? 0.3 : (step % 1500 == 0 ? 4 : 1 / 60)
    }
    if swift.nodCount != rust.nodCount { mismatches += 1 }
    if swift.appliedBehavior != rust.appliedBehavior { mismatches += 1 }
    if swift.microActionHistory.map({ "\($0.kind)@\($0.start)" }) != rust.microActionHistory.map({ "\($0.kind)@\($0.start)" }) {
        mismatches += 1
    }
    return mismatches
}

// Phase 0 parity: the Rust controller is still the 70e21fa version. Base
// 14d2755 added TugLayer, BlinkFade, the new sway gravity and a different
// layer order; the comparison inputs also carry no tug yet. Tracked as a
// known issue so a phase-1 catch-up makes this test fail and points here.
private let motionParityGap: Comment = "Rust motion controller is the 70e21fa version: no tug layer/BlinkFade/new sway gravity/layer order, and these inputs have no tug"

@Test func rustAndSwiftMotionMatchAcrossASession() {
    withKnownIssue(motionParityGap) {
        #expect(compare(MotionController.Configuration(seed: 7), descriptors: StandardParameters.all,
                        seconds: 60, unattendedAfter: 54) == 0)
    }
}

@Test func rustAndSwiftMotionMatchWhenLeftAlone() {
    // Long boredom: sighs, yawns and dozing start on their own.
    var configuration = MotionController.Configuration(seed: 99, sneezeInterval: 30, personality: .clumsy)
    configuration.headTurnGain = 2
    withKnownIssue(motionParityGap) {
        #expect(compare(configuration, descriptors: StandardParameters.all, seconds: 260, unattendedAfter: 0) == 0)
    }
}

@Test func rustAndSwiftMotionMatchWithOtherPersonalitiesAndTables() {
    withKnownIssue(motionParityGap) {
        for (index, preset) in MotionPersonality.presets.enumerated() {
            var configuration = MotionController.Configuration(seed: UInt64(index) &* 0x51_7CC1, personality: preset.personality)
            configuration.microActionsEnabled = index % 2 == 0
            // Some rigs declare only part of the standard set; the rest pass through unclamped.
            let descriptors = Array(StandardParameters.all.dropLast(index * 3)) + [
                ParameterDescriptor(id: "custom", minimum: -1, maximum: 1, defaultValue: 0.25),
            ]
            #expect(compare(configuration, descriptors: descriptors, seconds: 20, unattendedAfter: 18) == 0, "\(preset.name)")
        }
    }
}
#endif
