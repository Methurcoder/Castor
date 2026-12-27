//! C ABI for the surface modules (`surfaceGrip`, `surfacePatch`,
//! `surfaceMotion`) and `ClothGrip.grab`.

use std::ffi::c_void;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_player::cloth_grip;
use castor_player::math::V2;
use castor_player::surface::{
    self, AlphaCallback, CoversCallback, Grip, Pose, Response,
};
use castor_player::surface_motion::{
    self, Interaction, MotionGrip, PoseChange, POSTURE_SLOT_COUNT,
};
use castor_player::surface_patch::{patch_center, Patch, Projection};
use castor_player::surface_rig::{SurfaceBlobError, SurfaceRig, V3Slice};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

const MAX_SURFACE_BLOB_BYTES: usize = 128 * 1024 * 1024;
const MAX_VERTEX_COUNT: usize = 1 << 20;
const MAX_UV_COUNT: usize = 1 << 20;
const MAX_INDEX_COUNT: usize = 1 << 22;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CastorSurfaceGrip {
    pub found: i32,
    pub part_index: i32,
    pub response: i32,
    pub separated: u8,
    pub uses_patch: u8,
    pub reserved: u16,
    pub start_x: f32,
    pub start_y: f32,
    pub edge: f32,
    pub radius: f32,
    pub triangle: [i32; 3],
    pub weights: [f32; 3],
}

impl CastorSurfaceGrip {
    pub(crate) fn empty() -> CastorSurfaceGrip {
        CastorSurfaceGrip {
            found: 0,
            part_index: -1,
            response: 0,
            separated: 0,
            uses_patch: 0,
            reserved: 0,
            start_x: 0.0,
            start_y: 0.0,
            edge: 0.0,
            radius: 0.0,
            triangle: [0; 3],
            weights: [0.0; 3],
        }
    }
}

#[repr(C)]
pub struct CastorSurfacePose {
    pub grip: CastorSurfaceGrip,
    pub translation_x: f32,
    pub translation_y: f32,
    pub depth: f32,
    pub drape_x: f32,
    pub drape_y: f32,
}

#[repr(C)]
pub struct CastorSurfaceInteractionState {
    pub grip: CastorSurfaceGrip,
    pub has_grip: u8,
    pub has_held: u8,
    pub has_time: u8,
    pub reserved: u8,
    pub hand_x: f32,
    pub hand_y: f32,
    pub pin_value_x: f32,
    pub pin_value_y: f32,
    pub pin_velocity_x: f32,
    pub pin_velocity_y: f32,
    pub pin_frequency: f32,
    pub pin_damping_ratio: f32,
    pub lift_value: f32,
    pub lift_velocity: f32,
    pub lift_frequency: f32,
    pub lift_damping_ratio: f32,
    pub skirt_value_x: f32,
    pub skirt_value_y: f32,
    pub skirt_velocity_x: f32,
    pub skirt_velocity_y: f32,
    pub skirt_frequency: f32,
    pub skirt_damping_ratio: f32,
    pub time: f64,
}

#[repr(C)]
pub struct CastorSurfacePoseResult {
    pub action: i32,
    pub grip_cleared: i32,
    pub translation_x: f32,
    pub translation_y: f32,
    pub depth: f32,
    pub drape_x: f32,
    pub drape_y: f32,
}

#[repr(C)]
pub struct CastorSurfacePatchMesh {
    pub present: u8,
    pub reserved: [u8; 7],
    pub positions: *mut f32,
    pub position_count: usize,
    pub position_capacity: usize,
    pub uvs: *mut f32,
    pub uv_count: usize,
    pub uv_capacity: usize,
    pub indices: *mut u32,
    pub index_count: usize,
    pub index_capacity: usize,
    pub light: *mut f32,
    pub light_count: usize,
    pub light_capacity: usize,
}

