#ifndef CASTOR_MOTION_H
#define CASTOR_MOTION_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// SpringDamper.step: advances value/velocity in place (1/60 s substeps,
/// delta capped at 1 s). Returns 0 on success.
int32_t castor_motion_spring_step(float *value, float *velocity, float frequency, float damping_ratio,
                                  float target, float delta_time);
/// SpringDamper2.step: value_xy and velocity_xy each point to two floats.
int32_t castor_motion_spring2_step(float *value_xy, float *velocity_xy, float frequency, float damping_ratio,
                                   float target_x, float target_y, float delta_time);
/// One SwaySimulator channel step (delta capped at 0.5 s) with its clamps.
int32_t castor_motion_sway_step(float *position, float *velocity, float frequency, float damping_ratio,
                                float drive, float delta_time);

#ifdef __cplusplus
}
#endif

#endif
