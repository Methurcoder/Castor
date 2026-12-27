#if CASTOR_RUST_CORE
import CCastorCore
import Foundation

import ArilsCore

/// Owner of the Rust motion controller (CastorCoreRS/castor-motion): every
/// layer, the cue bus and the hair physics run in Rust; each frame passes the
/// inputs and receives the resolved parameters.
final class RustMotion {
    private let handle: OpaquePointer
    private var table: [ParameterID]
    private var index: [ParameterID: Int]
    private var values: [Float]
    private var present: [UInt8]
    /// Set when an FFI call reports an error (including a caught panic). The
    /// controller then drops this owner and finishes the session in Swift.
    private(set) var failed = false
    #if DEBUG
    /// Test hook (Debug builds only): fail the next update once, as a caught
    /// panic on the Rust handle would, so MotionController falls back to Swift.
    var debugFailNextUpdate = false
    #endif

    init?(descriptors: [ParameterDescriptor], configuration: MotionController.Configuration) {
        #if DEBUG
        // The linked Rust library is a Release build; tell it this Swift
        // binary uses Debug math (separate sin/cos calls), so motion matches.
        castor_core_set_swift_debug_math(1)
        #endif
        var table: [ParameterID] = []
        var index: [ParameterID: Int] = [:]
        var described: [ParameterID: ParameterDescriptor] = [:]
        func add(_ id: ParameterID) {
            guard index[id] == nil else { return }
            index[id] = table.count
            table.append(id)
        }
        // ParameterValues keeps the first descriptor of an id.
        for descriptor in descriptors where described[descriptor.id] == nil {
            described[descriptor.id] = descriptor
            add(descriptor.id)
        }
        for id in StandardParameters.all.map(\.id) { add(id) }
        for channel in configuration.swayChannels { add(channel.output) }

        var names = Data()
        for id in table { names.append(contentsOf: Array(id.rawValue.utf8)); names.append(0) }
        let has = table.map { described[$0] == nil ? UInt8(0) : 1 }
        let minimums = table.map { described[$0]?.minimum ?? 0 }
        let maximums = table.map { described[$0]?.maximum ?? 0 }
        let defaults = table.map { described[$0]?.defaultValue ?? 0 }
        let personality = configuration.personality
        var config = CastorMotionConfiguration(
            seed: configuration.seed, sneeze_interval: configuration.sneezeInterval,
            hesitation: personality.hesitation, responsiveness: personality.responsiveness,
            idle_amplitude: personality.idleAmplitude, blink_rate: personality.blinkRate,
            fidget_rate: personality.fidgetRate, shyness: personality.shyness,
            expressiveness: personality.expressiveness,
            micro_actions_enabled: configuration.microActionsEnabled ? 1 : 0,
            head_turn_gain: configuration.headTurnGain)
        let channels = configuration.swayChannels.map {
            CastorMotionSwayChannel(output: UInt32(index[$0.output]!), frequency: $0.frequency,
                                    damping_ratio: $0.dampingRatio, head_drive: $0.headDrive, breeze: $0.breeze)
        }
        var created: OpaquePointer?
        let status = names.withUnsafeBytes { n in
            has.withUnsafeBufferPointer { h in
                minimums.withUnsafeBufferPointer { lo in
                    maximums.withUnsafeBufferPointer { hi in
                        defaults.withUnsafeBufferPointer { de in
                            channels.withUnsafeBufferPointer { ch in
                                castor_motion_controller_create(
                                    n.bindMemory(to: UInt8.self).baseAddress, n.count, table.count,
                                    h.baseAddress, lo.baseAddress, hi.baseAddress, de.baseAddress,
                                    &config, ch.baseAddress, ch.count, &created)
                            }
                        }
                    }
                }
            }
        }
        guard status == 0, let created else { return nil }
        handle = created
        self.table = table
        self.index = index
        values = [Float](repeating: 0, count: table.count)
        present = [UInt8](repeating: 0, count: table.count)
    }

    deinit { castor_motion_controller_destroy(handle) }

    /// Resolves a parameter id to its table index, extending the table (as
    /// unregistered, pass-through) for ids only a tug input mentions.
    private func ensureIndex(_ id: ParameterID) -> Int? {
        if let existing = index[id] { return existing }
        var added = 0
        guard castor_motion_controller_add_parameter(handle, &added) == 0,
              added == table.count else {
            failed = true
            return nil
        }
        index[id] = added
        table.append(id)
        values.append(0)
        present.append(0)
        return added
    }

    private static func code(_ behavior: MotionBehavior) -> Int32 {
        switch behavior {
        case .idle: 0
        case .listening: 1
        case .thinking: 2
        case .speaking: 3
        case .surprised: 4
        }
    }

