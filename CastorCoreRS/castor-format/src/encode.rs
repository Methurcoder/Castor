//! Versioned result blob encoder (shared contract with the Swift reader).
//!
//! Layout (all integers little-endian):
//!
//! ```text
//! header:  magic "CFMT" | u32 version (1) | u32 kind (0 single, 1 quality) | u64 input length
//! archive: rig | u32 texture count | { str name, u64 input offset, u64 input length }*
//! rig:     i64 formatVersion | i64 imageWidth | i64 imageHeight
//!          | u32 part count | part*
//!          | u32 parameter count | { str id, f32 minimum, f32 maximum, f32 defaultValue }*
//!          | u32 channel count | { str output, f32 frequency, dampingRatio, headDrive, breeze }*
//!          | f32 minimumYaw, maximumYaw, minimumPitch, maximumPitch
//! part:    str id | str kind | u32 hasParent | str parent ("" when absent)
//!          | rect | f32 pivot.x, pivot.y | i64 zOrder | f32 opacity | mesh
//!          | u32 deformation count | op*
//! mesh:    u32 vertices + { f32 x, y }* | u32 depths + f32* | u32 uvs + { f32 u, v }*
//!          | u32 indices + u32* | i64 columns | i64 rows
//! op:      str name + fields per kind (see write_op)
//! quality: i64 formatVersion | archive front | archive side | str sideDirection
//!          | registration | assessment | str preferredPresentationMode
//! str:     u32 byte length + UTF-8 bytes
//! rect:    f64 x, y, width, height (CGRect origin + size, negative sizes kept)
//! ```
//!
//! Texture PNG bytes are never copied; each texture entry points at a byte
//! range inside the original input.

use crate::error::{FormatError, Result};
use crate::model::*;
use crate::MAX_RESULT_BYTES;

pub const RESULT_MAGIC: [u8; 4] = *b"CFMT";
pub const RESULT_VERSION: u32 = 1;
pub const RESULT_KIND_SINGLE: u32 = 0;
pub const RESULT_KIND_QUALITY: u32 = 1;
pub const RESULT_HEADER_LEN: usize = 20;

