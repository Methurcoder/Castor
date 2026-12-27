#ifndef CASTOR_RIG_H
#define CASTOR_RIG_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Diffusion inpainting (HoleFiller). `rgba` is premultiplied RGBA8,
/// width*height*4 bytes; the region bounds are inclusive and clamped to the
/// bitmap; `hole` holds one byte per region pixel, row-major, non-zero =
/// synthesize. Returns 0 on success (also when nothing could be filled).
int32_t castor_rig_fill_hole(uint8_t *rgba, size_t rgba_length, uint32_t width, uint32_t height,
                             uint32_t min_x, uint32_t min_y, uint32_t max_x, uint32_t max_y,
                             const uint8_t *hole, size_t hole_length,
                             uint32_t working_max_dimension, uint32_t iterations);

/// Border-colour flood fill (BorderBackgroundSubjectMaskProvider). Writes
/// width*height values; `out_found` is 0 when no background was found.
int32_t castor_rig_border_background_mask(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                          float *out_mask, size_t mask_length, uint8_t *out_found);
/// SubjectMaskResampling.guidedUpsampled; writes full_width*full_height values.
int32_t castor_rig_guided_upsample(const float *source, size_t source_length, uint32_t source_width, uint32_t source_height,
                                   const uint8_t *low_pixels, size_t low_length, uint32_t low_width, uint32_t low_height,
                                   const uint8_t *full_pixels, size_t full_length, uint32_t full_width, uint32_t full_height,
                                   float *out_mask, size_t mask_length);

typedef struct CastorRefineOptions {
    float band_fraction;
    float color_tolerance;
    float noise_scale;
    float minimum_color_tolerance;
    float edge_barrier;
    float minimum_region_edge_support;
    float pocket_color_share;
    float pocket_edge_support;
    float maximum_removed_fraction;
    float edge_alignment_slack;
} CastorRefineOptions;

/// SubjectMaskBoundaryRefinement.refine. Writes the resulting mask, four
/// stats (removed fraction, edge alignment before/after, tolerance) and the
/// accepted flag.
int32_t castor_rig_refine_mask(const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                               const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                               const CastorRefineOptions *options, float *out_mask, size_t out_length,
                               float *out_stats, uint8_t *out_accepted);

typedef struct CastorFusionOptions {
    float margin_fraction;
    float minimum_agreement;
    float probability_floor;
    float probability_ceiling;
    float maximum_addition_half_thickness;
} CastorFusionOptions;

/// SubjectMaskFusion.fuse; `out_found` is 0 for nil.
int32_t castor_rig_fuse_masks(const float *vision, size_t vision_length, uint32_t vision_width, uint32_t vision_height,
                              const float *model, size_t model_length, uint32_t model_width, uint32_t model_height,
                              const CastorFusionOptions *options, float *out_mask, size_t out_length,
                              float *out_agreement, uint8_t *out_found);
/// SubjectMaskFusion.modelOnly; `out_found` is 0 for nil.
int32_t castor_rig_model_only_mask(const float *model, size_t model_length, uint32_t width, uint32_t height,
                                   const CastorFusionOptions *options, float *out_mask, size_t out_length,
                                   uint8_t *out_found);
/// 8-connected subject components: up to `capacity` entries of six values
/// (id, pixel count, min x, min y, max x, max y); `out_count` is the total.
int32_t castor_rig_subject_components(const float *mask, size_t mask_length, uint32_t width, uint32_t height,
                                      uint64_t *out_components, size_t capacity, size_t *out_count);
/// SubjectCandidates.mask(in:selecting:); `out_found` is 0 for nil.
int32_t castor_rig_select_subject(const float *mask, size_t mask_length, uint32_t width, uint32_t height, uint64_t candidate,
                                  float *out_mask, size_t out_length, uint8_t *out_found);
/// SubjectCandidates.extractionMask(_:supportedBy:).
int32_t castor_rig_supported_extraction_mask(const float *extraction, size_t extraction_length,
                                             uint32_t extraction_width, uint32_t extraction_height,
                                             const float *selected, size_t selected_length,
                                             uint32_t selected_width, uint32_t selected_height,
                                             float *out_mask, size_t out_length);

/// Depth estimation: strategy 0 = row ellipse, 1 = face-aware ribbon.
/// `plan_rects`: head, left eye, right eye, mouth as x, y, width, height
/// (16 doubles; only for strategy 1). `rows` may be null. Writes mask-size depths.
int32_t castor_rig_estimate_depth(int32_t strategy, const float *mask, size_t mask_length, uint32_t width, uint32_t height,
                                  const float *rows, size_t row_count, float default_thickness,
                                  float boundary_ribbon_pixels, const double *plan_rects,
                                  const uint8_t *pixels, size_t pixel_length, uint32_t source_width,
                                  uint32_t source_height, float *out_depth, size_t out_length);
