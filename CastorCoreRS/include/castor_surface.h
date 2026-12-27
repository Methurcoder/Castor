#ifndef CASTOR_SURFACE_H
#define CASTOR_SURFACE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Surface grip, patch and motion calculations (ArilsPlayer's SurfaceGrip,
/// SurfacePatch, SurfacePose, SurfaceInteraction) and ClothGrip.grab.
/// Status codes are the CASTOR_* values (0 = success). Outputs are written
/// only on success.
typedef struct CastorSurfaceRig CastorSurfaceRig;

/// A hit grip. `response`: 0 head, 1 support, 2 fabric, 3 hair, 4 limbLeft,
/// 5 limbRight. `part_index` is an index into the rig blob's parts; `found`
/// is 0 when the hit returns nil.
typedef struct CastorSurfaceGrip {
    int32_t found;
    int32_t part_index;
    int32_t response;
    uint8_t separated;
    uint8_t uses_patch;
    uint16_t reserved;
    float start_x;
    float start_y;
    float edge;
    float radius;
    int32_t triangle[3];
    float weights[3];
} CastorSurfaceGrip;

typedef struct CastorSurfacePose {
    CastorSurfaceGrip grip;
    float translation_x;
    float translation_y;
    float depth;
    float drape_x;
    float drape_y;
} CastorSurfacePose;

/// Value state of `SurfaceInteraction`; initialize with
/// castor_surface_interaction_init before first use.
typedef struct CastorSurfaceInteractionState {
    CastorSurfaceGrip grip;
    uint8_t has_grip;
    uint8_t has_held;
    uint8_t has_time;
    uint8_t reserved;
    float hand_x;
    float hand_y;
    float pin_value_x;
    float pin_value_y;
    float pin_velocity_x;
    float pin_velocity_y;
    float pin_frequency;
    float pin_damping_ratio;
    float lift_value;
    float lift_velocity;
    float lift_frequency;
    float lift_damping_ratio;
    float skirt_value_x;
    float skirt_value_y;
    float skirt_velocity_x;
    float skirt_velocity_y;
    float skirt_frequency;
    float skirt_damping_ratio;
    double time;
} CastorSurfaceInteractionState;

/// Result of one SurfaceInteraction.update call. `action`: 0 keep the
/// current pose, 1 set it from the floats, 2 clear it. `grip_cleared` is 1
/// when the interaction dropped its stored grip.
typedef struct CastorSurfacePoseResult {
    int32_t action;
    int32_t grip_cleared;
    float translation_x;
    float translation_y;
    float depth;
    float drape_x;
    float drape_y;
} CastorSurfacePoseResult;

/// Rust-owned output of castor_surface_patch_deform; release it with
/// castor_surface_patch_mesh_free. `present` is 0 for a nil patch result.
typedef struct CastorSurfacePatchMesh {
    uint8_t present;
    uint8_t reserved[7];
    float *positions;
    size_t position_count;
    size_t position_capacity;
    float *uvs;
    size_t uv_count;
    size_t uv_capacity;
    uint32_t *indices;
    size_t index_count;
    size_t index_capacity;
    float *light;
    size_t light_count;
    size_t light_capacity;
} CastorSurfacePatchMesh;

/// Result of ClothGrip.grab. Parameter fields index the rig's parameter
/// table; `found` is 0 when no piece is held.
typedef struct CastorClothGrip {
    int32_t found;
    int32_t part_index;
    int32_t grab;
    int32_t grab_y;
    int32_t pull;
    int32_t pull_x;
    int32_t pull_y;
    float grab_value_x;
    float grab_value_y;
    float start_x;
    float start_y;
    float reach_x;
    float reach_y;
} CastorClothGrip;

/// Texture alpha at normalized UVs; returns 0 for unknown parts.
typedef float (*CastorSurfaceAlphaFn)(void *context, const uint8_t *part_id, size_t part_id_len,
                                      float u, float v);

/// Whether the part's own picture shows at the point (1 = true).
typedef uint8_t (*CastorSurfaceCoversFn)(void *context, size_t part_index, float x, float y);

int32_t castor_surface_rig_create(const uint8_t *blob, size_t blob_length,
                                  CastorSurfaceRig **out_rig);
void castor_surface_rig_destroy(CastorSurfaceRig *rig);