struct Writer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Writer {
    fn new(limit: usize) -> Result<Self> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve(limit.min(4096))
            .map_err(|_| FormatError::Allocation)?;
        Ok(Self { bytes, limit })
    }

    fn ensure(&mut self, extra: usize) -> Result<()> {
        let new_len = self
            .bytes
            .len()
            .checked_add(extra)
            .ok_or(FormatError::Limit("result size"))?;
        if new_len > self.limit {
            return Err(FormatError::Limit("result size"));
        }
        self.bytes
            .try_reserve(extra)
            .map_err(|_| FormatError::Allocation)
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.ensure(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn u32(&mut self, value: u32) -> Result<()> {
        self.ensure(4)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn u64(&mut self, value: u64) -> Result<()> {
        self.ensure(8)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn i64(&mut self, value: i64) -> Result<()> {
        self.ensure(8)?;
        self.bytes.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn f32(&mut self, value: f32) -> Result<()> {
        self.u32(value.to_bits())
    }

    fn f64(&mut self, value: f64) -> Result<()> {
        self.u64(value.to_bits())
    }

    fn string(&mut self, value: &str) -> Result<()> {
        let len = u32::try_from(value.len()).map_err(|_| FormatError::Limit("string"))?;
        self.u32(len)?;
        self.raw(value.as_bytes())
    }

    fn count(&mut self, value: usize, what: &'static str) -> Result<()> {
        let value = u32::try_from(value).map_err(|_| FormatError::Limit(what))?;
        self.u32(value)
    }
}

fn write_rect(w: &mut Writer, rect: &Rect) -> Result<()> {
    w.f64(rect.x)?;
    w.f64(rect.y)?;
    w.f64(rect.width)?;
    w.f64(rect.height)?;
    Ok(())
}

fn write_mesh(w: &mut Writer, mesh: &DeformableMesh) -> Result<()> {
    w.count(mesh.vertices.len(), "vertices")?;
    for vertex in &mesh.vertices {
        w.f32(vertex[0])?;
        w.f32(vertex[1])?;
    }
    w.count(mesh.depths.len(), "depths")?;
    for depth in &mesh.depths {
        w.f32(*depth)?;
    }
    w.count(mesh.uvs.len(), "uvs")?;
    for uv in &mesh.uvs {
        w.f32(uv[0])?;
        w.f32(uv[1])?;
    }
    w.count(mesh.indices.len(), "indices")?;
    for index in &mesh.indices {
        w.u32(*index)?;
    }
    w.i64(mesh.columns)?;
    w.i64(mesh.rows)?;
    Ok(())
}

fn write_op(w: &mut Writer, op: &DeformationOp) -> Result<()> {
    match op {
        DeformationOp::Translate {
            parameter,
            gain_x,
            gain_y,
        } => {
            w.string("translate")?;
            w.string(parameter)?;
            w.f32(*gain_x)?;
            w.f32(*gain_y)?;
        }
        DeformationOp::Rotate {
            parameter,
            pivot,
            degrees_per_unit,
        } => {
            w.string("rotate")?;
            w.string(parameter)?;
            w.f32(pivot[0])?;
            w.f32(pivot[1])?;
            w.f32(*degrees_per_unit)?;
        }
        DeformationOp::Rotate3D {
            parameter,
            axis,
            pivot,
            degrees_per_unit,
        } => {
            w.string("rotate3D")?;
            w.string(parameter)?;
            w.string(axis.as_str())?;
            w.f32(pivot[0])?;
            w.f32(pivot[1])?;
            w.f32(pivot[2])?;
            w.f32(*degrees_per_unit)?;
        }
        DeformationOp::Scale {
            parameter,
            pivot,
            gain_x,
            gain_y,
        } => {
            w.string("scale")?;
            w.string(parameter)?;
            w.f32(pivot[0])?;
            w.f32(pivot[1])?;
            w.f32(*gain_x)?;
            w.f32(*gain_y)?;
        }
        DeformationOp::PerspectiveShift {
            parameter_x,
            parameter_y,
            strength,
        } => {
            w.string("perspectiveShift")?;
            w.string(parameter_x)?;
            w.string(parameter_y)?;
            w.f32(*strength)?;
        }
        DeformationOp::RegionSway {
            parameter,
            region,
            axis,
            profile,
            gain,
        } => {
            w.string("regionSway")?;
            w.string(parameter)?;
            write_rect(w, region)?;
            w.string(axis.as_str())?;
            w.string(profile.as_str())?;
            w.f32(*gain)?;
        }
        DeformationOp::WarpKeyform {
            parameter_x,
            parameter_y,
            keys,
        } => {
            w.string("warpKeyform")?;
            w.string(parameter_x)?;
            w.string(parameter_y)?;
            w.count(keys.len(), "warpKeyform")?;
            for key in keys {
                w.f32(key.parameter_x_value)?;
                w.f32(key.parameter_y_value)?;
                w.count(key.vertex_offsets.len(), "vertexOffsets")?;
                for offset in &key.vertex_offsets {
                    w.f32(offset[0])?;
                    w.f32(offset[1])?;
                }
            }
        }
        DeformationOp::ClothPinch(pinch) => {
            w.string("clothPinch")?;
            w.string(&pinch.held_x)?;
            w.string(&pinch.held_y)?;
            w.string(&pinch.pull)?;
            w.string(&pinch.lean_x)?;
            w.string(&pinch.lean_y)?;
            w.f32(pinch.radius)?;
            w.f32(pinch.gather[0])?;
            w.f32(pinch.gather[1])?;
            w.f32(pinch.reach[0])?;
            w.f32(pinch.reach[1])?;
            w.count(pinch.freedom.len(), "freedom")?;
            for value in &pinch.freedom {
                w.f32(*value)?;
            }
        }
    }
    Ok(())
}

fn write_part(w: &mut Writer, part: &AvatarPart) -> Result<()> {
    w.string(&part.id)?;
    w.string(part.kind.as_str())?;
    match &part.parent_id {
        Some(parent) => {
            w.u32(1)?;
            w.string(parent)?;
        }
        None => {
            w.u32(0)?;
            w.string("")?;
        }
    }
    write_rect(w, &part.rect)?;
    w.f32(part.pivot[0])?;
    w.f32(part.pivot[1])?;
    w.i64(part.z_order)?;
    w.f32(part.opacity)?;
    write_mesh(w, &part.mesh)?;
    w.count(part.deformations.len(), "deformations")?;
    for op in &part.deformations {
        write_op(w, op)?;
    }
    Ok(())
}

fn write_rig(w: &mut Writer, rig: &AvatarRig) -> Result<()> {
    w.i64(rig.format_version)?;
    w.i64(rig.image_width)?;
    w.i64(rig.image_height)?;
    w.count(rig.parts.len(), "parts")?;
    for part in &rig.parts {
        write_part(w, part)?;
    }
    w.count(rig.parameters.len(), "parameters")?;
    for parameter in &rig.parameters {
        w.string(&parameter.id)?;
        w.f32(parameter.minimum)?;
        w.f32(parameter.maximum)?;
        w.f32(parameter.default_value)?;
    }
    w.count(rig.physics.channels.len(), "physics")?;
    for channel in &rig.physics.channels {
        w.string(&channel.output)?;
        w.f32(channel.frequency)?;
        w.f32(channel.damping_ratio)?;
        w.f32(channel.head_drive)?;
        w.f32(channel.breeze)?;
    }
    let limits = &rig.validated_pose_limits;
    w.f32(limits.minimum_yaw_degrees)?;
    w.f32(limits.maximum_yaw_degrees)?;
    w.f32(limits.minimum_pitch_degrees)?;
    w.f32(limits.maximum_pitch_degrees)?;
    Ok(())
}

fn write_archive(w: &mut Writer, archive: &AvatarArchive) -> Result<()> {
    write_rig(w, &archive.rig)?;
    w.count(archive.textures.len(), "textures")?;
    for texture in &archive.textures {
        w.string(&texture.name)?;
        let offset = u64::try_from(texture.offset).map_err(|_| FormatError::Limit("texture offset"))?;
        let length = u64::try_from(texture.length).map_err(|_| FormatError::Limit("texture length"))?;
        w.u64(offset)?;
        w.u64(length)?;
    }
    Ok(())
}

fn write_quality(w: &mut Writer, quality: &QualityAvatarArchive) -> Result<()> {
    w.i64(quality.format_version)?;
    write_archive(w, &quality.front)?;
    write_archive(w, &quality.side)?;
    w.string(quality.side_direction.as_str())?;
    let registration = &quality.registration;
    w.f32(registration.front_neck[0])?;
    w.f32(registration.front_neck[1])?;
    w.f32(registration.side_neck[0])?;
    w.f32(registration.side_neck[1])?;
    w.f32(registration.side_scale)?;
    let assessment = &quality.assessment;
    w.f32(assessment.same_character_confidence)?;
    w.f32(assessment.face_readability_confidence)?;
    w.count(assessment.warnings.len(), "warnings")?;
    for warning in &assessment.warnings {
        match warning {
            QualityPairWarning::ExpressionNotReliable { confidence } => {
                w.string("expressionNotReliable")?;
                w.f32(*confidence)?;
            }
            QualityPairWarning::PossibleDifferentCharacter {
                file_name,
                probability,
            } => {
                w.string("possibleDifferentCharacter")?;
                w.string(file_name)?;
                w.f32(*probability)?;
            }
        }
    }
    w.string(quality.preferred_presentation_mode.as_str())?;
    Ok(())
}

pub(crate) fn encode(parsed: &ParsedArchive, input_len: usize) -> Result<Vec<u8>> {
    let input_len = u64::try_from(input_len).map_err(|_| FormatError::Limit("input length"))?;
    let mut writer = Writer::new(MAX_RESULT_BYTES)?;
    writer.raw(&RESULT_MAGIC)?;
    writer.u32(RESULT_VERSION)?;
    match &parsed.contents {
        ArchiveContents::Single(archive) => {
            writer.u32(RESULT_KIND_SINGLE)?;
            writer.u64(input_len)?;
            write_archive(&mut writer, archive)?;
        }
        ArchiveContents::Quality(quality) => {
            writer.u32(RESULT_KIND_QUALITY)?;
            writer.u64(input_len)?;
            write_quality(&mut writer, quality)?;
        }
    }
    Ok(writer.bytes)
}
