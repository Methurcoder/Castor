#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

private let parityPieceA = "parityHem"
private let parityPieceB = "paritySleeve"
/// Never added to any test's parameter table: exercises the unregistered
/// parameter path of `ParameterValues`/`RustMotion`.
private let parityPieceMissing = "parityMissing"

/// All seven sway outputs, plus out-of-range and non-finite channel settings
/// that both implementations must sanitize the same way.
private func paritySwayChannels() -> [SwayChannelSettings] {
    [
        SwayChannelSettings(output: .hairFrontSway, frequency: 1.7, dampingRatio: 0.25, headDrive: 0.9, breeze: 0.25),
        SwayChannelSettings(output: .hairBackSway, frequency: 1.0, dampingRatio: 0.30, headDrive: 1.2, breeze: 0.35),
        SwayChannelSettings(output: .neckwearSway, frequency: 1.5, dampingRatio: 0.24, headDrive: 1.1, breeze: 0.3),
        SwayChannelSettings(output: .objectsSway, frequency: 1.3, dampingRatio: 0.22, headDrive: 1.0, breeze: 0.3),
        SwayChannelSettings(output: .hemSway, frequency: 0.85, dampingRatio: 0.24, headDrive: 0.85, breeze: 0.22),
        SwayChannelSettings(output: .tailSway, frequency: 0.9, dampingRatio: 0.22, headDrive: 0.9, breeze: 0.45),
        SwayChannelSettings(output: .wingSway, frequency: 0.75, dampingRatio: 0.26, headDrive: 0.6, breeze: 0.35),
        // Extreme, out-of-range values.
        SwayChannelSettings(output: .hairFrontSway, frequency: 120, dampingRatio: -5, headDrive: 99, breeze: -3),
        SwayChannelSettings(output: .hemSway, frequency: 0.001, dampingRatio: 9, headDrive: -99, breeze: 50),
        SwayChannelSettings(output: .neckwearSway, frequency: 0.05, dampingRatio: 0, headDrive: -10, breeze: 0),
        SwayChannelSettings(output: .objectsSway, frequency: 12, dampingRatio: 2, headDrive: 10, breeze: 10),
        // Non-finite values.
        SwayChannelSettings(output: .tailSway, frequency: .nan, dampingRatio: .nan, headDrive: .infinity, breeze: .nan),
        SwayChannelSettings(output: .wingSway, frequency: -.infinity, dampingRatio: .infinity,
                            headDrive: -.infinity, breeze: .infinity),
    ]
}

private func parityDescriptors() -> [ParameterDescriptor] {
    StandardParameters.all
        + ClothPullParameters.descriptors(parityPieceA)
        + ClothPullParameters.descriptors(parityPieceB)
}

/// Grab -> pull -> release on A, a direct switch to B while A snaps back, a
/// switch to a piece whose ids are absent from the parameter table, a quiet
/// stretch that lets every pull settle out, then non-finite and out-of-range
/// tug values.
private func parityTug(at time: Double) -> TugInput? {
    let cycle = time.truncatingRemainder(dividingBy: 12)
    func input(_ piece: String, grab: SIMD2<Float>, offset: SIMD2<Float>) -> TugInput {
        TugInput(grab: ClothPullParameters.grab(piece),
                 grabY: ClothPullParameters.grabY(piece),
                 pull: ClothPullParameters.pull(piece),
                 pullX: ClothPullParameters.pullX(piece),
                 pullY: ClothPullParameters.pullY(piece),
                 grabValue: grab, offset: offset)
    }
    if cycle < 1.0 {
        let t = Float(cycle)
        return input(parityPieceA, grab: SIMD2<Float>(0.25, 0.7), offset: SIMD2<Float>(t * 0.8, -0.2))
    } else if cycle < 2.5 {
        let t = Float(cycle - 1.0)
        return input(parityPieceA, grab: SIMD2<Float>(0.6, 0.3),
                     offset: SIMD2<Float>(0.8 + t * 0.2, -0.6 + t * 0.5))
    } else if cycle < 4.5 {
        let t = Float(cycle - 2.5)
        return input(parityPieceB, grab: SIMD2<Float>(0.4, 0.8),
                     offset: SIMD2<Float>(-0.7 + t * 0.3, 0.4 + t * 0.5))
    } else if cycle < 6.5 {
        let t = Float(cycle - 4.5)
        return input(parityPieceMissing, grab: SIMD2<Float>(0.8, 0.2), offset: SIMD2<Float>(0.3, t * 1.2))
    } else if cycle < 9.0 {
        return nil
    } else if cycle < 10.5 {
        return input(parityPieceA, grab: SIMD2<Float>(.nan, .infinity),
                     offset: SIMD2<Float>(.nan, -.infinity))
    } else if cycle < 11.5 {
        return input(parityPieceB, grab: SIMD2<Float>(-2, 3), offset: SIMD2<Float>(4, -5))
    }
    return nil
}