/// SurfaceGrip.hit. `vertex_ids`/`vertex_offsets`/`vertex_counts` describe
/// the caller's [String: [SIMD3<Float>]] dictionary flattened into one
/// `vertices_xyz` array; `parameter_values`/`parameter_present` hold one
/// entry per rig parameter. `pose` may be NULL; `pose_part_id` is the pose
/// grip's part id. `out_grip.part_index` indexes the rig's parts.
int32_t castor_surface_grip_hit(
    const CastorSurfaceRig *rig,
    const uint8_t *vertex_ids, size_t vertex_ids_length,
    const size_t *vertex_id_offsets, const size_t *vertex_id_lengths,
    const size_t *vertex_offsets, const size_t *vertex_counts,
    size_t vertex_part_count,
    const float *vertices_xyz, size_t vertices_xyz_length,
    const float *parameter_values, const uint8_t *parameter_present,
    size_t parameter_count,
    const CastorSurfacePose *pose, const uint8_t *pose_part_id, size_t pose_part_id_len,
    float point_x, float point_y,
    CastorSurfaceAlphaFn alpha, void *alpha_context,
    CastorSurfaceGrip *out_grip);

/// SurfacePatch.init validation and anchor center. `out_valid` is 1 with the
/// center written when Swift's initializer guard succeeds, 0 when it returns
/// nil (not an error).
int32_t castor_surface_patch_anchor(
    const CastorSurfacePose *pose,
    const uint8_t *pose_part_id, size_t pose_part_id_len,
    const float *vertices_xyz, size_t vertices_xyz_length,
    float image_size_x, float image_size_y,
    int32_t *out_valid, float *out_center_x, float *out_center_y);

/// SurfacePatch.deform. `vertices_xyz` holds 3 floats per vertex,
/// `uvs_xy` holds 2 per uv.
int32_t castor_surface_patch_deform(
    const CastorSurfacePose *pose,
    const uint8_t *pose_part_id, size_t pose_part_id_len,
    float center_x, float center_y, float radius,
    float image_size_x, float image_size_y,
    const uint8_t *part_id, size_t part_id_len,
    const float *vertices_xyz, size_t vertices_xyz_length,
    const float *uvs_xy, size_t uvs_xy_length,
    const uint32_t *indices, size_t index_count,
    CastorSurfacePatchMesh *out_mesh);
void castor_surface_patch_mesh_free(CastorSurfacePatchMesh *mesh);

/// SurfacePatch.unproject.
int32_t castor_surface_patch_unproject(
    const CastorSurfacePose *pose,
    const uint8_t *pose_part_id, size_t pose_part_id_len,
    float center_x, float center_y, float radius,
    float image_size_x, float image_size_y,
    float point_x, float point_y,
    float *out_x, float *out_y);

int32_t castor_surface_interaction_init(CastorSurfaceInteractionState *state);
/// Starts a new gesture; `contact` may be NULL (same as begin(nil)).
int32_t castor_surface_interaction_begin(CastorSurfaceInteractionState *state,
                                         const CastorSurfaceGrip *contact);
int32_t castor_surface_interaction_move(CastorSurfaceInteractionState *state,
                                        float point_x, float point_y);
int32_t castor_surface_interaction_end(CastorSurfaceInteractionState *state);
int32_t castor_surface_interaction_update(CastorSurfaceInteractionState *state,
                                          double now,
                                          CastorSurfacePoseResult *out_result);

/// SurfacePose.applyPosture on the nine standard slots, in this order:
/// angleX, angleY, angleZ, bodyAngleX, bodyAngleZ, bodyY, shoulderY,
/// armLeftAngle, armRightAngle. `present[i] != 0` means values[i] is set.
int32_t castor_surface_apply_posture(
    const CastorSurfaceGrip *grip,
    const uint8_t *part_id, size_t part_id_len,
    float translation_x, float translation_y,
    float *values, uint8_t *present, size_t count);

/// ClothGrip.grab; `covers` receives the part index into the rig's parts.
int32_t castor_surface_cloth_grip_grab(
    const CastorSurfaceRig *rig,
    float point_x, float point_y,
    CastorSurfaceCoversFn covers, void *covers_context,
    CastorClothGrip *out_grip);

#ifdef __cplusplus
}
#endif

#endif
