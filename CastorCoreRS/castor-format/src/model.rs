//! Typed avatar archive model (mirrors `ArilsPlayer`'s Codable types).

/// One decoded archive, in the same shape the Swift reader builds.
#[derive(Debug, Clone, PartialEq)]
pub enum ArchiveContents {
    Single(AvatarArchive),
    Quality(QualityAvatarArchive),
}

impl ArchiveContents {
    pub fn kind(&self) -> ArchiveKind {
        match self {
            ArchiveContents::Single(_) => ArchiveKind::Single,
            ArchiveContents::Quality(_) => ArchiveKind::Quality,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Single,
    Quality,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedArchive {
    pub contents: ArchiveContents,
}

impl ParsedArchive {
    pub fn kind(&self) -> ArchiveKind {
        self.contents.kind()
    }
}

/// A texture entry: its name and a byte range inside the original input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureRef {
    pub name: String,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AvatarArchive {
    pub rig: AvatarRig,
    /// Sorted by UTF-8 byte order, the order the result blob uses.
    pub textures: Vec<TextureRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AvatarRig {
    pub format_version: i64,
    pub image_width: i64,
    pub image_height: i64,
    pub parts: Vec<AvatarPart>,
    pub parameters: Vec<ParameterDescriptor>,
    pub physics: PhysicsRig,
    pub validated_pose_limits: ValidatedPoseLimits,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AvatarPart {
    pub id: String,
    pub kind: PartKind,
    pub parent_id: Option<String>,
    pub rect: Rect,
    pub pivot: [f32; 2],
    pub z_order: i64,
    pub opacity: f32,
    pub mesh: DeformableMesh,
    pub deformations: Vec<DeformationOp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Body,
    Head,
    HairBack,
    HairFront,
    EyeLeft,
    EyeRight,
    Mouth,
    Accessory,
}

impl PartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PartKind::Body => "body",
            PartKind::Head => "head",
            PartKind::HairBack => "hairBack",
            PartKind::HairFront => "hairFront",
            PartKind::EyeLeft => "eyeLeft",
            PartKind::EyeRight => "eyeRight",
            PartKind::Mouth => "mouth",
            PartKind::Accessory => "accessory",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "body" => PartKind::Body,
            "head" => PartKind::Head,
            "hairBack" => PartKind::HairBack,
            "hairFront" => PartKind::HairFront,
            "eyeLeft" => PartKind::EyeLeft,
            "eyeRight" => PartKind::EyeRight,
            "mouth" => PartKind::Mouth,
            "accessory" => PartKind::Accessory,
            _ => return None,
        })
    }
}

/// Raw CGRect components (`origin.x`, `origin.y`, `size.width`, `size.height`).
/// Negative sizes are preserved, as Swift's decoder preserves them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeformableMesh {
    pub vertices: Vec<[f32; 2]>,
    pub depths: Vec<f32>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub columns: i64,
    pub rows: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParameterDescriptor {
    pub id: String,
    pub minimum: f32,
    pub maximum: f32,
    pub default_value: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhysicsRig {
    pub channels: Vec<SwayChannel>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwayChannel {
    pub output: String,
    pub frequency: f32,
    pub damping_ratio: f32,
    pub head_drive: f32,
    pub breeze: f32,
}

/// Sanitized pose limits (Swift's `ValidatedPoseLimits` initializer rules).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValidatedPoseLimits {
    pub minimum_yaw_degrees: f32,
    pub maximum_yaw_degrees: f32,
    pub minimum_pitch_degrees: f32,
    pub maximum_pitch_degrees: f32,
}

impl ValidatedPoseLimits {
    pub const LEGACY_DEFAULT: ValidatedPoseLimits = ValidatedPoseLimits {
        minimum_yaw_degrees: -20.0,
        maximum_yaw_degrees: 20.0,
        minimum_pitch_degrees: -6.0,
        maximum_pitch_degrees: 6.0,
    };

    /// Mirrors `ValidatedPoseLimits.finiteMinimum` / `finiteMaximum` bit for
    /// bit, including signed zero: non-finite values become +0, finite values
    /// are clamped to one side of zero.
    pub fn new(
        minimum_yaw_degrees: f32,
        maximum_yaw_degrees: f32,
        minimum_pitch_degrees: f32,
        maximum_pitch_degrees: f32,
    ) -> Self {
        Self {
            minimum_yaw_degrees: finite_minimum(minimum_yaw_degrees),
            maximum_yaw_degrees: finite_maximum(maximum_yaw_degrees),
            minimum_pitch_degrees: finite_minimum(minimum_pitch_degrees),
            maximum_pitch_degrees: finite_maximum(maximum_pitch_degrees),
        }
    }
}

fn finite_minimum(value: f32) -> f32 {
    if !value.is_finite() {
        0.0
    } else if 0.0 < value {
        0.0
    } else {
        value
    }
}

fn finite_maximum(value: f32) -> f32 {
    if !value.is_finite() {
        0.0
    } else if 0.0 >= value {
        0.0
    } else {
        value
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeformationOp {
    Translate {
        parameter: String,
        gain_x: f32,
        gain_y: f32,
    },
    Rotate {
        parameter: String,
        pivot: [f32; 2],
        degrees_per_unit: f32,
    },
    Rotate3D {
        parameter: String,
        axis: Rotation3DAxis,
        pivot: [f32; 3],
        degrees_per_unit: f32,
    },
    Scale {
        parameter: String,
        pivot: [f32; 2],
        gain_x: f32,
        gain_y: f32,
    },
    PerspectiveShift {
        parameter_x: String,
        parameter_y: String,
        strength: f32,
    },
    RegionSway {
        parameter: String,
        region: Rect,
        axis: SwayAxis,
        profile: SwayProfile,
        gain: f32,
    },
    WarpKeyform {
        parameter_x: String,
        parameter_y: String,
        keys: Vec<WarpKeyformKey>,
    },
    ClothPinch(ClothPinch),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation3DAxis {
    X,
    Y,
    Z,
}

impl Rotation3DAxis {
    pub fn as_str(self) -> &'static str {
        match self {
            Rotation3DAxis::X => "x",
            Rotation3DAxis::Y => "y",
            Rotation3DAxis::Z => "z",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwayAxis {
    Horizontal,
    Vertical,
}

impl SwayAxis {
    pub fn as_str(self) -> &'static str {
        match self {
            SwayAxis::Horizontal => "horizontal",
            SwayAxis::Vertical => "vertical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwayProfile {
    RampDown,
    RampUp,
    Bell,
}

impl SwayProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            SwayProfile::RampDown => "rampDown",
            SwayProfile::RampUp => "rampUp",
            SwayProfile::Bell => "bell",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WarpKeyformKey {
    pub parameter_x_value: f32,
    pub parameter_y_value: f32,
    pub vertex_offsets: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClothPinch {
    pub held_x: String,
    pub held_y: String,
    pub pull: String,
    pub lean_x: String,
    pub lean_y: String,
    pub radius: f32,
    pub gather: [f32; 2],
    pub reach: [f32; 2],
    pub freedom: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QualityAvatarArchive {
    pub format_version: i64,
    pub front: AvatarArchive,
    pub side: AvatarArchive,
    pub side_direction: QualitySideDirection,
    pub registration: QualityViewRegistration,
    pub assessment: QualityPairAssessment,
    pub preferred_presentation_mode: QualityPresentationMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualitySideDirection {
    Left,
    Right,
}

impl QualitySideDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            QualitySideDirection::Left => "left",
            QualitySideDirection::Right => "right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityPresentationMode {
    TwoD,
    ThreeD,
}

impl QualityPresentationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            QualityPresentationMode::TwoD => "twoD",
            QualityPresentationMode::ThreeD => "threeD",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QualityViewRegistration {
    pub front_neck: [f32; 2],
    pub side_neck: [f32; 2],
    pub side_scale: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QualityPairAssessment {
    pub same_character_confidence: f32,
    pub face_readability_confidence: f32,
    pub warnings: Vec<QualityPairWarning>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum QualityPairWarning {
    ExpressionNotReliable {
        confidence: f32,
    },
    PossibleDifferentCharacter {
        file_name: String,
        probability: f32,
    },
}
