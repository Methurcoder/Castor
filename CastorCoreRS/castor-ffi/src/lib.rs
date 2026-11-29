//! C ABI for Castor's shared Rust core.
//!
//! Every exported function lives in this crate so that the app links exactly
//! one Rust static library (`castor_core`). Each entry point checks its
//! pointers and lengths and reports failures as status codes; none panics on
//! bad input.

pub mod gif;
pub mod raster;
pub mod motion;
pub mod player;
pub mod rig;

pub const CASTOR_OK: i32 = 0;
pub const CASTOR_INVALID_ARGUMENT: i32 = 1;
pub const CASTOR_INVALID_STATE: i32 = 2;
pub const CASTOR_INTERNAL_ERROR: i32 = 3;

/// Static, NUL-terminated version of the core; the caller must not free it.
#[no_mangle]
pub extern "C" fn castor_core_version() -> *const u8 {
    b"0.2.0\0".as_ptr()
}
