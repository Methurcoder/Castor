//! C ABI for Castor's shared Rust core.
//!
//! Every exported function lives in this crate so that the app links exactly
//! one Rust static library (`castor_core`). Each entry point checks its
//! pointers and lengths and reports failures as status codes; none panics on
//! bad input.
//!
//! Panic policy (phase 0): no unwind may cross the C ABI boundary. Every C
//! entry point is emitted by the `castor_ffi!` macro defined below, which runs
//! the body inside `std::panic::catch_unwind`. The macro definition is the
//! ONLY place in `castor-ffi/src` that may contain `#[no_mangle]` or an
//! `extern "C" fn`; `scripts/tests/test_castor_core_rs.py` enforces this.
//!
//! Convention:
//!
//! ```text
//! crate::castor_ffi! {
//!     /// Docs are forwarded to the generated C entry point.
//!     fn castor_name(arg: *mut CastorThing) handle(arg) -> i32 {
//!         // Body; early `return` works as usual.
//!         CASTOR_OK
//!     }
//! }
//!
//! crate::castor_ffi! {
//!     fn castor_other(arg: *const CastorThing) -> usize {
//!         0
//!     }
//! }
//! ```
//!
//! `handle(arg)` is optional. When present it names the reusable handle
//! argument: the guard checks that handle's poison flag before running the
//! body (returning the return type's safe fallback if poisoned), and marks
//! the handle poisoned if the body panics. `*_destroy` functions omit
//! `handle(...)` so they can always free a poisoned handle. A new export is
//! only considered wrapped when its function name appears in a `castor_ffi!`
//! invocation in `castor-ffi/src/*.rs` (test-only probes are named
//! `castor_test_*` and live under `#[cfg(test)]`).
//!
//! `i32` normally falls back to `CASTOR_INTERNAL_ERROR` (status codes). A
//! value-returning function that happens to use `i32` writes
//! `fallback <value> => i32`, e.g. `fallback 0 => i32` for a behavior enum.

use std::ptr;

pub mod gif;
pub mod raster;
pub mod motion;
pub mod player;
pub mod rig;
pub mod surface;
pub mod format;
pub mod infer;
pub mod conversation;
pub mod conversation_agent;
pub mod conversation_claude;
pub mod conversation_codex;
pub mod conversation_net;
pub mod install;

pub const CASTOR_OK: i32 = 0;
pub const CASTOR_INVALID_ARGUMENT: i32 = 1;
pub const CASTOR_INVALID_STATE: i32 = 2;
pub const CASTOR_INTERNAL_ERROR: i32 = 3;

/// Return value used when a panic is caught at an FFI boundary (or when a
/// call is rejected because its handle was poisoned).
pub trait FfiPanicFallback {
    const FALLBACK: Self;
}

impl FfiPanicFallback for () {
    const FALLBACK: Self = ();
}

impl FfiPanicFallback for i32 {
    const FALLBACK: Self = CASTOR_INTERNAL_ERROR;
}

impl FfiPanicFallback for u32 {
    const FALLBACK: Self = 0;
}

impl FfiPanicFallback for usize {
    const FALLBACK: Self = 0;
}

impl FfiPanicFallback for i64 {
    const FALLBACK: Self = 0;
}

impl FfiPanicFallback for *const u8 {
    const FALLBACK: Self = ptr::null();
}

impl<T> FfiPanicFallback for *mut T {
    const FALLBACK: Self = ptr::null_mut();
}

/// Implemented by every opaque handle with reusable state. The flag uses
/// interior mutability so const-handle getters can poison it too.
pub trait FfiHandle {
    fn is_poisoned(&self) -> bool;
    fn poison(&self);
}

/// Runs `body` under `catch_unwind`, returning the type's safe fallback on
/// panic.
pub fn ffi_guard<R: FfiPanicFallback, F: FnOnce() -> R>(body: F) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => R::FALLBACK,
    }
}

/// Like `ffi_guard`, with an explicit fallback value (for non-status `i32`
/// getters such as behavior codes whose safe value is 0, not error code 3).
pub fn ffi_guard_or<R, F: FnOnce() -> R>(fallback: R, body: F) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => fallback,
    }
}

/// Like `ffi_guard_handle`, with an explicit fallback value.
///
/// # Safety
/// If `handle` is non-null it must point to a live, properly aligned `H`.
pub unsafe fn ffi_guard_handle_or<R, H: FfiHandle, F: FnOnce() -> R>(
    handle: *const H,
    fallback: R,
    body: F,
) -> R {
    if !handle.is_null() && (*handle).is_poisoned() {
        return fallback;
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(_) => {
            if !handle.is_null() {
                (*handle).poison();
            }
            fallback
        }
    }
}

/// Like `ffi_guard`, plus handle poisoning.
///
/// # Safety
/// If `handle` is non-null it must point to a live, properly aligned `H`.
pub unsafe fn ffi_guard_handle<R: FfiPanicFallback, H: FfiHandle, F: FnOnce() -> R>(
    handle: *const H,
    body: F,
) -> R {
    ffi_guard_handle_or(handle, R::FALLBACK, body)
}

/// Expands one C export. This is the only place that emits `#[no_mangle]` or
/// an `extern "C" fn`; every entry point must use one of these arms. An
/// optional `fallback <value> =>` selects the value returned after a panic or
/// for a poisoned handle instead of the return type's default fallback.
#[macro_export]
macro_rules! castor_ffi {
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident : $ty:ty),* $(,)?)
        handle($handle:ident)
        fallback $fallback:expr => $ret:ty
        $body:block
    ) => {
        $(#[$meta])*
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            // SAFETY: the C caller must pass a live handle or null.
            $crate::ffi_guard_handle_or($handle, $fallback, || -> $ret { $body })
        }
    };
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident : $ty:ty),* $(,)?)
        fallback $fallback:expr => $ret:ty
        $body:block
    ) => {
        $(#[$meta])*
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            $crate::ffi_guard_or($fallback, || -> $ret { $body })
        }
    };
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident : $ty:ty),* $(,)?)
        handle($handle:ident)
        -> $ret:ty
        $body:block
    ) => {
        $(#[$meta])*
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            // SAFETY: the C caller must pass a live handle or null.
            $crate::ffi_guard_handle($handle, || -> $ret { $body })
        }
    };
    (
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident : $ty:ty),* $(,)?)
        -> $ret:ty
        $body:block
    ) => {
        $(#[$meta])*
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            $crate::ffi_guard(|| -> $ret { $body })
        }
    };
}

crate::castor_ffi! {
    /// Static, NUL-terminated version of the core; the caller must not free it.
    fn castor_core_version() -> *const u8 {
        b"0.2.0\0".as_ptr()
    }
}

crate::castor_ffi! {
    /// ABI revision implemented by this static library.
    fn castor_core_abi_version() -> u32 {
        28
    }
}

crate::castor_ffi! {
    /// Tells the core whether the calling Swift binary uses unoptimized Debug
    /// math (separate sin/cos calls). The Release static library defaults to
    /// optimized Swift behavior; Debug Swift callers set 1 before rig use.
    fn castor_core_set_swift_debug_math(enabled: u8) -> () {
        let debug = enabled != 0;
        castor_player::math::DEBUG_MATH.store(debug, std::sync::atomic::Ordering::Relaxed);
        castor_motion::core::DEBUG_MATH.store(debug, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