/// A scripted session that visits every layer: idle with moving, resting and
/// non-finite pointers; listening with and without the user's voice; thinking
/// with finite and non-finite hesitation; speaking with procedural and audio
/// lip sync (finite and non-finite); a surprise with finite and non-finite
/// host head pitch; petting; face tracking (finite and non-finite); tugging
/// several pieces; and non-finite energy.
private func inputs(at time: Double, step: Int) -> MotionInputs {
    var i = MotionInputs()
    let phase = Int(time / 1.5) % 12
    let t = Float(time)
    switch phase {
    case 0:
        i.pointer = SIMD2<Float>(sin(t * 1.7) * 0.8, cos(t * 1.1) * 0.5)
    case 1:
        i.pointer = SIMD2<Float>(0.2, -0.1)
        i.behavior = .listening
        i.listenerVoiceLevel = step % 90 < 50 ? 0.4 : 0.02
    case 2:
        i.behavior = .listening
    case 3:
        i.behavior = .thinking
        switch step % 4 {
        case 0: i.hesitation = 0.8
        case 1: i.hesitation = .nan
        case 2: i.hesitation = .infinity
        default: i.hesitation = -.infinity
        }
    case 4:
        i.isSpeaking = true
        switch step % 4 {
        case 0: i.energy = 0.8
        case 1: i.energy = .nan
        case 2: i.energy = .infinity
        default: i.energy = -.infinity
        }
    case 5:
        i.isSpeaking = true
        i.lipSync = LipSyncFrame(open: (sin(t * 9) + 1) / 2, form: sin(t * 3), smoothing: 0.3)
    case 6:
        i.behavior = .surprised
        switch step % 4 {
        case 0: i.headPitch = sin(t) * 6
        case 1: i.headPitch = .nan
        case 2: i.headPitch = .infinity
        default: i.headPitch = -.infinity
        }
    case 7:
        i.petting = PettingInput(position: SIMD2<Float>(sin(t * 4) * 0.6, 0.3),
                                 velocity: SIMD2<Float>(cos(t * 4) * 2.4, 0.2))
        if step % 11 == 0 {
            i.petting = PettingInput(position: SIMD2<Float>(.nan, 0.3), velocity: SIMD2<Float>(.infinity, 0.2))
        }
    case 8:
        switch step % 3 {
        case 0:
            // Non-finite landmarks with a valid blend/confidence: each field
            // must contribute neutral 0, not its lower clamp bound.
            i.faceTracking = FaceTrackingInput(yawDegrees: .nan, pitchDegrees: .infinity, rollDegrees: -.infinity,
                                               leftEyeAspectRatio: .nan, rightEyeAspectRatio: .infinity,
                                               mouthAspectRatio: -.infinity, confidence: 0.9)
            i.faceTrackingBlend = 0.8
        case 1:
            i.faceTracking = FaceTrackingInput(yawDegrees: sin(t) * 30, pitchDegrees: cos(t) * 12, rollDegrees: 4,
                                               leftEyeAspectRatio: 0.3, rightEyeAspectRatio: 0.12,
                                               mouthAspectRatio: 0.5, confidence: 0.9)
            i.faceTrackingBlend = step % 2 == 0 ? .nan : .infinity
        default:
            i.faceTracking = FaceTrackingInput(yawDegrees: sin(t) * 30, pitchDegrees: cos(t) * 12, rollDegrees: 4,
                                               leftEyeAspectRatio: 0.3, rightEyeAspectRatio: 0.12,
                                               mouthAspectRatio: 0.5, confidence: 0.9)
            i.faceTrackingBlend = 0.8
        }
    case 9:
        switch step % 3 {
        case 0: i.pointer = SIMD2<Float>(.nan, 0.2)
        case 1: i.pointer = SIMD2<Float>(.infinity, -0.4)
        default: i.pointer = SIMD2<Float>(-.infinity, 0.1)
        }
        i.energy = step % 2 == 0 ? .nan : .infinity
        i.hesitation = step % 2 == 0 ? -.infinity : .nan
    case 10:
        i.isSpeaking = true
        let open: Float = step % 4 == 0 ? .nan : (step % 4 == 1 ? .infinity : (step % 4 == 2 ? -.infinity : 0.5))
        let form: Float = step % 3 == 0 ? .nan : (step % 3 == 1 ? .infinity : -.infinity)
        let smoothing: Float = step % 5 == 0 ? .nan : (step % 5 == 1 ? .infinity : 1.5)
        i.lipSync = LipSyncFrame(open: open, form: form, smoothing: smoothing)
        i.energy = step % 2 == 0 ? -.infinity : .nan
        i.hesitation = step % 2 == 0 ? .infinity : -.infinity
    default:
        i.pointer = SIMD2<Float>(.nan, .nan)
        i.headPitch = .nan
        let confidence: Float = step % 2 == 0 ? .infinity : 0.8
        i.faceTracking = FaceTrackingInput(yawDegrees: .infinity, pitchDegrees: -.infinity, rollDegrees: .nan,
                                           leftEyeAspectRatio: .infinity, rightEyeAspectRatio: .nan,
                                           mouthAspectRatio: .nan, confidence: confidence)
        i.faceTrackingBlend = 0.7
        i.hesitation = .nan
    }
    if let tug = parityTug(at: time) { i.tug = tug }
    return i
}

