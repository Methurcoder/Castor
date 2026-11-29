//! C ABI for `castor-player` (rig deformation).

use std::slice;

use castor_player::{Evaluator, Rig};

use crate::{CASTOR_INVALID_ARGUMENT, CASTOR_OK};

pub struct CastorDeformer {
    evaluator: Evaluator,
    /// Vertex count of each part, in rig order.
    counts: Vec<usize>,
    total: usize,
}

/// Builds an evaluator from the blob written by Swift's `RustDeformation`.
#[no_mangle]
pub unsafe extern "C" fn castor_deformer_create(
    blob: *const u8,
    blob_length: usize,
    out_deformer: *mut *mut CastorDeformer,
) -> i32 {
    if blob.is_null() || out_deformer.is_null() {
        return CASTOR_INVALID_ARGUMENT;
    }
    let Ok(rig) = Rig::from_blob(slice::from_raw_parts(blob, blob_length)) else {
        return CASTOR_INVALID_ARGUMENT;
    };
    let counts: Vec<usize> = rig.parts.iter().map(|p| p.mesh.vertices.len()).collect();
    let total = counts.iter().sum();
    *out_deformer = Box::into_raw(Box::new(CastorDeformer { evaluator: Evaluator::new(rig), counts, total }));
    CASTOR_OK
}

#[no_mangle]
pub unsafe extern "C" fn castor_deformer_destroy(deformer: *mut CastorDeformer) {
    if !deformer.is_null() {
        drop(Box::from_raw(deformer));
    }
}

/// Total vertex count over all parts (the output holds 3 floats per vertex).
#[no_mangle]
pub unsafe extern "C" fn castor_deformer_vertex_count(deformer: *const CastorDeformer) -> usize {
    if deformer.is_null() {
        return 0;
    }
    (*deformer).total
}

/// Evaluates the 3D deformation. `values` holds one float per parameter-table
/// entry (NaN = absent). Writes x, y, depth for every vertex of every part, in
/// rig order, into `out_xyz` (`3 * vertex_count` floats).
#[no_mangle]
pub unsafe extern "C" fn castor_deformer_evaluate(
    deformer: *const CastorDeformer,
    values: *const f32,
    value_count: usize,
    out_xyz: *mut f32,
    out_length: usize,
) -> i32 {
    if deformer.is_null() || out_xyz.is_null() || (values.is_null() && value_count > 0) {
        return CASTOR_INVALID_ARGUMENT;
    }
    let deformer = &*deformer;
    if value_count != deformer.evaluator.rig().defaults.len() || out_length < deformer.total * 3 {
        return CASTOR_INVALID_ARGUMENT;
    }
    let values = if value_count == 0 { &[][..] } else { slice::from_raw_parts(values, value_count) };
    let out = slice::from_raw_parts_mut(out_xyz, deformer.total * 3);
    let parts = deformer.evaluator.evaluate(values);
    let mut at = 0;
    for (part, &count) in parts.iter().zip(&deformer.counts) {
        for i in 0..count {
            let v = part.get(i).copied().unwrap_or([f32::NAN; 3]);
            out[at] = v[0];
            out[at + 1] = v[1];
            out[at + 2] = v[2];
            at += 3;
        }
    }
    CASTOR_OK
}
