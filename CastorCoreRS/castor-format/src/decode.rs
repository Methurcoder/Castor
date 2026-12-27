//! Schema decoder: binary plist -> typed avatar archive model.
//!
//! The result-size budget is charged in the same units as the encoded result
//! payload (little-endian strings, floats and integers), so a small plist that
//! fans out to a huge model is rejected before it can allocate the result.

use crate::bp::{Bp, DictView};
use crate::error::{FormatError, Result};
use crate::model::*;
use crate::{MAX_MODEL_ITEMS, MAX_RESULT_BYTES, RESULT_HEADER_LEN};

pub(crate) struct Budget {
    remaining: usize,
}

impl Budget {
    pub(crate) fn new() -> Self {
        Self {
            remaining: MAX_RESULT_BYTES - RESULT_HEADER_LEN,
        }
    }

    pub(crate) fn charge(&mut self, bytes: usize, what: &'static str) -> Result<()> {
        if bytes > self.remaining {
            Err(FormatError::Limit(what))
        } else {
            self.remaining -= bytes;
            Ok(())
        }
    }

    /// Charge a u32 list count and prove `count` elements at `min_each` result
    /// bytes fit in the remaining budget before reserving capacity.
    pub(crate) fn check_list(&mut self, count: usize, min_each: usize, what: &'static str) -> Result<()> {
        self.charge(4, what)?;
        if count > MAX_MODEL_ITEMS {
            return Err(FormatError::Limit(what));
        }
        let need = count.checked_mul(min_each).ok_or(FormatError::Limit(what))?;
        if need > self.remaining {
            return Err(FormatError::Limit(what));
        }
        Ok(())
    }

    /// Charge `4 + count * element_bytes` for a list whose elements occupy a
    /// fixed number of result bytes each.
    pub(crate) fn charge_fixed_list(&mut self, count: usize, element_bytes: usize, what: &'static str) -> Result<()> {
        let bytes = count
            .checked_mul(element_bytes)
            .and_then(|size| size.checked_add(4))
            .ok_or(FormatError::Limit(what))?;
        self.charge(bytes, what)
    }

    fn try_vec<T>(&self, count: usize) -> Result<Vec<T>> {
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| FormatError::Allocation)?;
        Ok(values)
    }
}

fn missing<T>(key: &'static str) -> Result<T> {
    Err(FormatError::Malformed(key))
}

fn req_key(bp: &Bp<'_>, view: &DictView<'_>, key: &str) -> Result<usize> {
    match view.get(bp, key)? {
        Some(obj) => Ok(obj),
        None => missing("missing key"),
    }
}

fn opt_key(bp: &Bp<'_>, view: &DictView<'_>, key: &str) -> Result<Option<usize>> {
    view.get(bp, key)
}

fn req_dict<'a>(bp: &Bp<'a>, view: &DictView<'a>, key: &str) -> Result<DictView<'a>> {
    let obj = req_key(bp, view, key)?;
    bp.dict_view(obj)
}

fn opt_dict<'a>(bp: &Bp<'a>, view: &DictView<'a>, key: &str) -> Result<Option<DictView<'a>>> {
    match opt_key(bp, view, key)? {
        Some(obj) => Ok(Some(bp.dict_view(obj)?)),
        None => Ok(None),
    }
}