/// FaceAwareRibbonDepthEstimator.diagnostics: three values.
int32_t castor_rig_depth_diagnostics(const float *depth_values, size_t depth_length, uint32_t depth_width, uint32_t depth_height,
                                     const float *mask, size_t mask_length, uint32_t width, uint32_t height,
                                     const float *rows, size_t row_count, float default_thickness,
                                     float boundary_ribbon_pixels, uint8_t includes_fringe_relief,
                                     const double *plan_rects, const uint8_t *pixels, size_t pixel_length,
                                     uint32_t source_width, uint32_t source_height, float *out_values);

/// What LayerFactory reads from a PartPlan, plus the head disocclusion
/// envelope's distances. Rects are x, y, width, height; landmarks are x, y pairs.
typedef struct CastorLayerPlan {
    uint32_t image_width;
    uint32_t image_height;
    double subject[4];
    double head[4];
    double eye_left[4];
    double eye_right[4];
    double mouth[4];
    double collar_height;
    const double *eye_left_landmarks;
    size_t eye_left_landmark_count;
    const double *eye_right_landmarks;
    size_t eye_right_landmark_count;
    float horizontal_opaque_depth;
    float vertical_opaque_depth;
    float horizontal_extent;
    float vertical_extent;
    uint8_t eye_left_hidden;
    uint8_t eye_right_hidden;
} CastorLayerPlan;

/// Extracted layers: 0 body, 1 neck seam, 2 head, 3 left eye, 4 right eye,
/// 5 mouth, 6 mouth cavity, 7 left pupil white, 8 left pupil iris,
/// 9 right pupil white, 10 right pupil iris. Pupil layers are absent when no
/// split was made; layers 3 and 4 hold the pupil overlay when a split exists.
typedef struct CastorLayers CastorLayers;

/// LayerFactory.extract; `inpainted` may be null.
int32_t castor_rig_extract_layers(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                  const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                  const CastorLayerPlan *plan, uint8_t sharpen_mask_edges,
                                  const uint8_t *inpainted, size_t inpainted_length,
                                  uint32_t inpainted_width, uint32_t inpainted_height,
                                  CastorLayers **out_layers);
/// Layer 0...10: size, borrowed RGBA8 bytes (valid until
/// castor_rig_layers_destroy) and `out_present` (1 = layer exists, including a
/// zero-sized bitmap; 0 = missing pupil layer). Invalid indices return
/// CASTOR_INVALID_ARGUMENT without writing outputs. Missing layers write
/// present=0 and zero width/height/null pointer.
int32_t castor_rig_layers_get(const CastorLayers *layers, size_t index, uint32_t *out_width,
                              uint32_t *out_height, const uint8_t **out_pixels, uint8_t *out_present);
/// Pupil travel for side 0 (left) or 1 (right): `out_present` is 1 and
/// `out_travel` receives x, y source-pixel travel when the eye was split.
int32_t castor_rig_layers_pupil_travel(const CastorLayers *layers, uint8_t right,
                                       uint8_t *out_present, float *out_travel);
void castor_rig_layers_destroy(CastorLayers *layers);
/// LayerFactory.occlusionRepairMask; `out_found` is 0 for nil.
int32_t castor_rig_occlusion_repair_mask(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                         const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                         const CastorLayerPlan *plan, uint8_t sharpen_mask_edges,
                                         uint8_t *out_pixels, size_t out_length, uint8_t *out_found);

/// One part in draw order for the integrity measure. Vertex arrays are x, y
/// pairs; null evaluated/reference = absent; null planes = none.
typedef struct CastorIntegrityPart {
    const float *uvs;
    size_t uv_count;
    const uint32_t *indices;
    size_t index_count;
    float opacity;
    const float *evaluated;
    size_t evaluated_count;
    const float *reference;
    size_t reference_count;
    const float *alpha;
    uint32_t alpha_width;
    uint32_t alpha_height;
    const float *unknown;
    uint32_t unknown_width;
    uint32_t unknown_height;
} CastorIntegrityPart;

/// RigIntegrityMetrics.measure (2D). Writes the inversion count and three
/// areas (hole, ghost, unknown exposure).
int32_t castor_rig_integrity(const CastorIntegrityPart *parts, size_t part_count, int64_t image_width,
                             int64_t image_height, int64_t raster_resolution, int64_t *out_inversions,
                             float *out_areas);