    func update(at time: Double, inputs: MotionInputs) -> [ParameterID: Float]? {
        guard !failed else { return nil }
        #if DEBUG
        if debugFailNextUpdate {
            debugFailNextUpdate = false
            failed = true
            return nil
        }
        #endif
        var raw = CastorMotionInputs()
        if let pointer = inputs.pointer { raw.has_pointer = 1; raw.pointer_x = pointer.x; raw.pointer_y = pointer.y }
        raw.is_speaking = inputs.isSpeaking ? 1 : 0
        if let lip = inputs.lipSync {
            raw.has_lip_sync = 1; raw.lip_open = lip.open; raw.lip_form = lip.form; raw.lip_smoothing = lip.smoothing
        }
        if let petting = inputs.petting {
            raw.has_petting = 1
            raw.petting_x = petting.position.x; raw.petting_y = petting.position.y
            raw.petting_velocity_x = petting.velocity.x; raw.petting_velocity_y = petting.velocity.y
        }
        raw.energy = inputs.energy
        if let pitch = inputs.headPitch { raw.has_head_pitch = 1; raw.head_pitch = pitch }
        if let face = inputs.faceTracking {
            raw.has_face_tracking = 1
            raw.face_yaw = face.yawDegrees; raw.face_pitch = face.pitchDegrees; raw.face_roll = face.rollDegrees
            raw.face_left_eye = face.leftEyeAspectRatio; raw.face_right_eye = face.rightEyeAspectRatio
            raw.face_mouth = face.mouthAspectRatio; raw.face_confidence = face.confidence
        }
        raw.face_tracking_blend = inputs.faceTrackingBlend
        raw.behavior = Self.code(inputs.behavior)
        if let hesitation = inputs.hesitation { raw.has_hesitation = 1; raw.hesitation = hesitation }
        if let level = inputs.listenerVoiceLevel { raw.has_listener_voice_level = 1; raw.listener_voice_level = level }
        if let tug = inputs.tug {
            guard let grab = ensureIndex(tug.grab),
                  let grabY = ensureIndex(tug.grabY),
                  let pull = ensureIndex(tug.pull),
                  let pullX = ensureIndex(tug.pullX),
                  let pullY = ensureIndex(tug.pullY) else { return nil }
            raw.has_tug = 1
            raw.tug_grab = UInt32(grab)
            raw.tug_grab_y = UInt32(grabY)
            raw.tug_pull = UInt32(pull)
            raw.tug_pull_x = UInt32(pullX)
            raw.tug_pull_y = UInt32(pullY)
            raw.tug_grab_value_x = tug.grabValue.x
            raw.tug_grab_value_y = tug.grabValue.y
            raw.tug_offset_x = tug.offset.x
            raw.tug_offset_y = tug.offset.y
        }

        let count = table.count
        let status = values.withUnsafeMutableBufferPointer { v in
            present.withUnsafeMutableBufferPointer { p in
                castor_motion_controller_update(handle, time, &raw, v.baseAddress, p.baseAddress, count)
            }
        }
        guard status == 0 else {
            failed = true
            return nil
        }
        RustCoreActivity.recordRust(.motion)
        var result: [ParameterID: Float] = [:]
        result.reserveCapacity(count)
        for i in 0..<count where present[i] != 0 { result[table[i]] = values[i] }
        return result
    }

    func requestSneeze() { castor_motion_controller_request_sneeze(handle) }

    func requestMicroAction(_ kind: MicroActionLayer.Kind) {
        let code: Int32 = switch kind {
        case .glance: 0
        case .weightShift: 1
        case .sigh: 2
        case .yawn: 3
        case .doze: 4
        }
        castor_motion_controller_request_micro_action(handle, code)
    }

    var nodCount: Int { Int(castor_motion_controller_nod_count(handle)) }

    var appliedBehavior: MotionBehavior {
        switch castor_motion_controller_applied_behavior(handle) {
        case 1: .listening
        case 2: .thinking
        case 3: .speaking
        case 4: .surprised
        default: .idle
        }
    }

    var microActionHistory: [(kind: MicroActionLayer.Kind, start: Double)] {
        let kinds: [MicroActionLayer.Kind] = [.glance, .weightShift, .sigh, .yawn, .doze]
        return (0..<castor_motion_controller_history_count(handle)).compactMap { i in
            var kind: Int32 = 0, start: Double = 0
            guard castor_motion_controller_history_entry(handle, i, &kind, &start) == 0,
                  kinds.indices.contains(Int(kind)) else { return nil }
            return (kinds[Int(kind)], start)
        }
    }
}
#endif
