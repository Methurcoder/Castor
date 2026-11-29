//! C ABI for `castor-motion` (spring and sway physics).

use castor_motion::{spring2_step, sway_step, Spring};

use crate::{CASTOR_INVALID_ARGUMENT, CASTOR_OK};

/// Advances a damped spring in place and returns the new value.
#[no_mangle]
pub unsafe extern "C" fn castor_motion_spring_step(
    value: *mut f32,
    velocity: *mut f32,
    frequency: f32,
    damping_ratio: f32,
    target: f32,
    delta_time: f32,
) -> i32 {
    if value.is_null() || velocity.is_null() {
        return CASTOR_INVALID_ARGUMENT;
    }
    let mut spring = Spring { value: *value, velocity: *velocity, frequency, damping_ratio };
    spring.step(target, delta_time);
    *value = spring.value;
    *velocity = spring.velocity;
    CASTOR_OK
}

/// Two-axis spring: `value_xy` and `velocity_xy` each hold two floats.
#[no_mangle]
pub unsafe extern "C" fn castor_motion_spring2_step(
    value_xy: *mut f32,
    velocity_xy: *mut f32,
    frequency: f32,
    damping_ratio: f32,
    target_x: f32,
    target_y: f32,
    delta_time: f32,
) -> i32 {
    if value_xy.is_null() || velocity_xy.is_null() {
        return CASTOR_INVALID_ARGUMENT;
    }
    let value = &mut *(value_xy as *mut [f32; 2]);
    let velocity = &mut *(velocity_xy as *mut [f32; 2]);
    spring2_step(value, velocity, frequency, damping_ratio, [target_x, target_y], delta_time);
    CASTOR_OK
}

/// One sway-oscillator step including its safety clamps.
#[no_mangle]
pub unsafe extern "C" fn castor_motion_sway_step(
    position: *mut f32,
    velocity: *mut f32,
    frequency: f32,
    damping_ratio: f32,
    drive: f32,
    delta_time: f32,
) -> i32 {
    if position.is_null() || velocity.is_null() {
        return CASTOR_INVALID_ARGUMENT;
    }
    sway_step(&mut *position, &mut *velocity, frequency, damping_ratio, drive, delta_time);
    CASTOR_OK
}