/// PartPlanner.plan: layout rects (head, left eye, right eye, mouth; 16
/// doubles) and hidden-eye flags (bit 0 left, bit 1 right) in; subject, head,
/// left eye, right eye, mouth rects and collar height out (21 doubles), plus
/// the hidden-eye flags through `out_hidden`.
int32_t castor_rig_part_plan(const double *layout_rects, uint8_t layout_hidden,
                             const float *mask, size_t mask_length, uint32_t mask_width,
                             uint32_t mask_height, int64_t image_width, int64_t image_height,
                             double *out_values, size_t out_length, uint8_t *out_hidden);
/// LayerFactory.mouthWarpKeyforms offsets: 4 keys x vertex_count x (x, y).
int32_t castor_rig_mouth_warp_keyforms(const float *vertices, size_t vertex_count, float *out_offsets,
                                       size_t out_length);
/// LayerFactory.mouthCavityKeyforms offsets: 4 keys x vertex_count x (x, y).
int32_t castor_rig_mouth_cavity_keyforms(const float *vertices, size_t vertex_count, float *out_offsets,
                                         size_t out_length);
/// LayerFactory.mouthCavityRect: mouth rect (x, y, width, height) in, cavity
/// rect (x, y, width, height) out.
int32_t castor_rig_mouth_cavity_rect(const double *mouth_rect, double *out_rect);
/// BindingSynthesizer.makeDepthRig per-vertex depths.
int32_t castor_rig_sampled_depths(const float *vertices, size_t vertex_count, int64_t image_width,
                                  int64_t image_height, const float *depth, size_t depth_length,
                                  uint32_t depth_width, uint32_t depth_height, float scale, float cap,
                                  uint8_t has_cap, float *out_depths, size_t out_length);

/// AnimeFaceEstimator.estimateLayout at analysis resolution: head, left eye,
/// right eye, mouth rects (16 doubles) and confidence; `out_found` 0 = nil.
int32_t castor_rig_estimate_face(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                 const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                 double *out_rects, float *out_confidence, uint8_t *out_found);

/// QualityPairInspector's pixel pass: writes the 64-bin normalized straight-RGB
/// histogram and the count of mask values >= 0.5.
int32_t castor_rig_quality_metrics(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                   const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                   float *out_histogram, float *out_masked_count);

/// FaceLayoutReviewer.review: `rects` head, left eye, right eye, mouth (16
/// doubles, original pixels). `out_issues` bit i = FaceLayoutReviewIssue case i.
int32_t castor_rig_review_face_layout(const double *rects, float confidence,
                                      const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                      int64_t image_width, int64_t image_height,
                                      uint32_t *out_issues, float *out_confidence);

/// AnimeLandmarkLayout.layout for the chosen detection: `bbox` x1,y1,x2,y2 and
/// 28 (x, y, score) `points`. Writes 16 rect doubles, confidence, `out_found`
/// (0 = nil) and `out_hidden` (bit 0 left eye hidden, bit 1 right eye hidden).
/// Non-finite scores are rejected with an invalid-argument status.
int32_t castor_rig_landmark_layout(double width, double height, const double *bbox, const double *points,
                                   double *out_rects, float *out_confidence, uint8_t *out_found,
                                   uint8_t *out_hidden);

/// MascotFaceEstimator.layout: head, left eye, right eye, mouth rects (16
/// doubles, original pixels), confidence, two six-point lid landmark sets
/// (12 doubles each) and `out_found` (0 = nil). `has_scale_y` 0 uses scale_x
/// for both axes.
int32_t castor_rig_mascot_layout(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                 const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                 double scale_x, double scale_y, uint8_t has_scale_y, int64_t image_width,
                                 int64_t image_height, double *out_rects, float *out_confidence,
                                 double *out_left_landmarks, double *out_right_landmarks, uint8_t *out_found);



/// One integrity part for PoseSweepValidator.validate, in draw order.
/// `part_index` indexes the rig blob's parts; uvs are x, y pairs.
typedef struct CastorPoseSweepPart {
    uint32_t part_index;
    float opacity;
    const float *uvs;
    size_t uv_count;
    const uint32_t *indices;
    size_t index_count;
} CastorPoseSweepPart;

/// One coverage plane keyed by rig part index; kind 0 = alpha, 1 = unknown.
/// `length` must equal width * height.
typedef struct CastorPoseSweepPlane {
    uint32_t part_index;
    uint8_t kind;
    uint8_t pad[3];
    uint32_t width;
    uint32_t height;
    const float *values;
    size_t length;
} CastorPoseSweepPlane;