private func bitEqual(_ a: [ParameterID: Float], _ b: [ParameterID: Float]) -> Bool {
    guard a.count == b.count else { return false }
    for (id, value) in a {
        guard let other = b[id], value.bitPattern == other.bitPattern else { return false }
    }
    return true
}

private func compare(_ configuration: MotionController.Configuration, descriptors: [ParameterDescriptor],
                     seconds: Double, unattendedAfter: Double) -> Int {
    let swift = MotionController(descriptors: descriptors, configuration: configuration, backend: .swift)
    let rust = MotionController(descriptors: descriptors, configuration: configuration, backend: .rust)
    #expect(!swift.usesRust)
    #expect(rust.usesRust)
    var stayedOnRust = rust.usesRust && !swift.usesRust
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
        if !rust.usesRust || swift.usesRust {
            stayedOnRust = false
            mismatches += 1
        }
        let a = swift.update(at: time, inputs: frame)
        let b = rust.update(at: time, inputs: frame)
        if !(a == b && bitEqual(a, b)) { mismatches += 1 }
        step += 1
        // Mostly 60 fps, with dropped frames, a long pause, and a repeated
        // timestamp (a host rendering two frames at the same time).
        if step % 211 != 210 {
            time += step % 97 == 0 ? 0.3 : (step % 1500 == 0 ? 4 : 1 / 60)
        }
    }
    #expect(stayedOnRust, "the Rust controller must stay on Rust")
    #expect(rust.usesRust)
    #expect(!swift.usesRust)
    if swift.nodCount != rust.nodCount { mismatches += 1 }
    if swift.appliedBehavior != rust.appliedBehavior { mismatches += 1 }
    if swift.microActionHistory.map({ "\($0.kind)@\($0.start)" }) != rust.microActionHistory.map({ "\($0.kind)@\($0.start)" }) {
        mismatches += 1
    }
    return mismatches
}

@Test func rustAndSwiftMotionMatchAcrossASession() {
    var configuration = MotionController.Configuration(seed: 7)
    configuration.swayChannels = paritySwayChannels()
    #expect(compare(configuration, descriptors: parityDescriptors(),
                    seconds: 60, unattendedAfter: 54) == 0)
}

@Test func rustAndSwiftMotionMatchWhenLeftAlone() {
    // Long boredom: sighs, yawns and dozing start on their own.
    var configuration = MotionController.Configuration(seed: 99, sneezeInterval: 30, personality: .clumsy)
    configuration.headTurnGain = 2
    configuration.swayChannels = paritySwayChannels()
    #expect(compare(configuration, descriptors: StandardParameters.all, seconds: 260, unattendedAfter: 0) == 0)
}

@Test func rustAndSwiftMotionMatchWithOtherPersonalitiesAndTables() {
    for (index, preset) in MotionPersonality.presets.enumerated() {
        var configuration = MotionController.Configuration(seed: UInt64(index) &* 0x51_7CC1, personality: preset.personality)
        configuration.microActionsEnabled = index % 2 == 0
        configuration.swayChannels = paritySwayChannels()
        // Some rigs declare only part of the standard set; the rest pass through unclamped.
        let descriptors = Array(StandardParameters.all.dropLast(index * 3)) + [
            ParameterDescriptor(id: "custom", minimum: -1, maximum: 1, defaultValue: 0.25),
        ] + ClothPullParameters.descriptors(parityPieceA)
        #expect(compare(configuration, descriptors: descriptors, seconds: 24, unattendedAfter: 22) == 0, "\(preset.name)")
    }
}

@Test func rustAndSwiftMotionMatchAcrossManySeeds() {
    var configuration = MotionController.Configuration(seed: 0)
    configuration.swayChannels = paritySwayChannels()
    let descriptors = parityDescriptors()
    for index in 0..<24 {
        let seed = UInt64(index) &* 0x9E37_79B9_7F4A_7C15 &+ 0xD1B5_4A32_D192_ED03
        configuration.seed = seed
        configuration.personality = MotionPersonality.presets[index % MotionPersonality.presets.count].personality
        configuration.microActionsEnabled = index % 3 != 0
        #expect(compare(configuration, descriptors: descriptors, seconds: 18, unattendedAfter: 16) == 0,
                "seed \(seed)")
    }
}
#endif