fn read_string(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<String> {
    let max = bp.text_max_utf8_len(obj)?;
    let cost = max.checked_add(4).ok_or(FormatError::Limit("string"))?;
    budget.charge(cost, "string")?;
    bp.str(obj)
}

fn req_string(bp: &Bp<'_>, view: &DictView<'_>, key: &str, budget: &mut Budget) -> Result<String> {
    let obj = req_key(bp, view, key)?;
    read_string(bp, obj, budget)
}

fn read_f32_obj(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<f32> {
    budget.charge(4, "number")?;
    bp.f32(obj)
}

fn req_f32(bp: &Bp<'_>, view: &DictView<'_>, key: &str, budget: &mut Budget) -> Result<f32> {
    let obj = req_key(bp, view, key)?;
    read_f32_obj(bp, obj, budget)
}

fn req_i64(bp: &Bp<'_>, view: &DictView<'_>, key: &str, budget: &mut Budget) -> Result<i64> {
    let obj = req_key(bp, view, key)?;
    budget.charge(8, "integer")?;
    bp.int(obj)
}

fn read_enum<T: Copy>(
    bp: &Bp<'_>,
    obj: usize,
    choices: &[(&str, T)],
    budget: &mut Budget,
    what: &'static str,
) -> Result<T> {
    let name = read_string(bp, obj, budget)?;
    for (candidate, value) in choices {
        if name == *candidate {
            return Ok(*value);
        }
    }
    Err(FormatError::Malformed(what))
}

fn req_enum<T: Copy>(
    bp: &Bp<'_>,
    view: &DictView<'_>,
    key: &str,
    choices: &[(&str, T)],
    budget: &mut Budget,
    what: &'static str,
) -> Result<T> {
    let obj = req_key(bp, view, key)?;
    read_enum(bp, obj, choices, budget, what)
}

fn read_fixed_vec2(bp: &Bp<'_>, obj: usize, finite: bool) -> Result<[f32; 2]> {
    let array = bp.array(obj)?;
    if array.len() != 2 {
        return Err(FormatError::Malformed("vector size"));
    }
    let x = bp.f32(array.get(0)?)?;
    let y = bp.f32(array.get(1)?)?;
    if finite && (!x.is_finite() || !y.is_finite()) {
        return Err(FormatError::Malformed("not finite"));
    }
    Ok([x, y])
}

fn read_fixed_vec3(bp: &Bp<'_>, obj: usize, finite: bool) -> Result<[f32; 3]> {
    let array = bp.array(obj)?;
    if array.len() != 3 {
        return Err(FormatError::Malformed("vector size"));
    }
    let x = bp.f32(array.get(0)?)?;
    let y = bp.f32(array.get(1)?)?;
    let z = bp.f32(array.get(2)?)?;
    if finite && (!x.is_finite() || !y.is_finite() || !z.is_finite()) {
        return Err(FormatError::Malformed("not finite"));
    }
    Ok([x, y, z])
}

fn read_vec2_list(
    bp: &Bp<'_>,
    obj: usize,
    finite: bool,
    budget: &mut Budget,
    what: &'static str,
) -> Result<Vec<[f32; 2]>> {
    let array = bp.array(obj)?;
    let count = array.len();
    if count > MAX_MODEL_ITEMS {
        return Err(FormatError::Limit(what));
    }
    budget.charge_fixed_list(count, 8, what)?;
    let mut values = budget.try_vec(count)?;
    for index in 0..count {
        values.push(read_fixed_vec2(bp, array.get(index)?, finite)?);
    }
    Ok(values)
}

fn read_f32_list(
    bp: &Bp<'_>,
    obj: usize,
    finite: bool,
    budget: &mut Budget,
    what: &'static str,
) -> Result<Vec<f32>> {
    let array = bp.array(obj)?;
    let count = array.len();
    if count > MAX_MODEL_ITEMS {
        return Err(FormatError::Limit(what));
    }
    budget.charge_fixed_list(count, 4, what)?;
    let mut values = budget.try_vec(count)?;
    for index in 0..count {
        let value = bp.f32(array.get(index)?)?;
        if finite && !value.is_finite() {
            return Err(FormatError::Malformed("not finite"));
        }
        values.push(value);
    }
    Ok(values)
}

fn read_rect_obj(bp: &Bp<'_>, obj: usize) -> Result<Rect> {
    let outer = bp.array(obj)?;
    if outer.len() != 2 {
        return Err(FormatError::Malformed("rect"));
    }
    let mut components = [0.0f64; 4];
    for corner in 0..2 {
        let point = bp.array(outer.get(corner)?)?;
        if point.len() != 2 {
            return Err(FormatError::Malformed("rect"));
        }
        for axis in 0..2 {
            components[corner * 2 + axis] = bp.real(point.get(axis)?)?;
        }
    }
    Ok(Rect {
        x: components[0],
        y: components[1],
        width: components[2],
        height: components[3],
    })
}

fn req_rect(bp: &Bp<'_>, view: &DictView<'_>, key: &str, budget: &mut Budget) -> Result<Rect> {
    let obj = req_key(bp, view, key)?;
    budget.charge(32, "rect")?;
    read_rect_obj(bp, obj)
}

fn parse_mesh(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<DeformableMesh> {
    let view = bp.dict_view(obj)?;
    let vertices_obj = req_key(bp, &view, "vertices")?;
    let vertices = read_vec2_list(bp, vertices_obj, true, budget, "vertices")?;
    let vertex_count = vertices.len();

    let depths = match opt_key(bp, &view, "depths")? {
        Some(depths_obj) => {
            let depths = read_f32_list(bp, depths_obj, true, budget, "depths")?;
            if depths.len() != vertex_count {
                return Err(FormatError::Malformed("depths"));
            }
            depths
        }
        None => {
            budget.charge_fixed_list(vertex_count, 4, "depths")?;
            let mut depths = budget.try_vec(vertex_count)?;
            depths.resize(vertex_count, 0.0f32);
            depths
        }
    };

    let uvs_obj = req_key(bp, &view, "uvs")?;
    let uvs = read_vec2_list(bp, uvs_obj, true, budget, "uvs")?;
    if uvs.len() != vertex_count {
        return Err(FormatError::Malformed("uvs"));
    }

    let indices_obj = req_key(bp, &view, "indices")?;
    let index_refs = bp.array(indices_obj)?;
    let index_count = index_refs.len();
    if index_count % 3 != 0 {
        return Err(FormatError::Malformed("indices"));
    }
    budget.charge_fixed_list(index_count, 4, "indices")?;
    let mut indices: Vec<u32> = budget.try_vec(index_count)?;
    for index in 0..index_count {
        let value = bp.int(index_refs.get(index)?)?;
        if value < 0 {
            return Err(FormatError::Malformed("index"));
        }
        let value = u32::try_from(value).map_err(|_| FormatError::Malformed("index"))?;
        if value as usize >= vertex_count {
            return Err(FormatError::Malformed("index"));
        }
        indices.push(value);
    }

    let columns = req_i64(bp, &view, "columns", budget)?;
    let rows = req_i64(bp, &view, "rows", budget)?;
    if columns < 0 || rows < 0 {
        return Err(FormatError::Malformed("grid"));
    }

    Ok(DeformableMesh {
        vertices,
        depths,
        uvs,
        indices,
        columns,
        rows,
    })
}

const PART_KINDS: [(&str, PartKind); 8] = [
    ("body", PartKind::Body),
    ("head", PartKind::Head),
    ("hairBack", PartKind::HairBack),
    ("hairFront", PartKind::HairFront),
    ("eyeLeft", PartKind::EyeLeft),
    ("eyeRight", PartKind::EyeRight),
    ("mouth", PartKind::Mouth),
    ("accessory", PartKind::Accessory),
];
const ROTATION_AXES: [(&str, Rotation3DAxis); 3] = [
    ("x", Rotation3DAxis::X),
    ("y", Rotation3DAxis::Y),
    ("z", Rotation3DAxis::Z),
];
const SWAY_AXES: [(&str, SwayAxis); 2] = [
    ("horizontal", SwayAxis::Horizontal),
    ("vertical", SwayAxis::Vertical),
];
const SWAY_PROFILES: [(&str, SwayProfile); 3] = [
    ("rampDown", SwayProfile::RampDown),
    ("rampUp", SwayProfile::RampUp),
    ("bell", SwayProfile::Bell),
];
const SIDE_DIRECTIONS: [(&str, QualitySideDirection); 2] = [
    ("left", QualitySideDirection::Left),
    ("right", QualitySideDirection::Right),
];
const PRESENTATION_MODES: [(&str, QualityPresentationMode); 2] = [
    ("twoD", QualityPresentationMode::TwoD),
    ("threeD", QualityPresentationMode::ThreeD),
];

fn parse_op(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<DeformationOp> {
    let wrapper = bp.dict_view(obj)?;
    if wrapper.len() != 1 {
        return Err(FormatError::Malformed("op"));
    }
    let name_obj = wrapper.key(0)?;
    let payload_obj = wrapper.value(0)?;

    if bp.str_equals(name_obj, "translate")? {
        budget.charge(4 + "translate".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter = req_string(bp, &payload, "parameter", budget)?;
        let gain_x = req_f32(bp, &payload, "gainX", budget)?;
        let gain_y = req_f32(bp, &payload, "gainY", budget)?;
        return Ok(DeformationOp::Translate {
            parameter,
            gain_x,
            gain_y,
        });
    }
    if bp.str_equals(name_obj, "rotate")? {
        budget.charge(4 + "rotate".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter = req_string(bp, &payload, "parameter", budget)?;
        budget.charge(8, "pivot")?;
        let pivot = read_fixed_vec2(bp, req_key(bp, &payload, "pivot")?, false)?;
        let degrees_per_unit = req_f32(bp, &payload, "degreesPerUnit", budget)?;
        return Ok(DeformationOp::Rotate {
            parameter,
            pivot,
            degrees_per_unit,
        });
    }
    if bp.str_equals(name_obj, "rotate3D")? {
        budget.charge(4 + "rotate3D".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter = req_string(bp, &payload, "parameter", budget)?;
        let axis = req_enum(bp, &payload, "axis", &ROTATION_AXES, budget, "axis")?;
        budget.charge(12, "pivot")?;
        let pivot = read_fixed_vec3(bp, req_key(bp, &payload, "pivot")?, false)?;
        let degrees_per_unit = req_f32(bp, &payload, "degreesPerUnit", budget)?;
        return Ok(DeformationOp::Rotate3D {
            parameter,
            axis,
            pivot,
            degrees_per_unit,
        });
    }
    if bp.str_equals(name_obj, "scale")? {
        budget.charge(4 + "scale".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter = req_string(bp, &payload, "parameter", budget)?;
        budget.charge(8, "pivot")?;
        let pivot = read_fixed_vec2(bp, req_key(bp, &payload, "pivot")?, false)?;
        let gain_x = req_f32(bp, &payload, "gainX", budget)?;
        let gain_y = req_f32(bp, &payload, "gainY", budget)?;
        return Ok(DeformationOp::Scale {
            parameter,
            pivot,
            gain_x,
            gain_y,
        });
    }
    if bp.str_equals(name_obj, "perspectiveShift")? {
        budget.charge(4 + "perspectiveShift".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter_x = req_string(bp, &payload, "parameterX", budget)?;
        let parameter_y = req_string(bp, &payload, "parameterY", budget)?;
        let strength = req_f32(bp, &payload, "strength", budget)?;
        return Ok(DeformationOp::PerspectiveShift {
            parameter_x,
            parameter_y,
            strength,
        });
    }
    if bp.str_equals(name_obj, "regionSway")? {
        budget.charge(4 + "regionSway".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter = req_string(bp, &payload, "parameter", budget)?;
        let region = req_rect(bp, &payload, "region", budget)?;
        let axis = req_enum(bp, &payload, "axis", &SWAY_AXES, budget, "axis")?;
        let profile = req_enum(bp, &payload, "profile", &SWAY_PROFILES, budget, "profile")?;
        let gain = req_f32(bp, &payload, "gain", budget)?;
        return Ok(DeformationOp::RegionSway {
            parameter,
            region,
            axis,
            profile,
            gain,
        });
    }
    if bp.str_equals(name_obj, "warpKeyform")? {
        budget.charge(4 + "warpKeyform".len(), "op")?;
        let payload = bp.dict_view(payload_obj)?;
        let parameter_x = req_string(bp, &payload, "parameterX", budget)?;
        let parameter_y = req_string(bp, &payload, "parameterY", budget)?;
        let keys_obj = req_key(bp, &payload, "keys")?;
        let key_refs = bp.array(keys_obj)?;
        let key_count = key_refs.len();
        budget.check_list(key_count, 12, "warpKeyform")?;
        let mut keys = budget.try_vec(key_count)?;
        for index in 0..key_count {
            let key_view = bp.dict_view(key_refs.get(index)?)?;
            let parameter_x_value = req_f32(bp, &key_view, "parameterXValue", budget)?;
            let parameter_y_value = req_f32(bp, &key_view, "parameterYValue", budget)?;
            let offsets_obj = req_key(bp, &key_view, "vertexOffsets")?;
            let vertex_offsets = read_vec2_list(bp, offsets_obj, false, budget, "vertexOffsets")?;
            keys.push(WarpKeyformKey {
                parameter_x_value,
                parameter_y_value,
                vertex_offsets,
            });
        }
        return Ok(DeformationOp::WarpKeyform {
            parameter_x,
            parameter_y,
            keys,
        });
    }
    if bp.str_equals(name_obj, "clothPinch")? {
        budget.charge(4 + "clothPinch".len(), "op")?;
        let wrapper = bp.dict_view(payload_obj)?;
        let inner_obj = req_key(bp, &wrapper, "_0")?;
        let payload = bp.dict_view(inner_obj)?;
        let held_x = req_string(bp, &payload, "heldX", budget)?;
        let held_y = req_string(bp, &payload, "heldY", budget)?;
        let pull = req_string(bp, &payload, "pull", budget)?;
        let lean_x = req_string(bp, &payload, "leanX", budget)?;
        let lean_y = req_string(bp, &payload, "leanY", budget)?;
        let radius = req_f32(bp, &payload, "radius", budget)?;
        budget.charge(8, "gather")?;
        let gather = read_fixed_vec2(bp, req_key(bp, &payload, "gather")?, false)?;
        budget.charge(8, "reach")?;
        let reach = read_fixed_vec2(bp, req_key(bp, &payload, "reach")?, false)?;
        let freedom_obj = req_key(bp, &payload, "freedom")?;
        let freedom = read_f32_list(bp, freedom_obj, false, budget, "freedom")?;
        return Ok(DeformationOp::ClothPinch(ClothPinch {
            held_x,
            held_y,
            pull,
            lean_x,
            lean_y,
            radius,
            gather,
            reach,
            freedom,
        }));
    }
    Err(FormatError::Malformed("unknown op"))
}

fn parse_part(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<AvatarPart> {
    let view = bp.dict_view(obj)?;
    let id = req_string(bp, &view, "id", budget)?;
    let kind = req_enum(bp, &view, "kind", &PART_KINDS, budget, "unknown kind")?;

    budget.charge(4, "parent")?;
    let parent_id = match opt_key(bp, &view, "parentID")? {
        Some(parent_obj) => Some(read_string(bp, parent_obj, budget)?),
        None => {
            // The result still carries an empty string beside the absent flag.
            budget.charge(4, "parent")?;
            None
        }
    };

    let rect = req_rect(bp, &view, "rect", budget)?;
    budget.charge(8, "pivot")?;
    let pivot = read_fixed_vec2(bp, req_key(bp, &view, "pivot")?, false)?;
    let z_order = req_i64(bp, &view, "zOrder", budget)?;
    let opacity = req_f32(bp, &view, "opacity", budget)?;

    let mesh_obj = req_key(bp, &view, "mesh")?;
    let mesh = parse_mesh(bp, mesh_obj, budget)?;

    let deformations_obj = req_key(bp, &view, "deformations")?;
    let deformation_refs = bp.array(deformations_obj)?;
    let count = deformation_refs.len();
    budget.check_list(count, 20, "deformations")?;
    let mut deformations = budget.try_vec(count)?;
    for index in 0..count {
        deformations.push(parse_op(bp, deformation_refs.get(index)?, budget)?);
    }

    Ok(AvatarPart {
        id,
        kind,
        parent_id,
        rect,
        pivot,
        z_order,
        opacity,
        mesh,
        deformations,
    })
}

fn parse_parameters(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<Vec<ParameterDescriptor>> {
    let refs = bp.array(obj)?;
    let count = refs.len();
    budget.check_list(count, 16, "parameters")?;
    let mut parameters = budget.try_vec(count)?;
    for index in 0..count {
        let view = bp.dict_view(refs.get(index)?)?;
        let id = req_string(bp, &view, "id", budget)?;
        let minimum = req_f32(bp, &view, "minimum", budget)?;
        let maximum = req_f32(bp, &view, "maximum", budget)?;
        let default_value = req_f32(bp, &view, "defaultValue", budget)?;
        parameters.push(ParameterDescriptor {
            id,
            minimum,
            maximum,
            default_value,
        });
    }
    Ok(parameters)
}

fn parse_physics_view(bp: &Bp<'_>, view: DictView<'_>, budget: &mut Budget) -> Result<PhysicsRig> {
    let channels_obj = req_key(bp, &view, "channels")?;
    let refs = bp.array(channels_obj)?;
    let count = refs.len();
    budget.check_list(count, 20, "physics")?;
    let mut channels = budget.try_vec(count)?;
    for index in 0..count {
        let channel = bp.dict_view(refs.get(index)?)?;
        let output = req_string(bp, &channel, "output", budget)?;
        let frequency = req_f32(bp, &channel, "frequency", budget)?;
        let damping_ratio = req_f32(bp, &channel, "dampingRatio", budget)?;
        let head_drive = req_f32(bp, &channel, "headDrive", budget)?;
        let breeze = req_f32(bp, &channel, "breeze", budget)?;
        channels.push(SwayChannel {
            output,
            frequency,
            damping_ratio,
            head_drive,
            breeze,
        });
    }
    Ok(PhysicsRig { channels })
}

fn parse_pose_limits_view(bp: &Bp<'_>, view: DictView<'_>, budget: &mut Budget) -> Result<ValidatedPoseLimits> {
    let minimum_yaw_degrees = req_f32(bp, &view, "minimumYawDegrees", budget)?;
    let maximum_yaw_degrees = req_f32(bp, &view, "maximumYawDegrees", budget)?;
    let minimum_pitch_degrees = req_f32(bp, &view, "minimumPitchDegrees", budget)?;
    let maximum_pitch_degrees = req_f32(bp, &view, "maximumPitchDegrees", budget)?;
    Ok(ValidatedPoseLimits::new(
        minimum_yaw_degrees,
        maximum_yaw_degrees,
        minimum_pitch_degrees,
        maximum_pitch_degrees,
    ))
}

fn parse_rig(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<AvatarRig> {
    let view = bp.dict_view(obj)?;
    let format_version = req_i64(bp, &view, "formatVersion", budget)?;
    let image_width = req_i64(bp, &view, "imageWidth", budget)?;
    let image_height = req_i64(bp, &view, "imageHeight", budget)?;

    let parts_obj = req_key(bp, &view, "parts")?;
    let part_refs = bp.array(parts_obj)?;
    let part_count = part_refs.len();
    budget.check_list(part_count, 100, "parts")?;
    let mut parts = budget.try_vec(part_count)?;
    for index in 0..part_count {
        parts.push(parse_part(bp, part_refs.get(index)?, budget)?);
    }

    let parameters_obj = req_key(bp, &view, "parameters")?;
    let parameters = parse_parameters(bp, parameters_obj, budget)?;

    let physics = match opt_dict(bp, &view, "physics")? {
        Some(physics_view) => parse_physics_view(bp, physics_view, budget)?,
        None => {
            budget.charge(4, "physics")?;
            PhysicsRig { channels: Vec::new() }
        }
    };
    let validated_pose_limits = match opt_dict(bp, &view, "validatedPoseLimits")? {
        Some(limits_view) => parse_pose_limits_view(bp, limits_view, budget)?,
        None => {
            budget.charge(16, "validatedPoseLimits")?;
            ValidatedPoseLimits::LEGACY_DEFAULT
        }
    };

    Ok(AvatarRig {
        format_version,
        image_width,
        image_height,
        parts,
        parameters,
        physics,
        validated_pose_limits,
    })
}

fn parse_archive_view(bp: &Bp<'_>, view: DictView<'_>, budget: &mut Budget) -> Result<AvatarArchive> {
    let rig_obj = req_key(bp, &view, "rig")?;
    let rig = parse_rig(bp, rig_obj, budget)?;

    let textures_obj = req_key(bp, &view, "texturePNGs")?;
    let textures_view = bp.dict_view(textures_obj)?;
    let count = textures_view.len();
    budget.check_list(count, 20, "textures")?;
    let mut textures = budget.try_vec(count)?;
    for index in 0..count {
        let name = read_string(bp, textures_view.key(index)?, budget)?;
        let data_obj = textures_view.value(index)?;
        let (offset, length) = bp.data_range(data_obj)?;
        budget.charge(16, "texture")?;
        textures.push(TextureRef {
            name,
            offset,
            length,
        });
    }
    textures.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));

    Ok(AvatarArchive { rig, textures })
}

fn parse_warning(bp: &Bp<'_>, obj: usize, budget: &mut Budget) -> Result<QualityPairWarning> {
    let wrapper = bp.dict_view(obj)?;
    if wrapper.len() != 1 {
        return Err(FormatError::Malformed("warning"));
    }
    let name_obj = wrapper.key(0)?;
    let payload_obj = wrapper.value(0)?;
    if bp.str_equals(name_obj, "expressionNotReliable")? {
        budget.charge(4 + "expressionNotReliable".len(), "warning")?;
        let payload = bp.dict_view(payload_obj)?;
        let confidence = req_f32(bp, &payload, "confidence", budget)?;
        return Ok(QualityPairWarning::ExpressionNotReliable { confidence });
    }
    if bp.str_equals(name_obj, "possibleDifferentCharacter")? {
        budget.charge(4 + "possibleDifferentCharacter".len(), "warning")?;
        let payload = bp.dict_view(payload_obj)?;
        let file_name = req_string(bp, &payload, "fileName", budget)?;
        let probability = req_f32(bp, &payload, "probability", budget)?;
        return Ok(QualityPairWarning::PossibleDifferentCharacter {
            file_name,
            probability,
        });
    }
    Err(FormatError::Malformed("warning"))
}

fn parse_quality(
    bp: &Bp<'_>,
    top_view: DictView<'_>,
    budget: &mut Budget,
) -> Result<QualityAvatarArchive> {
    let format_version = req_i64(bp, &top_view, "formatVersion", budget)?;

    let front_view = req_dict(bp, &top_view, "front")?;
    let front = parse_archive_view(bp, front_view, budget)?;
    let side_view = req_dict(bp, &top_view, "side")?;
    let side = parse_archive_view(bp, side_view, budget)?;

    let side_direction = req_enum(
        bp,
        &top_view,
        "sideDirection",
        &SIDE_DIRECTIONS,
        budget,
        "sideDirection",
    )?;

    let registration = req_dict(bp, &top_view, "registration")?;
    budget.charge(8, "frontNeck")?;
    let front_neck = read_fixed_vec2(bp, req_key(bp, &registration, "frontNeck")?, false)?;
    budget.charge(8, "sideNeck")?;
    let side_neck = read_fixed_vec2(bp, req_key(bp, &registration, "sideNeck")?, false)?;
    let side_scale = req_f32(bp, &registration, "sideScale", budget)?;

    let assessment = req_dict(bp, &top_view, "assessment")?;
    let same_character_confidence = req_f32(bp, &assessment, "sameCharacterConfidence", budget)?;
    let face_readability_confidence = match opt_key(bp, &assessment, "faceReadabilityConfidence")? {
        Some(obj) => read_f32_obj(bp, obj, budget)?,
        None => req_f32(bp, &assessment, "expressionConfidence", budget)?,
    };
    let warnings_obj = req_key(bp, &assessment, "warnings")?;
    let warning_refs = bp.array(warnings_obj)?;
    let warning_count = warning_refs.len();
    budget.check_list(warning_count, 8, "warnings")?;
    let mut warnings = budget.try_vec(warning_count)?;
    for index in 0..warning_count {
        warnings.push(parse_warning(bp, warning_refs.get(index)?, budget)?);
    }

    let preferred_presentation_mode =
        match opt_key(bp, &top_view, "preferredPresentationMode")? {
            Some(obj) => read_enum(
                bp,
                obj,
                &PRESENTATION_MODES,
                budget,
                "preferredPresentationMode",
            )?,
            None => {
                budget.charge(4 + "twoD".len(), "preferredPresentationMode")?;
                QualityPresentationMode::TwoD
            }
        };

    Ok(QualityAvatarArchive {
        format_version,
        front,
        side,
        side_direction,
        registration: QualityViewRegistration {
            front_neck,
            side_neck,
            side_scale,
        },
        assessment: QualityPairAssessment {
            same_character_confidence,
            face_readability_confidence,
            warnings,
        },
        preferred_presentation_mode,
    })
}

pub(crate) fn decode(data: &[u8]) -> Result<ParsedArchive> {
    let bp = Bp::new(data)?;
    bp.check()?;
    let top_view = bp.dict_view(bp.top)?;
    let mut budget = Budget::new();
    if top_view.get(&bp, "front")?.is_some() {
        let quality = parse_quality(&bp, top_view, &mut budget)?;
        Ok(ParsedArchive {
            contents: ArchiveContents::Quality(quality),
        })
    } else {
        let archive = parse_archive_view(&bp, top_view, &mut budget)?;
        Ok(ParsedArchive {
            contents: ArchiveContents::Single(archive),
        })
    }
}