impl CastorSurfacePatchMesh {
    pub(crate) fn empty() -> CastorSurfacePatchMesh {
        CastorSurfacePatchMesh {
            present: 0,
            reserved: [0; 7],
            positions: std::ptr::null_mut(),
            position_count: 0,
            position_capacity: 0,
            uvs: std::ptr::null_mut(),
            uv_count: 0,
            uv_capacity: 0,
            indices: std::ptr::null_mut(),
            index_count: 0,
            index_capacity: 0,
            light: std::ptr::null_mut(),
            light_count: 0,
            light_capacity: 0,
        }
    }
}

#[repr(C)]
pub struct CastorClothGrip {
    pub found: i32,
    pub part_index: i32,
    pub grab: i32,
    pub grab_y: i32,
    pub pull: i32,
    pub pull_x: i32,
    pub pull_y: i32,
    pub grab_value_x: f32,
    pub grab_value_y: f32,
    pub start_x: f32,
    pub start_y: f32,
    pub reach_x: f32,
    pub reach_y: f32,
}

pub struct CastorSurfaceRig {
    rig: SurfaceRig,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorSurfaceRig {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

unsafe fn raw_slice<'a, T>(pointer: *const T, length: usize) -> Result<&'a [T], i32> {
    if length == 0 {
        return Ok(&[]);
    }
    if pointer.is_null() {
        return Err(CASTOR_INVALID_ARGUMENT);
    }
    Ok(slice::from_raw_parts(pointer, length))
}

fn status_for(error: SurfaceBlobError) -> i32 {
    match error {
        SurfaceBlobError::OutOfMemory => CASTOR_INTERNAL_ERROR,
        SurfaceBlobError::Invalid => CASTOR_INVALID_ARGUMENT,
    }
}

fn response_from_code(code: i32) -> Result<Response, i32> {
    Response::from_code(code).ok_or(CASTOR_INVALID_ARGUMENT)
}

fn motion_grip_from_c(grip: &CastorSurfaceGrip) -> Result<MotionGrip, i32> {
    let response = response_from_code(grip.response)?;
    Ok(MotionGrip {
        response,
        separated: grip.separated != 0,
        start: [grip.start_x, grip.start_y],
        edge: grip.edge,
        radius: grip.radius,
    })
}

fn grip_from_c_pose(pose: &CastorSurfacePose, part_id: &str) -> Result<Pose, i32> {
    let response = response_from_code(pose.grip.response)?;
    let grip = Grip {
        part_index: if pose.grip.part_index >= 0 { pose.grip.part_index as usize } else { 0 },
        part_id: part_id.to_owned(),
        kind: castor_player::rig::PartKind::Accessory,
        response,
        separated: pose.grip.separated != 0,
        start: [pose.grip.start_x, pose.grip.start_y],
        edge: pose.grip.edge,
        radius: pose.grip.radius,
        triangle: pose.grip.triangle,
        weights: pose.grip.weights,
    };
    Ok(Pose {
        grip,
        translation: [pose.translation_x, pose.translation_y],
        depth: pose.depth,
        drape: [pose.drape_x, pose.drape_y],
    })
}

unsafe fn string_from_raw<'a>(pointer: *const u8, length: usize) -> Result<&'a str, i32> {
    let bytes = raw_slice(pointer, length)?;
    std::str::from_utf8(bytes).map_err(|_| CASTOR_INVALID_ARGUMENT)
}

fn grip_to_c(grip: &Grip) -> CastorSurfaceGrip {
    CastorSurfaceGrip {
        found: 1,
        part_index: grip.part_index as i32,
        response: grip.response.code(),
        separated: grip.separated as u8,
        uses_patch: grip.uses_patch() as u8,
        reserved: 0,
        start_x: grip.start[0],
        start_y: grip.start[1],
        edge: grip.edge,
        radius: grip.radius,
        triangle: grip.triangle,
        weights: grip.weights,
    }
}

fn interaction_from_c(state: &CastorSurfaceInteractionState) -> Result<Interaction, i32> {
    let grip = if state.has_grip != 0 {
        let response = response_from_code(state.grip.response)?;
        Some(MotionGrip {
            response,
            separated: state.grip.separated != 0,
            start: [state.grip.start_x, state.grip.start_y],
            edge: state.grip.edge,
            radius: state.grip.radius,
        })
    } else {
        None
    };
    Ok(Interaction {
        grip,
        has_held: state.has_held != 0,
        hand: [state.hand_x, state.hand_y],
        pin: surface_motion::Spring2 {
            value: [state.pin_value_x, state.pin_value_y],
            velocity: [state.pin_velocity_x, state.pin_velocity_y],
            frequency: state.pin_frequency,
            damping_ratio: state.pin_damping_ratio,
        },
        lift: surface_motion::Spring1 {
            value: state.lift_value,
            velocity: state.lift_velocity,
            frequency: state.lift_frequency,
            damping_ratio: state.lift_damping_ratio,
        },
        skirt: surface_motion::Spring2 {
            value: [state.skirt_value_x, state.skirt_value_y],
            velocity: [state.skirt_velocity_x, state.skirt_velocity_y],
            frequency: state.skirt_frequency,
            damping_ratio: state.skirt_damping_ratio,
        },
        time: if state.has_time != 0 { Some(state.time) } else { None },
    })
}

fn interaction_to_c(interaction: &Interaction) -> CastorSurfaceInteractionState {
    let grip = match &interaction.grip {
        Some(grip) => CastorSurfaceGrip {
            found: 1,
            part_index: -1,
            response: grip.response.code(),
            separated: grip.separated as u8,
            uses_patch: grip.response.uses_patch() as u8,
            reserved: 0,
            start_x: grip.start[0],
            start_y: grip.start[1],
            edge: grip.edge,
            radius: grip.radius,
            triangle: [0; 3],
            weights: [0.0; 3],
        },
        None => CastorSurfaceGrip::empty(),
    };
    CastorSurfaceInteractionState {
        grip,
        has_grip: interaction.grip.is_some() as u8,
        has_held: interaction.has_held as u8,
        has_time: interaction.time.is_some() as u8,
        reserved: 0,
        hand_x: interaction.hand[0],
        hand_y: interaction.hand[1],
        pin_value_x: interaction.pin.value[0],
        pin_value_y: interaction.pin.value[1],
        pin_velocity_x: interaction.pin.velocity[0],
        pin_velocity_y: interaction.pin.velocity[1],
        pin_frequency: interaction.pin.frequency,
        pin_damping_ratio: interaction.pin.damping_ratio,
        lift_value: interaction.lift.value,
        lift_velocity: interaction.lift.velocity,
        lift_frequency: interaction.lift.frequency,
        lift_damping_ratio: interaction.lift.damping_ratio,
        skirt_value_x: interaction.skirt.value[0],
        skirt_value_y: interaction.skirt.value[1],
        skirt_velocity_x: interaction.skirt.velocity[0],
        skirt_velocity_y: interaction.skirt.velocity[1],
        skirt_frequency: interaction.skirt.frequency,
        skirt_damping_ratio: interaction.skirt.damping_ratio,
        time: interaction.time.unwrap_or(0.0),
    }
}

crate::castor_ffi! {
    /// Builds a surface rig handle from the CSUR version-1 blob written by
    /// Swift's `RustSurfaceRig`.
    fn castor_surface_rig_create(
        blob: *const u8,
        blob_length: usize,
        out_rig: *mut *mut CastorSurfaceRig,
    ) -> i32 {
        if blob.is_null() || out_rig.is_null() || blob_length > MAX_SURFACE_BLOB_BYTES {
            return CASTOR_INVALID_ARGUMENT;
        }
        let bytes = slice::from_raw_parts(blob, blob_length);
        let rig = match SurfaceRig::from_blob(bytes) {
            Ok(rig) => rig,
            Err(error) => return status_for(error),
        };
        *out_rig = Box::into_raw(Box::new(CastorSurfaceRig { rig, poisoned: AtomicBool::new(false) }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_rig_destroy(rig: *mut CastorSurfaceRig) -> () {
        if !rig.is_null() {
            drop(Box::from_raw(rig));
        }
    }
}

crate::castor_ffi! {
    /// `SurfaceGrip.hit`. `vertices` is a dictionary flattened into parallel
    /// arrays (one entry per present part id), `parameters` is indexed by the
    /// rig's parameter table, and `alpha` samples texture alpha at UVs.
    #[allow(clippy::too_many_arguments)]
    fn castor_surface_grip_hit(
        rig: *const CastorSurfaceRig,
        vertex_ids: *const u8,
        vertex_ids_length: usize,
        vertex_id_offsets: *const usize,
        vertex_id_lengths: *const usize,
        vertex_offsets: *const usize,
        vertex_counts: *const usize,
        vertex_part_count: usize,
        vertices_xyz: *const f32,
        vertices_xyz_length: usize,
        parameter_values: *const f32,
        parameter_present: *const u8,
        parameter_count: usize,
        pose: *const CastorSurfacePose,
        pose_part_id: *const u8,
        pose_part_id_len: usize,
        point_x: f32,
        point_y: f32,
        alpha: AlphaCallback,
        alpha_context: *mut c_void,
        out_grip: *mut CastorSurfaceGrip,
    ) handle(rig) -> i32 {
        if rig.is_null() || out_grip.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(alpha) = alpha else { return CASTOR_INVALID_ARGUMENT };
        let rig_ref = &(*rig).rig;
        if parameter_count != rig_ref.parameters.len() || vertices_xyz_length % 3 != 0 {
            return CASTOR_INVALID_ARGUMENT;
        }
        if vertices_xyz_length / 3 > MAX_VERTEX_COUNT {
            return CASTOR_INVALID_ARGUMENT;
        }
        let parameter_values = match raw_slice(parameter_values, parameter_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let parameter_present = match raw_slice(parameter_present, parameter_count) {
            Ok(present) => present,
            Err(status) => return status,
        };
        let mut parameters: Vec<Option<f32>> = Vec::new();
        if parameters.try_reserve_exact(parameter_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for index in 0..parameter_count {
            parameters.push(if parameter_present[index] != 0 {
                Some(parameter_values[index])
            } else {
                None
            });
        }
        let id_bytes = match raw_slice(vertex_ids, vertex_ids_length) {
            Ok(bytes) => bytes,
            Err(status) => return status,
        };
        let id_offsets = match raw_slice(vertex_id_offsets, vertex_part_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let id_lengths = match raw_slice(vertex_id_lengths, vertex_part_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let vertex_offsets = match raw_slice(vertex_offsets, vertex_part_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let vertex_counts = match raw_slice(vertex_counts, vertex_part_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let vertex_floats = match raw_slice(vertices_xyz, vertices_xyz_length) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let total_vertices = vertices_xyz_length / 3;
        let mut entries: Vec<(&[u8], V3Slice)> = Vec::new();
        if entries.try_reserve_exact(vertex_part_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for index in 0..vertex_part_count {
            let id_start = match id_offsets[index].checked_add(id_lengths[index]) {
                Some(end) if end <= id_bytes.len() => id_offsets[index],
                _ => return CASTOR_INVALID_ARGUMENT,
            };
            let id_end = id_start + id_lengths[index];
            let v_start = match vertex_offsets[index].checked_add(vertex_counts[index]) {
                Some(end) if end <= total_vertices => vertex_offsets[index],
                _ => return CASTOR_INVALID_ARGUMENT,
            };
            let v_end = v_start + vertex_counts[index];
            let float_start = match v_start.checked_mul(3) {
                Some(value) => value,
                None => return CASTOR_INVALID_ARGUMENT,
            };
            let float_end = match v_end.checked_mul(3) {
                Some(value) => value,
                None => return CASTOR_INVALID_ARGUMENT,
            };
            let Some(slice) = V3Slice::new(&vertex_floats[float_start..float_end]) else {
                return CASTOR_INVALID_ARGUMENT;
            };
            entries.push((&id_bytes[id_start..id_end], slice));
        }
        let pose_value: Option<Pose>;
        if pose.is_null() {
            pose_value = None;
        } else {
            let part_id = match string_from_raw(pose_part_id, pose_part_id_len) {
                Ok(value) => value,
                Err(status) => return status,
            };
            pose_value = match grip_from_c_pose(&(*pose), part_id) {
                Ok(value) => Some(value),
                Err(status) => return status,
            };
        }
        let lookup = |id: &str| -> Option<V3Slice> {
            let wanted = id.as_bytes();
            entries.iter().find(|(bytes, _)| *bytes == wanted).map(|(_, slice)| *slice)
        };
        let mut alpha_callback = |part_id: &str, uv: V2| -> f32 {
            // SAFETY: the callback and its context are provided by the caller
            // for the duration of this call.
            unsafe { alpha(alpha_context, part_id.as_ptr(), part_id.len(), uv[0], uv[1]) }
        };
        let result = surface::hit(
            rig_ref,
            lookup,
            &parameters,
            pose_value.as_ref(),
            [point_x, point_y],
            &mut alpha_callback,
        );
        let hit = match result {
            Ok(value) => value,
            Err(error) => return status_for(error),
        };
        let out = match hit {
            Some(grip) => grip_to_c(&grip),
            None => CastorSurfaceGrip::empty(),
        };
        *out_grip = out;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// `SurfacePatch.init` validation and anchor center. `out_valid` is 1 and
    /// the center is written when Swift's guard succeeds; 0 when it returns
    /// nil (not an error).
    fn castor_surface_patch_anchor(
        pose: *const CastorSurfacePose,
        pose_part_id: *const u8,
        pose_part_id_len: usize,
        vertices_xyz: *const f32,
        vertices_xyz_length: usize,
        image_size_x: f32,
        image_size_y: f32,
        out_valid: *mut i32,
        out_center_x: *mut f32,
        out_center_y: *mut f32,
    ) -> i32 {
        if pose.is_null() || out_valid.is_null() || out_center_x.is_null() || out_center_y.is_null()
            || vertices_xyz_length % 3 != 0 || vertices_xyz_length / 3 > MAX_VERTEX_COUNT
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pose_part = match string_from_raw(pose_part_id, pose_part_id_len) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let pose_value = match grip_from_c_pose(&(*pose), pose_part) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let vertices_raw = match raw_slice(vertices_xyz, vertices_xyz_length) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let slice = match V3Slice::new(vertices_raw) {
            Some(value) => value,
            None => return CASTOR_INVALID_ARGUMENT,
        };
        let projection = Projection::from_image_size([image_size_x, image_size_y]);
        let center = patch_center(&pose_value, &projection, |_| Some(slice));
        match center {
            Some(center) => {
                *out_valid = 1;
                *out_center_x = center[0];
                *out_center_y = center[1];
            }
            None => {
                *out_valid = 0;
                *out_center_x = 0.0;
                *out_center_y = 0.0;
            }
        }
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// `SurfacePatch.deform`: returns a Rust-owned mesh (null pointers when
    /// the patch returns nil); release it with `castor_surface_patch_mesh_free`.
    #[allow(clippy::too_many_arguments)]
    fn castor_surface_patch_deform(
        pose: *const CastorSurfacePose,
        pose_part_id: *const u8,
        pose_part_id_len: usize,
        center_x: f32,
        center_y: f32,
        radius: f32,
        image_size_x: f32,
        image_size_y: f32,
        part_id: *const u8,
        part_id_len: usize,
        vertices_xyz: *const f32,
        vertices_xyz_length: usize,
        uvs_xy: *const f32,
        uvs_xy_length: usize,
        indices: *const u32,
        index_count: usize,
        out_mesh: *mut CastorSurfacePatchMesh,
    ) -> i32 {
        if pose.is_null() || out_mesh.is_null()
            || vertices_xyz_length % 3 != 0 || uvs_xy_length % 2 != 0
            || vertices_xyz_length / 3 > MAX_VERTEX_COUNT
            || uvs_xy_length / 2 > MAX_UV_COUNT
            || index_count > MAX_INDEX_COUNT
        {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pose_part = match string_from_raw(pose_part_id, pose_part_id_len) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let target_part = match string_from_raw(part_id, part_id_len) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let pose_value = match grip_from_c_pose(&(*pose), pose_part) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let vertices_raw = match raw_slice(vertices_xyz, vertices_xyz_length) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let uvs_raw = match raw_slice(uvs_xy, uvs_xy_length) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let indices_raw = match raw_slice(indices, index_count) {
            Ok(values) => values,
            Err(status) => return status,
        };
        let vertex_count = vertices_xyz_length / 3;
        let uv_count = uvs_xy_length / 2;
        let mut vertices: Vec<[f32; 3]> = Vec::new();
        if vertices.try_reserve_exact(vertex_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for chunk in vertices_raw.chunks_exact(3) {
            vertices.push([chunk[0], chunk[1], chunk[2]]);
        }
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        if uvs.try_reserve_exact(uv_count).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for chunk in uvs_raw.chunks_exact(2) {
            uvs.push([chunk[0], chunk[1]]);
        }
        let projection = Projection::from_image_size([image_size_x, image_size_y]);
        let patch = Patch {
            center: [center_x, center_y],
            radius,
            pose: &pose_value,
            projection,
        };
        let mesh = match patch.deform(&vertices, target_part, &uvs, indices_raw) {
            Ok(value) => value,
            Err(error) => return status_for(error),
        };
        let Some(mesh) = mesh else {
            *out_mesh = CastorSurfacePatchMesh::empty();
            return CASTOR_OK;
        };
        fn leak_f32(values: Vec<f32>) -> (*mut f32, usize, usize) {
            if values.is_empty() {
                return (std::ptr::null_mut(), 0, 0);
            }
            let mut values = std::mem::ManuallyDrop::new(values);
            (values.as_mut_ptr(), values.len(), values.capacity())
        }
        fn leak_u32(values: Vec<u32>) -> (*mut u32, usize, usize) {
            if values.is_empty() {
                return (std::ptr::null_mut(), 0, 0);
            }
            let mut values = std::mem::ManuallyDrop::new(values);
            (values.as_mut_ptr(), values.len(), values.capacity())
        }
        let mut positions_flat: Vec<f32> = Vec::new();
        if positions_flat.try_reserve_exact(mesh.positions.len() * 3).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for p in &mesh.positions {
            positions_flat.push(p[0]);
            positions_flat.push(p[1]);
            positions_flat.push(p[2]);
        }
        let mut uvs_flat: Vec<f32> = Vec::new();
        if uvs_flat.try_reserve_exact(mesh.uvs.len() * 2).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for uv in &mesh.uvs {
            uvs_flat.push(uv[0]);
            uvs_flat.push(uv[1]);
        }
        let (positions, position_count, position_capacity) = leak_f32(positions_flat);
        let (uvs_ptr, uv_count_out, uv_capacity) = leak_f32(uvs_flat);
        let (indices_ptr, index_count_out, index_capacity) = leak_u32(mesh.indices);
        let (light, light_count, light_capacity) = leak_f32(mesh.light);
        *out_mesh = CastorSurfacePatchMesh {
            present: 1,
            reserved: [0; 7],
            positions,
            position_count,
            position_capacity,
            uvs: uvs_ptr,
            uv_count: uv_count_out,
            uv_capacity,
            indices: indices_ptr,
            index_count: index_count_out,
            index_capacity,
            light,
            light_count,
            light_capacity,
        };
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_patch_mesh_free(mesh: *mut CastorSurfacePatchMesh) -> () {
        if mesh.is_null() {
            return;
        }
        let mesh = &mut *mesh;
        if !mesh.positions.is_null() && mesh.position_capacity >= mesh.position_count {
            // SAFETY: the buffer was produced by Vec::leak in deform.
            drop(unsafe { Vec::from_raw_parts(mesh.positions, mesh.position_count, mesh.position_capacity) });
        }
        if !mesh.uvs.is_null() && mesh.uv_capacity >= mesh.uv_count {
            // SAFETY: as above.
            drop(unsafe { Vec::from_raw_parts(mesh.uvs, mesh.uv_count, mesh.uv_capacity) });
        }
        if !mesh.indices.is_null() && mesh.index_capacity >= mesh.index_count {
            // SAFETY: as above.
            drop(unsafe { Vec::from_raw_parts(mesh.indices, mesh.index_count, mesh.index_capacity) });
        }
        if !mesh.light.is_null() && mesh.light_capacity >= mesh.light_count {
            // SAFETY: as above.
            drop(unsafe { Vec::from_raw_parts(mesh.light, mesh.light_count, mesh.light_capacity) });
        }
        *mesh = CastorSurfacePatchMesh::empty();
    }
}

crate::castor_ffi! {
    /// `SurfacePatch.unproject`.
    #[allow(clippy::too_many_arguments)]
    fn castor_surface_patch_unproject(
        pose: *const CastorSurfacePose,
        pose_part_id: *const u8,
        pose_part_id_len: usize,
        center_x: f32,
        center_y: f32,
        radius: f32,
        image_size_x: f32,
        image_size_y: f32,
        point_x: f32,
        point_y: f32,
        out_x: *mut f32,
        out_y: *mut f32,
    ) -> i32 {
        if pose.is_null() || out_x.is_null() || out_y.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let pose_part = match string_from_raw(pose_part_id, pose_part_id_len) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let pose_value = match grip_from_c_pose(&(*pose), pose_part) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let projection = Projection::from_image_size([image_size_x, image_size_y]);
        let patch = Patch { center: [center_x, center_y], radius, pose: &pose_value, projection };
        let result = patch.unproject([point_x, point_y]);
        *out_x = result[0];
        *out_y = result[1];
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_interaction_init(state: *mut CastorSurfaceInteractionState) -> i32 {
        if state.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let interaction = Interaction::new();
        *state = interaction_to_c(&interaction);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_interaction_begin(
        state: *mut CastorSurfaceInteractionState,
        contact: *const CastorSurfaceGrip,
    ) -> i32 {
        if state.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut interaction = match interaction_from_c(&*state) {
            Ok(value) => value,
            Err(status) => return status,
        };
        if contact.is_null() {
            interaction.begin(None);
        } else {
            let grip = match motion_grip_from_c(&*contact) {
                Ok(value) => value,
                Err(status) => return status,
            };
            interaction.begin(Some(grip));
        }
        *state = interaction_to_c(&interaction);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_interaction_move(
        state: *mut CastorSurfaceInteractionState,
        point_x: f32,
        point_y: f32,
    ) -> i32 {
        if state.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut interaction = match interaction_from_c(&*state) {
            Ok(value) => value,
            Err(status) => return status,
        };
        interaction.move_to([point_x, point_y]);
        *state = interaction_to_c(&interaction);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_interaction_end(state: *mut CastorSurfaceInteractionState) -> i32 {
        if state.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut interaction = match interaction_from_c(&*state) {
            Ok(value) => value,
            Err(status) => return status,
        };
        interaction.end();
        *state = interaction_to_c(&interaction);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_surface_interaction_update(
        state: *mut CastorSurfaceInteractionState,
        now: f64,
        out_result: *mut CastorSurfacePoseResult,
    ) -> i32 {
        if state.is_null() || out_result.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut interaction = match interaction_from_c(&*state) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let outcome = interaction.update(now);
        let result = match outcome.pose {
            PoseChange::Keep => CastorSurfacePoseResult {
                action: 0,
                grip_cleared: outcome.grip_cleared as i32,
                translation_x: 0.0,
                translation_y: 0.0,
                depth: 0.0,
                drape_x: 0.0,
                drape_y: 0.0,
            },
            PoseChange::Set { translation, depth, drape } => CastorSurfacePoseResult {
                action: 1,
                grip_cleared: outcome.grip_cleared as i32,
                translation_x: translation[0],
                translation_y: translation[1],
                depth,
                drape_x: drape[0],
                drape_y: drape[1],
            },
            PoseChange::Clear => CastorSurfacePoseResult {
                action: 2,
                grip_cleared: outcome.grip_cleared as i32,
                translation_x: 0.0,
                translation_y: 0.0,
                depth: 0.0,
                drape_x: 0.0,
                drape_y: 0.0,
            },
        };
        *state = interaction_to_c(&interaction);
        *out_result = result;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// `SurfacePose.applyPosture`: `values` and `present` hold the nine
    /// standard slots in `POSTURE_IDS` order.
    #[allow(clippy::too_many_arguments)]
    fn castor_surface_apply_posture(
        grip: *const CastorSurfaceGrip,
        part_id: *const u8,
        part_id_len: usize,
        translation_x: f32,
        translation_y: f32,
        values: *mut f32,
        present: *mut u8,
        count: usize,
    ) -> i32 {
        if grip.is_null() || values.is_null() || present.is_null() || count != POSTURE_SLOT_COUNT {
            return CASTOR_INVALID_ARGUMENT;
        }
        let response = match response_from_code((*grip).response) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let part = match string_from_raw(part_id, part_id_len) {
            Ok(value) => value,
            Err(status) => return status,
        };
        let values_in = slice::from_raw_parts(values, POSTURE_SLOT_COUNT);
        let present_in = slice::from_raw_parts(present, POSTURE_SLOT_COUNT);
        let mut values_local = [0.0f32; POSTURE_SLOT_COUNT];
        let mut present_local = [0u8; POSTURE_SLOT_COUNT];
        values_local.copy_from_slice(values_in);
        present_local.copy_from_slice(present_in);
        surface_motion::apply_posture(
            response,
            part,
            [translation_x, translation_y],
            &mut values_local,
            &mut present_local,
        );
        let values_out = slice::from_raw_parts_mut(values, POSTURE_SLOT_COUNT);
        let present_out = slice::from_raw_parts_mut(present, POSTURE_SLOT_COUNT);
        values_out.copy_from_slice(&values_local);
        present_out.copy_from_slice(&present_local);
        CASTOR_OK
    }
}

crate::castor_ffi! {
    /// `ClothGrip.grab`. `covers` decides whether the part's picture shows at
    /// the point; parameter fields in the result index the rig parameter table.
    fn castor_surface_cloth_grip_grab(
        rig: *const CastorSurfaceRig,
        point_x: f32,
        point_y: f32,
        covers: CoversCallback,
        covers_context: *mut c_void,
        out_grip: *mut CastorClothGrip,
    ) handle(rig) -> i32 {
        if rig.is_null() || out_grip.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(covers) = covers else { return CASTOR_INVALID_ARGUMENT };
        let mut callback = |part_index: usize, point: V2| -> bool {
            // SAFETY: the callback and its context are valid for this call.
            unsafe { covers(covers_context, part_index, point[0], point[1]) != 0 }
        };
        let result = cloth_grip::grab(&(*rig).rig, [point_x, point_y], &mut callback);
        let grip = match result {
            Ok(value) => value,
            Err(error) => return status_for(error),
        };
        let out = match grip {
            Some(grip) => CastorClothGrip {
                found: 1,
                part_index: grip.part_index as i32,
                grab: grip.grab as i32,
                grab_y: grip.grab_y as i32,
                pull: grip.pull as i32,
                pull_x: grip.pull_x as i32,
                pull_y: grip.pull_y as i32,
                grab_value_x: grip.grab_value[0],
                grab_value_y: grip.grab_value[1],
                start_x: grip.start[0],
                start_y: grip.start[1],
                reach_x: grip.reach[0],
                reach_y: grip.reach[1],
            },
            None => CastorClothGrip {
                found: 0,
                part_index: -1,
                grab: 0,
                grab_y: 0,
                pull: 0,
                pull_x: 0,
                pull_y: 0,
                grab_value_x: 0.0,
                grab_value_y: 0.0,
                start_x: 0.0,
                start_y: 0.0,
                reach_x: 0.0,
                reach_y: 0.0,
            },
        };
        *out_grip = out;
        CASTOR_OK
    }
}
