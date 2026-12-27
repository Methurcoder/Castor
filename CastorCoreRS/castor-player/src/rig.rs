//! The parts of an `AvatarRig` the deformation evaluators read, and the
//! little-endian blob Swift writes them into (`RustDeformation.swift`).

use crate::math::{Rect, V2, V3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis3 {
    X,
    Y,
    Z,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwayAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwayProfile {
    RampDown,
    RampUp,
    Bell,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WarpKey {
    pub x_value: f32,
    pub y_value: f32,
    pub offsets: Vec<V2>,
}

/// `ClothPinch`, with parameter-table indices and normalized `held_x`/`held_y`.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothPinch {
    pub held_x: usize,
    pub held_y: usize,
    pub pull: usize,
    pub lean_x: usize,
    pub lean_y: usize,
    pub radius: f32,
    pub gather: V2,
    pub reach: V2,
    pub freedom: Vec<f32>,
}

/// Parameters are indices into the rig's parameter table.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Translate { parameter: usize, gain_x: f32, gain_y: f32 },
    Rotate { parameter: usize, pivot: V2, degrees_per_unit: f32 },
    Rotate3D { parameter: usize, axis: Axis3, pivot: V3, degrees_per_unit: f32 },
    Scale { parameter: usize, pivot: V2, gain_x: f32, gain_y: f32 },
    PerspectiveShift { parameter_x: usize, parameter_y: usize, strength: f32 },
    RegionSway { parameter: usize, region: Rect, axis: SwayAxis, profile: SwayProfile, gain: f32 },
    WarpKeyform { parameter_x: usize, parameter_y: usize, keys: Vec<WarpKey> },
    ClothPinch(ClothPinch),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<V2>,
    pub depths: Vec<f32>,
    pub columns: i64,
    pub rows: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub kind: PartKind,
    /// Index of the first part whose id equals this part's `parentID`.
    pub parent: Option<usize>,
    pub rect: Rect,
    pub pivot: V2,
    pub mesh: Mesh,
    pub ops: Vec<Op>,
}

impl Part {
    /// `AvatarPart.pivotInImage`.
    pub fn pivot_in_image(&self) -> V2 {
        [
            self.rect.min_x() as f32 + self.pivot[0] * self.rect.width() as f32,
            self.rect.min_y() as f32 + self.pivot[1] * self.rect.height() as f32,
        ]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    /// Default of each parameter-table entry (0 for ids the rig does not declare).
    pub defaults: Vec<f32>,
    /// Table index of `angleY`, if any op or descriptor uses it.
    pub angle_y: Option<usize>,
    pub parts: Vec<Part>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BlobError {
    /// Malformed, unsupported version, or inconsistent blob.
    Invalid,
    /// The blob is valid so far but a required allocation failed.
    OutOfMemory,
}

fn reserved<T>(n: usize) -> Result<Vec<T>, BlobError> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|_| BlobError::OutOfMemory)?;
    Ok(values)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], BlobError> {
        let end = self.at.checked_add(n).ok_or(BlobError::Invalid)?;
        let slice = self.data.get(self.at..end).ok_or(BlobError::Invalid)?;
        self.at = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, BlobError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, BlobError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, BlobError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, BlobError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, BlobError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, BlobError> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn count(&mut self, limit: usize) -> Result<usize, BlobError> {
        let n = self.u32()? as usize;
        if n > limit {
            return Err(BlobError::Invalid);
        }
        Ok(n)
    }
    fn rect(&mut self) -> Result<Rect, BlobError> {
        Ok(Rect { x: self.f64()?, y: self.f64()?, w: self.f64()?, h: self.f64()? })
    }
    fn v2(&mut self) -> Result<V2, BlobError> {
        Ok([self.f32()?, self.f32()?])
    }
}

const MAGIC: &[u8; 4] = b"CRIG";
/// Version 2 added `clothPinch` (op tag 7). Version 1 blobs are refused.
const VERSION: u32 = 2;
/// Generous bounds so a corrupt blob cannot request huge allocations.
const MAX_ITEMS: usize = 1 << 22;

impl Rig {
    /// Layout (little-endian): "CRIG", version u32 (2), parameter count u32 +
    /// defaults f32[], angleY index i32 (-1 = none), part count u32, then per
    /// part: kind u8, parent i32, rect f64[4], pivot f32[2], vertex count u32,
    /// vertices f32[2n], depths f32[n], columns i64, rows i64, op count u32,
    /// ops (tag u8 + fields, see `read_op`). Op tags: 0 translate (param u32,
    /// gain x/y f32), 1 rotate (param u32, pivot f32[2], degrees f32), 2
    /// rotate3D (param u32, axis u8, pivot f32[3], degrees f32), 3 scale (param
    /// u32, pivot f32[2], gain x/y f32), 4 perspectiveShift (paramX u32,
    /// paramY u32, strength f32), 5 regionSway (param u32, region f64[4], axis
    /// u8, profile u8, gain f32), 6 warpKeyform (paramX u32, paramY u32, key
    /// count u32, then per key: x f32, y f32, offset count u32, offsets
    /// f32[2n]), 7 clothPinch (heldX/heldY/pull/leanX/leanY u32, radius f32,
    /// gather f32[2], reach f32[2], freedom count u32, freedom f32[n]).
    pub fn from_blob(data: &[u8]) -> Result<Rig, BlobError> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != MAGIC || r.u32()? != VERSION {
            return Err(BlobError::Invalid);
        }
        let parameter_count = r.count(MAX_ITEMS)?;
        let mut defaults = reserved(parameter_count)?;
        for _ in 0..parameter_count {
            defaults.push(r.f32()?);
        }
        let angle_y = match r.i32()? {
            -1 => None,
            i if i >= 0 && (i as usize) < parameter_count => Some(i as usize),
            _ => return Err(BlobError::Invalid),
        };
        let part_count = r.count(MAX_ITEMS)?;
        let mut parts = reserved(part_count)?;
        for _ in 0..part_count {
            let kind = match r.u8()? {
                0 => PartKind::Body,
                1 => PartKind::Head,
                2 => PartKind::HairBack,
                3 => PartKind::HairFront,
                4 => PartKind::EyeLeft,
                5 => PartKind::EyeRight,
                6 => PartKind::Mouth,
                7 => PartKind::Accessory,
                _ => return Err(BlobError::Invalid),
            };
            let parent = match r.i32()? {
                -1 => None,
                i if i >= 0 && (i as usize) < part_count => Some(i as usize),
                _ => return Err(BlobError::Invalid),
            };
            let rect = r.rect()?;
            let pivot = r.v2()?;
            let vertex_count = r.count(MAX_ITEMS)?;
            let mut vertices = reserved(vertex_count)?;
            for _ in 0..vertex_count {
                vertices.push(r.v2()?);
            }
            let mut depths = reserved(vertex_count)?;
            for _ in 0..vertex_count {
                depths.push(r.f32()?);
            }
            let columns = r.i64()?;
            let rows = r.i64()?;
            let op_count = r.count(MAX_ITEMS)?;
            let mut ops = reserved(op_count)?;
            for _ in 0..op_count {
                ops.push(read_op(&mut r, parameter_count)?);
            }
            parts.push(Part { kind, parent, rect, pivot, mesh: Mesh { vertices, depths, columns, rows }, ops });
        }
        if r.at != data.len() {
            return Err(BlobError::Invalid);
        }
        Ok(Rig { defaults, angle_y, parts })
    }
}

