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
int32_t castor_rig_guided_upsample(const float *source, uint32_t source_width, uint32_t source_height,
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
int32_t castor_rig_refine_mask(const float *mask, uint32_t mask_width, uint32_t mask_height,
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
int32_t castor_rig_fuse_masks(const float *vision, uint32_t vision_width, uint32_t vision_height,
                              const float *model, uint32_t model_width, uint32_t model_height,
                              const CastorFusionOptions *options, float *out_mask, size_t out_length,
                              float *out_agreement, uint8_t *out_found);
/// SubjectMaskFusion.modelOnly; `out_found` is 0 for nil.
int32_t castor_rig_model_only_mask(const float *model, uint32_t width, uint32_t height,
                                   const CastorFusionOptions *options, float *out_mask, size_t out_length,
                                   uint8_t *out_found);
/// 8-connected subject components: up to `capacity` entries of six values
/// (id, pixel count, min x, min y, max x, max y); `out_count` is the total.
int32_t castor_rig_subject_components(const float *mask, uint32_t width, uint32_t height,
                                      uint64_t *out_components, size_t capacity, size_t *out_count);
/// SubjectCandidates.mask(in:selecting:); `out_found` is 0 for nil.
int32_t castor_rig_select_subject(const float *mask, uint32_t width, uint32_t height, uint64_t candidate,
                                  float *out_mask, size_t out_length, uint8_t *out_found);
/// SubjectCandidates.extractionMask(_:supportedBy:).
int32_t castor_rig_supported_extraction_mask(const float *extraction, uint32_t extraction_width,
                                             uint32_t extraction_height, const float *selected,
                                             uint32_t selected_width, uint32_t selected_height,
                                             float *out_mask, size_t out_length);

/// Depth estimation: strategy 0 = row ellipse, 1 = face-aware ribbon.
/// `plan_rects`: head, left eye, right eye, mouth as x, y, width, height
/// (16 doubles; only for strategy 1). `rows` may be null. Writes mask-size depths.
int32_t castor_rig_estimate_depth(int32_t strategy, const float *mask, uint32_t width, uint32_t height,
                                  const float *rows, size_t row_count, float default_thickness,
                                  float boundary_ribbon_pixels, const double *plan_rects,
                                  const uint8_t *pixels, size_t pixel_length, uint32_t source_width,
                                  uint32_t source_height, float *out_depth, size_t out_length);
/// FaceAwareRibbonDepthEstimator.diagnostics: three values.
int32_t castor_rig_depth_diagnostics(const float *depth_values, uint32_t depth_width, uint32_t depth_height,
                                     const float *mask, uint32_t width, uint32_t height,
                                     const float *rows, size_t row_count, float default_thickness,
                                     float boundary_ribbon_pixels, uint8_t includes_fringe_relief,
                                     const double *plan_rects, const uint8_t *pixels, size_t pixel_length,
                                     uint32_t source_width, uint32_t source_height, float *out_values);

#ifdef __cplusplus
}
#endif

#endif
