//! Rig data for the surface modules (`SurfaceGrip`, `SurfacePatch`,
//! `SurfaceInteraction`, `ClothGrip`). Swift writes one little-endian
//! `CSUR` version-1 blob per rig; it carries the parts, meshes, op subset and
//! parameter-id table those ports read.

use crate::math::{Rect, V2};
use crate::rig::{ClothPinch, Op, PartKind};

/// A borrowed list of 3D float vertices stored as `x, y, z` triples.
#[derive(Clone, Copy)]
pub struct V3Slice<'a> {
    data: &'a [f32],
}

impl<'a> V3Slice<'a> {
    pub fn new(data: &'a [f32]) -> Option<V3Slice<'a>> {
        if data.len() % 3 != 0 {
            return None;
        }
        Some(V3Slice { data })
    }

    pub fn count(&self) -> usize {
        self.data.len() / 3
    }

    pub fn as_slice(&self) -> &'a [f32] {
        self.data
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceParameter {
    pub id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceMesh {
    pub vertices: Vec<V2>,
    pub depths: Vec<f32>,
    pub uvs: Vec<V2>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfacePart {
    pub id: String,
    pub kind: PartKind,
    pub rect: Rect,
    pub z_order: i64,
    pub opacity: f32,
    pub mesh: SurfaceMesh,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceRig {
    pub image_width: i64,
    pub image_height: i64,
    pub parameters: Vec<SurfaceParameter>,
    pub parts: Vec<SurfacePart>,
}

impl SurfaceRig {
    pub fn first_part_of_kind(&self, kind: PartKind) -> Option<(usize, &SurfacePart)> {
        self.parts.iter().enumerate().find(|(_, part)| part.kind == kind)
    }

    pub fn part_index_by_id(&self, id: &[u8]) -> Option<usize> {
        self.parts.iter().position(|part| part.id.as_bytes() == id)
    }

    /// Indices into `parts` in draw order (`zOrder` ascending, stable).
    pub fn parts_in_draw_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.parts.len()).collect();
        order.sort_by_key(|&index| self.parts[index].z_order);
        order
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SurfaceBlobError {
    Invalid,
    OutOfMemory,
}

fn reserved<T>(n: usize) -> Result<Vec<T>, SurfaceBlobError> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|_| SurfaceBlobError::OutOfMemory)?;
    Ok(values)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SurfaceBlobError> {
        let end = self.at.checked_add(n).ok_or(SurfaceBlobError::Invalid)?;
        let slice = self.data.get(self.at..end).ok_or(SurfaceBlobError::Invalid)?;
        self.at = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, SurfaceBlobError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, SurfaceBlobError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, SurfaceBlobError> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, SurfaceBlobError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, SurfaceBlobError> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn count(&mut self, limit: usize) -> Result<usize, SurfaceBlobError> {
        let n = self.u32()? as usize;
        if n > limit {
            return Err(SurfaceBlobError::Invalid);
        }
        Ok(n)
    }
    fn rect(&mut self) -> Result<Rect, SurfaceBlobError> {
        Ok(Rect { x: self.f64()?, y: self.f64()?, w: self.f64()?, h: self.f64()? })
    }
    fn v2(&mut self) -> Result<V2, SurfaceBlobError> {
        Ok([self.f32()?, self.f32()?])
    }
    fn string(&mut self, limit: usize) -> Result<String, SurfaceBlobError> {
        let length = self.count(limit)?;
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_owned())
            .map_err(|_| SurfaceBlobError::Invalid)
    }
}

const MAGIC: &[u8; 4] = b"CSUR";
const VERSION: u32 = 1;
const MAX_PARAMETERS: usize = 4096;
const MAX_PARTS: usize = 4096;
const MAX_ID_BYTES: usize = 4096;
const MAX_VERTICES: usize = 1 << 20;
const MAX_DEPTHS: usize = 1 << 20;
const MAX_UVS: usize = 1 << 20;
const MAX_INDICES: usize = 1 << 22;
const MAX_OPS: usize = 1 << 16;
const MAX_FREEDOM: usize = 1 << 20;

impl SurfaceRig {
    /// Layout (little-endian): "CSUR", version u32 (1), image width i64,
    /// image height i64, parameter count u32 + repeated (name length u32,
    /// UTF-8 bytes), part count u32 + repeated:
    /// id (length u32 + UTF-8), kind u8, rect f64[4], zOrder i64, opacity f32,
    /// vertex count u32 + f32[2n], depth count u32 + f32[m], uv count u32 +
    /// f32[2k], index count u32 + u32[j], op count u32 + ops:
    /// tag 0 other, 1 rotate (param u32), 2 scale (param u32, gainY f32),
    /// 3 clothPinch (5 params u32, radius f32, gather f32[2], reach f32[2],
    /// freedom count u32 + f32[n]).
    pub fn from_blob(data: &[u8]) -> Result<SurfaceRig, SurfaceBlobError> {
        let mut r = Reader { data, at: 0 };
        if r.take(4)? != MAGIC || r.u32()? != VERSION {
            return Err(SurfaceBlobError::Invalid);
        }
        let image_width = r.i64()?;
        let image_height = r.i64()?;
        let parameter_count = r.count(MAX_PARAMETERS)?;
        let mut parameters = reserved(parameter_count)?;
        for _ in 0..parameter_count {
            parameters.push(SurfaceParameter { id: r.string(MAX_ID_BYTES)? });
        }
        let part_count = r.count(MAX_PARTS)?;
        let mut parts = reserved(part_count)?;
        for _ in 0..part_count {
            let id = r.string(MAX_ID_BYTES)?;
            let kind = match r.u8()? {
                0 => PartKind::Body,
                1 => PartKind::Head,
                2 => PartKind::HairBack,
                3 => PartKind::HairFront,
                4 => PartKind::EyeLeft,
                5 => PartKind::EyeRight,
                6 => PartKind::Mouth,
                7 => PartKind::Accessory,
                _ => return Err(SurfaceBlobError::Invalid),
            };
            let rect = r.rect()?;
            let z_order = r.i64()?;
            let opacity = r.f32()?;
            let vertex_count = r.count(MAX_VERTICES)?;
            let mut vertices = reserved(vertex_count)?;
            for _ in 0..vertex_count {
                vertices.push(r.v2()?);
            }
            let depth_count = r.count(MAX_DEPTHS)?;
            let mut depths = reserved(depth_count)?;
            for _ in 0..depth_count {
                depths.push(r.f32()?);
            }
            let uv_count = r.count(MAX_UVS)?;
            let mut uvs = reserved(uv_count)?;
            for _ in 0..uv_count {
                uvs.push(r.v2()?);
            }
            let index_count = r.count(MAX_INDICES)?;
            let mut indices = reserved(index_count)?;
            for _ in 0..index_count {
                indices.push(r.u32()?);
            }
            let op_count = r.count(MAX_OPS)?;
            let mut ops = reserved(op_count)?;
            for _ in 0..op_count {
                let op = match r.u8()? {
                    0 => continue,
                    1 => {
                        let parameter = parameter_ref(&mut r, parameter_count)?;
                        Op::Rotate { parameter, pivot: [0.0, 0.0], degrees_per_unit: 0.0 }
                    }
                    2 => {
                        let parameter = parameter_ref(&mut r, parameter_count)?;
                        let gain_y = r.f32()?;
                        Op::Scale { parameter, pivot: [0.0, 0.0], gain_x: 0.0, gain_y }
                    }
                    3 => {
                        let held_x = parameter_ref(&mut r, parameter_count)?;
                        let held_y = parameter_ref(&mut r, parameter_count)?;
                        let pull = parameter_ref(&mut r, parameter_count)?;
                        let lean_x = parameter_ref(&mut r, parameter_count)?;
                        let lean_y = parameter_ref(&mut r, parameter_count)?;
                        let radius = r.f32()?;
                        let gather = r.v2()?;
                        let reach = r.v2()?;
                        let freedom_count = r.count(MAX_FREEDOM)?;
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
                    _ => return Err(SurfaceBlobError::Invalid),
                };
                ops.push(op);
            }
            parts.push(SurfacePart {
                id,
                kind,
                rect,
                z_order,
                opacity,
                mesh: SurfaceMesh { vertices, depths, uvs, indices },
                ops,
            });
        }
        if r.at != data.len() {
            return Err(SurfaceBlobError::Invalid);
        }
        Ok(SurfaceRig { image_width, image_height, parameters, parts })
    }
}

fn parameter_ref(r: &mut Reader, count: usize) -> Result<usize, SurfaceBlobError> {
    let index = r.u32()? as usize;
    if index >= count {
        return Err(SurfaceBlobError::Invalid);
    }
    Ok(index)
}