/// PoseSweepValidator.validate (whole loop). Writes accepted and safety
/// limits (4 floats each) and per-sample inversion / nonfinite counts, areas
/// (hole, ghost, unknown exposure; 3 floats per sample) and dispositions
/// (0 accepted, 1 requires review, 2 rejected) for yaw_count * pitch_count
/// samples.
int32_t castor_rig_pose_sweep(const uint8_t *rig_blob, size_t rig_blob_length,
                              int32_t angle_x_index, int32_t angle_y_index,
                              int64_t image_width, int64_t image_height,
                              const float *yaws, size_t yaw_count,
                              const float *pitches, size_t pitch_count,
                              int64_t maximum_mesh_inversion_count,
                              float maximum_hole_area, float maximum_ghost_area,
                              float maximum_unknown_exposure, int64_t raster_resolution,
                              const CastorPoseSweepPart *parts, size_t part_count,
                              const CastorPoseSweepPlane *planes, size_t plane_count,
                              float *out_accepted_limits, float *out_safety_limits,
                              int64_t *out_inversions, int64_t *out_nonfinite,
                              float *out_areas, uint8_t *out_dispositions);

/// FollowingHair parameter metadata. `params` order in
/// CastorFollowingHairInput is angleX, angleY, angleZ, touchSquash;
/// `index` is the rig parameter-table index or UINT32_MAX when absent.
typedef struct CastorFollowingHairParam {
    uint32_t index;
    float minimum;
    float maximum;
    float defaultValue;
    uint8_t hasDescriptor;
    uint8_t pad[3];
} CastorFollowingHairParam;

typedef struct CastorFollowingHairInput {
    uint32_t image_width;
    uint32_t image_height;
    int32_t neck_index;
    uint8_t has_side_hair;
    uint8_t has_head_layer;
    uint8_t has_body_layer;
    uint8_t pad[5];
    CastorFollowingHairParam params[4];
} CastorFollowingHairInput;

typedef struct CastorFollowingHair CastorFollowingHair;

/// FollowingHair.apply. `rig_blob` is the CRIG version-2 rig blob. Layer
/// buffers are optional per the input flags. A nil result is success with
/// changed = 0 (not a failure). Release with castor_rig_following_hair_destroy.
int32_t castor_rig_following_hair(const uint8_t *rig_blob, size_t rig_blob_length,
                                  const CastorFollowingHairInput *input,
                                  const uint8_t *head_pixels, size_t head_length,
                                  uint32_t head_width, uint32_t head_height,
                                  const uint8_t *body_pixels, size_t body_length,
                                  uint32_t body_width, uint32_t body_height,
                                  CastorFollowingHair **out_result);
int32_t castor_rig_following_hair_changed(const CastorFollowingHair *result);
int32_t castor_rig_following_hair_has_side(const CastorFollowingHair *result);
int32_t castor_rig_following_hair_side_rect(const CastorFollowingHair *result, double *out_rect);
int32_t castor_rig_following_hair_layer(const CastorFollowingHair *result, uint8_t which,
                                        uint32_t *out_width, uint32_t *out_height,
                                        const uint8_t **out_pixels, uint8_t *out_present);
int32_t castor_rig_following_hair_keyforms(const CastorFollowingHair *result, uint8_t role, uint8_t op,
                                           uint8_t *out_present, uint32_t *out_key_count,
                                           uint32_t *out_vertex_count, const float **out_values);
void castor_rig_following_hair_destroy(CastorFollowingHair *result);

/// MatteCleanup.apply: `head_rect` is head x, y, width, height (4 doubles).
/// Writes width*height*4 source bytes and the cleaned mask into `out_mask`
/// (capacity `out_mask_capacity`, dimensions reported through the out pointers;
/// the result is either the input mask or a source-sized plane).
int32_t castor_rig_matte_cleanup(const uint8_t *source, size_t source_length, uint32_t width, uint32_t height,
                                 const float *mask, size_t mask_length, uint32_t mask_width, uint32_t mask_height,
                                 const double *head_rect, uint8_t *out_pixels, size_t out_pixels_length,
                                 float *out_mask, size_t out_mask_capacity, uint32_t *out_mask_width,
                                 uint32_t *out_mask_height);

/// RigLayerBuilder.sourceBakingCleanedMask: bakes the sharpened mask into
/// premultiplied source pixels; writes width*height*4 bytes.
int32_t castor_rig_source_bake_cleaned_mask(const uint8_t *pixels, size_t pixel_length, uint32_t width,
                                            uint32_t height, const float *mask, size_t mask_length,
                                            uint32_t mask_width, uint32_t mask_height, uint8_t *out_pixels,
                                            size_t out_length);

/// Bitmap.downscaled's area average: `out_pixels` holds new_width*new_height*4.
int32_t castor_rig_area_downscale(const uint8_t *pixels, size_t pixel_length, uint32_t width, uint32_t height,
                                  uint32_t new_width, uint32_t new_height, uint8_t *out_pixels, size_t out_length);

#ifdef __cplusplus
}
#endif

#endif
