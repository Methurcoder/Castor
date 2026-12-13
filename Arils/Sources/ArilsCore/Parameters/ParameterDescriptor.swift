import Foundation

/// Declares one parameter's valid range and neutral value.
///
/// Deformation bindings interpret parameter values as *deviation from
/// `defaultValue`*, so a descriptor is required for every parameter a rig
/// binds — it is what makes "eyes open by default, blink toward 0" and
/// "mouth closed by default, speech opens it" both expressible by the same
/// binding math.
public struct ParameterDescriptor: Codable, Equatable, Sendable, Identifiable {
    public var id: ParameterID
    public var minimum: Float
    public var maximum: Float
    public var defaultValue: Float

    public init(id: ParameterID, minimum: Float, maximum: Float, defaultValue: Float) {
        precondition(minimum <= maximum, "Invalid range for \(id)")
        self.id = id
        self.minimum = minimum
        self.maximum = maximum
        self.defaultValue = min(max(defaultValue, minimum), maximum)
    }

    public var range: ClosedRange<Float> { minimum...maximum }

    public func clamp(_ value: Float) -> Float {
        min(max(value, minimum), maximum)
    }
}

/// The descriptor set for the standard parameter vocabulary.
public enum StandardParameters {
    public static let all: [ParameterDescriptor] = [
        ParameterDescriptor(id: .angleX, minimum: -30, maximum: 30, defaultValue: 0),
        ParameterDescriptor(id: .angleY, minimum: -30, maximum: 30, defaultValue: 0),
        ParameterDescriptor(id: .angleZ, minimum: -30, maximum: 30, defaultValue: 0),
        ParameterDescriptor(id: .eyeLeftOpen, minimum: 0, maximum: 1.2, defaultValue: 1),
        ParameterDescriptor(id: .eyeRightOpen, minimum: 0, maximum: 1.2, defaultValue: 1),
        ParameterDescriptor(id: .eyeBallX, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .eyeBallY, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .mouthOpen, minimum: 0, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .mouthForm, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .bodyAngleX, minimum: -10, maximum: 10, defaultValue: 0),
        ParameterDescriptor(id: .bodyAngleZ, minimum: -10, maximum: 10, defaultValue: 0),
        ParameterDescriptor(id: .bodyY, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .breath, minimum: 0, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .shoulderY, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .hairFrontSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .hairBackSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .armLeftSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .armRightSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .armLeftAngle, minimum: -16, maximum: 16, defaultValue: 0),
        ParameterDescriptor(id: .armRightAngle, minimum: -16, maximum: 16, defaultValue: 0),
        ParameterDescriptor(id: .eyebrowY, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .hemSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .neckwearSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .wingSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .tailSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .objectsSway, minimum: -1, maximum: 1, defaultValue: 0),
        ParameterDescriptor(id: .touchSquash, minimum: 0, maximum: 1, defaultValue: 0),
    ]

    public static func descriptor(for id: ParameterID) -> ParameterDescriptor? {
        all.first { $0.id == id }
    }
}

/// Pulling clothes. Each pullable piece (a hem, an arm) has parameters of its
/// own: where the hand holds it (0...1 across and down), how far the cloth
/// comes toward the viewer (0...1), and which way the held spot leans
/// (-1...1 sideways, viewer's right positive; 0...1 down, nothing lifts).
/// A rig lists them only for the pieces it has.
public enum ClothPullParameters {
    static let grabPrefix = "clothGrab."

    /// Where the hand holds the piece, 0...1 across its layer and down it.
    public static func grab(_ piece: String) -> ParameterID { ParameterID(rawValue: grabPrefix + piece) }
    public static func grabY(_ piece: String) -> ParameterID { ParameterID(rawValue: "clothGrabY." + piece) }
    /// How far the cloth comes toward the viewer, 0...1.
    public static func pull(_ piece: String) -> ParameterID { ParameterID(rawValue: "clothPull." + piece) }
    /// Which way the held spot leans: -1...1 sideways, 0...1 down (nothing lifts).
    public static func pullX(_ piece: String) -> ParameterID { ParameterID(rawValue: "clothPullX." + piece) }
    public static func pullY(_ piece: String) -> ParameterID { ParameterID(rawValue: "clothPullY." + piece) }

    /// The piece a grab parameter belongs to, or nil for any other parameter.
    public static func piece(ofGrab id: ParameterID) -> String? {
        id.rawValue.hasPrefix(grabPrefix) ? String(id.rawValue.dropFirst(grabPrefix.count)) : nil
    }

    public static func descriptors(_ piece: String) -> [ParameterDescriptor] {
        [ParameterDescriptor(id: grab(piece), minimum: 0, maximum: 1, defaultValue: 0),
         ParameterDescriptor(id: grabY(piece), minimum: 0, maximum: 1, defaultValue: 0),
         ParameterDescriptor(id: pull(piece), minimum: 0, maximum: 1, defaultValue: 0),
         ParameterDescriptor(id: pullX(piece), minimum: -1, maximum: 1, defaultValue: 0),
         ParameterDescriptor(id: pullY(piece), minimum: 0, maximum: 1, defaultValue: 0)]
    }
}
