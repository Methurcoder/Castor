#ifndef CASTOR_MOTION_H
#define CASTOR_MOTION_H

#include <stddef.h>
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

/// MotionController (all layers) running in Rust.
typedef struct CastorMotionController CastorMotionController;

typedef struct CastorMotionSwayChannel {
    uint32_t output;          /* parameter-table index */
    float frequency;
    float damping_ratio;
    float head_drive;
    float breeze;
} CastorMotionSwayChannel;

typedef struct CastorMotionConfiguration {
    uint64_t seed;
    double sneeze_interval;
    float hesitation;
    float responsiveness;
    float idle_amplitude;
    float blink_rate;
    float fidget_rate;
    float shyness;
    float expressiveness;
    uint8_t micro_actions_enabled;
    float head_turn_gain;
} CastorMotionConfiguration;

typedef struct CastorMotionInputs {
    uint8_t has_pointer;
    float pointer_x;
    float pointer_y;
    uint8_t is_speaking;
    uint8_t has_lip_sync;
    float lip_open;
    float lip_form;
    float lip_smoothing;
    uint8_t has_petting;
    float petting_x;
    float petting_y;
    float petting_velocity_x;
    float petting_velocity_y;
    float energy;
    uint8_t has_head_pitch;
    float head_pitch;
    uint8_t has_face_tracking;
    float face_yaw;
    float face_pitch;
    float face_roll;
    float face_left_eye;
    float face_right_eye;
    float face_mouth;
    float face_confidence;
    float face_tracking_blend;
    int32_t behavior;          /* 0 idle, 1 listening, 2 thinking, 3 speaking, 4 surprised */
    uint8_t has_hesitation;
    float hesitation;
    uint8_t has_listener_voice_level;
    float listener_voice_level;
    uint8_t has_tug;
    uint32_t tug_grab;         /* parameter-table indices */
    uint32_t tug_grab_y;
    uint32_t tug_pull;
    uint32_t tug_pull_x;
    uint32_t tug_pull_y;
    float tug_grab_value_x;
    float tug_grab_value_y;
    float tug_offset_x;
    float tug_offset_y;
} CastorMotionInputs;

/// `names`: parameter_count NUL-terminated ids back to back; the table must
/// contain every standard parameter. Descriptor arrays are per entry.
int32_t castor_motion_controller_create(const uint8_t *names, size_t names_length, size_t parameter_count,
                                        const uint8_t *has_descriptor, const float *minimums,
                                        const float *maximums, const float *defaults,
                                        const CastorMotionConfiguration *configuration,
                                        const CastorMotionSwayChannel *sway_channels, size_t sway_channel_count,
                                        CastorMotionController **out_controller);
void castor_motion_controller_destroy(CastorMotionController *controller);
/// Appends an unregistered parameter-table entry and returns its index.
int32_t castor_motion_controller_add_parameter(CastorMotionController *controller, size_t *out_index);
/// One frame: a value and a presence flag per parameter-table entry.
int32_t castor_motion_controller_update(CastorMotionController *controller, double time,
                                        const CastorMotionInputs *inputs,
                                        float *out_values, uint8_t *out_present, size_t count);
void castor_motion_controller_request_sneeze(CastorMotionController *controller);
/// 0 glance, 1 weight shift, 2 sigh, 3 yawn, 4 doze.
void castor_motion_controller_request_micro_action(CastorMotionController *controller, int32_t kind);
int64_t castor_motion_controller_nod_count(const CastorMotionController *controller);
int32_t castor_motion_controller_applied_behavior(const CastorMotionController *controller);
size_t castor_motion_controller_history_count(const CastorMotionController *controller);
int32_t castor_motion_controller_history_entry(const CastorMotionController *controller, size_t index,
                                               int32_t *out_kind, double *out_start);

/// LipSyncAnalyzer.analyze (portable DFT); `window` holds 1024 samples.
int32_t castor_lipsync_analyze(const float *window, size_t window_length, double sample_rate,
                               float *out_open, float *out_form);
/// Frames castor_lipsync_timeline writes for these samples.
size_t castor_lipsync_timeline_frame_count(size_t sample_count, double sample_rate, double frame_rate);
/// LipSyncTimeline.analyze: open and form per frame.
int32_t castor_lipsync_timeline(const float *samples, size_t sample_count, double sample_rate, double frame_rate,
                                float *out_open, float *out_form, size_t frame_capacity);

#ifdef __cplusplus
}
#endif

#endif
