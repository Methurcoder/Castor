//! C ABI for `castor-infer` (inference preprocessing and postprocessing).
//!
//! The preparation step exposes the shared image-size check and the reusable
//! handle scaffolding; the segmentation, face, part, repair, depth and
//! parallax entry points are added with their kernels.

use std::sync::atomic::{AtomicBool, Ordering};

use castor_infer::limits::{self, LimitError};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

/// Reusable per-picture state for the inference kernels. It carries the
/// poison flag now so every future handle-based export can use `handle(...)`
/// and a panic leaves the handle usable only for destruction.
pub struct CastorInferWork {
    poisoned: AtomicBool,
}

impl CastorInferWork {
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self { poisoned: AtomicBool::new(false) }
    }
}

impl FfiHandle for CastorInferWork {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

pub(crate) fn status_for(error: LimitError) -> i32 {
    match error {
        LimitError::InvalidArgument => CASTOR_INVALID_ARGUMENT,
        LimitError::Allocation => CASTOR_INTERNAL_ERROR,
    }
}

crate::castor_ffi! {
    /// Validates image dimensions against castor-infer's shared limits and
    /// writes `width * height` to `out_pixels` when non-null. Returns 0 on
    /// success and 1 (invalid argument) without touching `out_pixels` on
    /// failure.
    fn castor_infer_check_image(width: u32, height: u32, out_pixels: *mut u64) -> i32 {
        match limits::check_image_dimensions(width as usize, height as usize) {
            Ok(pixels) => {
                if !out_pixels.is_null() {
                    // SAFETY: the caller passed a writable pointer for one u64.
                    unsafe { *out_pixels = pixels as u64 };
                }
                CASTOR_OK
            }
            Err(error) => status_for(error),
        }
    }
}
