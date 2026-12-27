//! C ABI for `castor-player` (rig deformation).

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_player::{BlobError, Evaluator, Rig};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

/// Size limits for the caller-supplied rig blob. A real character blob is a
/// few hundred KiB at most; 256 MiB keeps every practical rig valid while a
/// corrupt count cannot ask for unbounded memory. Rigs above one million
/// vertices are rejected (enough for tens of thousands of mesh parts).
const MAX_BLOB_BYTES: usize = 256 * 1024 * 1024;
const MAX_TOTAL_VERTICES: usize = 1 << 20;

pub struct CastorDeformer {
    evaluator: Evaluator,
    /// Vertex count of each part, in rig order.
    counts: Vec<usize>,
    total: usize,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorDeformer {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

crate::castor_ffi! {
    /// Builds an evaluator from the version-2 blob written by Swift's
    /// `RustDeformation`. Malformed or older-version blobs are rejected.
    fn castor_deformer_create(
        blob: *const u8,
        blob_length: usize,
        out_deformer: *mut *mut CastorDeformer,
    ) -> i32 {
        if blob.is_null() || out_deformer.is_null() || blob_length > MAX_BLOB_BYTES {
            return CASTOR_INVALID_ARGUMENT;
        }
        let rig = match Rig::from_blob(slice::from_raw_parts(blob, blob_length)) {
            Ok(rig) => rig,
            Err(BlobError::OutOfMemory) => return CASTOR_INTERNAL_ERROR,
            Err(BlobError::Invalid) => return CASTOR_INVALID_ARGUMENT,
        };
        let mut counts: Vec<usize> = Vec::new();
        if counts.try_reserve_exact(rig.parts.len()).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        let mut total: usize = 0;
        for part in &rig.parts {
            let Some(next) = total.checked_add(part.mesh.vertices.len()) else {
                return CASTOR_INVALID_ARGUMENT;
            };
            total = next;
            if total > MAX_TOTAL_VERTICES {
                return CASTOR_INVALID_ARGUMENT;
            }
            counts.push(part.mesh.vertices.len());
        }
        let evaluator = Evaluator::new(rig);
        *out_deformer = Box::into_raw(Box::new(CastorDeformer {
            evaluator,
            counts,
            total,
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_deformer_destroy(deformer: *mut CastorDeformer) -> () {
        if !deformer.is_null() {
            drop(Box::from_raw(deformer));
        }
    }
}

crate::castor_ffi! {
    /// Total vertex count over all parts (the output holds 3 floats per vertex).
    fn castor_deformer_vertex_count(deformer: *const CastorDeformer) handle(deformer) -> usize {
        if deformer.is_null() {
            return 0;
        }
        (*deformer).total
    }
}

crate::castor_ffi! {
    /// Evaluates the 3D deformation. `values` holds one float per parameter-table
    /// entry (NaN = absent). Writes x, y, depth for every vertex of every part, in
    /// rig order, into `out_xyz` (`3 * vertex_count` floats).
    fn castor_deformer_evaluate(
        deformer: *const CastorDeformer,
        values: *const f32,
        value_count: usize,
        out_xyz: *mut f32,
        out_length: usize,
    ) handle(deformer) -> i32 {
        if deformer.is_null() || out_xyz.is_null() || (values.is_null() && value_count > 0) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let deformer = &*deformer;
        let Some(output_length) = deformer.total.checked_mul(3) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if value_count != deformer.evaluator.rig().defaults.len() || out_length < output_length {
            return CASTOR_INVALID_ARGUMENT;
        }
        let values = if value_count == 0 { &[][..] } else { slice::from_raw_parts(values, value_count) };
        let parts = deformer.evaluator.evaluate(values);
        let out = slice::from_raw_parts_mut(out_xyz, output_length);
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
}