fn parameter(r: &mut Reader, count: usize) -> Result<usize, BlobError> {
    let index = r.u32()? as usize;
    if index >= count {
        return Err(BlobError::Invalid);
    }
    Ok(index)
}

fn read_op(r: &mut Reader, count: usize) -> Result<Op, BlobError> {
    Ok(match r.u8()? {
        0 => Op::Translate { parameter: parameter(r, count)?, gain_x: r.f32()?, gain_y: r.f32()? },
        1 => Op::Rotate { parameter: parameter(r, count)?, pivot: r.v2()?, degrees_per_unit: r.f32()? },
        2 => {
            let parameter = parameter(r, count)?;
            let axis = match r.u8()? {
                0 => Axis3::X,
                1 => Axis3::Y,
                2 => Axis3::Z,
                _ => return Err(BlobError::Invalid),
            };
            let pivot = [r.f32()?, r.f32()?, r.f32()?];
            Op::Rotate3D { parameter, axis, pivot, degrees_per_unit: r.f32()? }
        }
        3 => Op::Scale { parameter: parameter(r, count)?, pivot: r.v2()?, gain_x: r.f32()?, gain_y: r.f32()? },
        4 => Op::PerspectiveShift { parameter_x: parameter(r, count)?, parameter_y: parameter(r, count)?, strength: r.f32()? },
        5 => {
            let parameter = parameter(r, count)?;
            let region = r.rect()?;
            let axis = match r.u8()? {
                0 => SwayAxis::Horizontal,
                1 => SwayAxis::Vertical,
                _ => return Err(BlobError::Invalid),
            };
            let profile = match r.u8()? {
                0 => SwayProfile::RampDown,
                1 => SwayProfile::RampUp,
                2 => SwayProfile::Bell,
                _ => return Err(BlobError::Invalid),
            };
            Op::RegionSway { parameter, region, axis, profile, gain: r.f32()? }
        }
        6 => {
            let parameter_x = parameter(r, count)?;
            let parameter_y = parameter(r, count)?;
            let key_count = r.count(MAX_ITEMS)?;
            let mut keys = reserved(key_count)?;
            for _ in 0..key_count {
                let x_value = r.f32()?;
                let y_value = r.f32()?;
                let n = r.count(MAX_ITEMS)?;
                let mut offsets = reserved(n)?;
                for _ in 0..n {
                    offsets.push(r.v2()?);
                }
                keys.push(WarpKey { x_value, y_value, offsets });
            }
            Op::WarpKeyform { parameter_x, parameter_y, keys }
        }
        7 => {
            let held_x = parameter(r, count)?;
            let held_y = parameter(r, count)?;
            let pull = parameter(r, count)?;
            let lean_x = parameter(r, count)?;
            let lean_y = parameter(r, count)?;
            let radius = r.f32()?;
            let gather = r.v2()?;
            let reach = r.v2()?;
            let freedom_count = r.count(MAX_ITEMS)?;
            let mut freedom = reserved(freedom_count)?;
            for _ in 0..freedom_count {
                freedom.push(r.f32()?);
            }
            Op::ClothPinch(ClothPinch {
                held_x,
                held_y,
                pull,
                lean_x,
                lean_y,
                radius,
                gather,
                reach,
                freedom,
            })
        }
        _ => return Err(BlobError::Invalid),
    })
}
