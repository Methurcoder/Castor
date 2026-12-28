#ifndef CASTOR_INFER_H
#define CASTOR_INFER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Shared size limits for the inference kernels (castor-infer). An image has
   sides of at most 65,535 and at most 2^28 pixels; a model input or output
   has at most 2^28 values. */
#define CASTOR_INFER_MAX_IMAGE_SIDE 65535u
#define CASTOR_INFER_MAX_IMAGE_PIXELS ((uint64_t)1 << 28)
#define CASTOR_INFER_MAX_MODEL_VALUES ((uint64_t)1 << 28)
#define CASTOR_INFER_MAX_PARTS 1024u
#define CASTOR_INFER_MAX_CANDIDATES ((uint64_t)1 << 20)
#define CASTOR_INFER_MAX_TILES ((uint64_t)1 << 18)

/* Success status returned by the face finish steps when detection completed
   with no face. It is not an error: the caller returns nil without falling
   back to Swift. */
#define CASTOR_INFER_FACE_NONE 4

/* One lent model-answer tensor for the face kernel: `values` points to
   `length` contiguous Float32 values with the given shape (rank 1..4, dims
   padded with zeros). The pointer is only read during the call it is passed
   to and is never retained. */
typedef struct CastorInferTensorView {
    const float *values;
    size_t length;
    uint32_t rank;
    uint32_t dim0;
    uint32_t dim1;
    uint32_t dim2;
    uint32_t dim3;
} CastorInferTensorView;

/* Reusable per-picture state for the inference kernels. One handle walks the
   model hand-off: Rust asks for a named/shaped model input, Swift allocates
   and runs the model, and Swift lends the answer back for the rest of the
   call. A panic poisons the handle; only destroy still works. */
typedef struct CastorInferWork CastorInferWork;

/// Checks an image size against the shared limits (sides <= 65,535 and at
/// most 2^28 pixels). On success writes `width * height` to `out_pixels` when
/// it is non-null and returns 0. On failure returns 1 (invalid argument)
/// without touching `out_pixels`.
int32_t castor_infer_check_image(uint32_t width, uint32_t height, uint64_t *out_pixels);

/// Creates an empty work handle in `out_work`. Returns 0 on success.
int32_t castor_infer_work_create(CastorInferWork **out_work);

/// Frees a work handle, including a poisoned one.
void castor_infer_work_destroy(CastorInferWork *work);

/// Static NUL-terminated model, input and output names for the active model
/// request, or NULL when no request is pending (or the handle is poisoned).
/// `request_output` returns the first requested output name; use
/// `request_output_count` and `request_output_at` for multi-output requests.
/// The returned strings are owned by the library and must not be freed.
const char *castor_infer_work_request_model(const CastorInferWork *work);
const char *castor_infer_work_request_input(const CastorInferWork *work);
const char *castor_infer_work_request_output(const CastorInferWork *work);

/// Number of output names in the active model request (0 when none).
uint32_t castor_infer_work_request_output_count(const CastorInferWork *work);

/// Static NUL-terminated output name at `index` for the active model request,
/// or NULL when out of range or no request is pending.
const char *castor_infer_work_request_output_at(const CastorInferWork *work, uint32_t index);

/// Writes the active request's input shape (up to `capacity` dimensions) to
/// `out_dims` and its rank to `out_rank`. Returns 0 on success; on failure the
/// outputs are untouched.
int32_t castor_infer_work_request_shape(const CastorInferWork *work, uint32_t *out_dims,
                                        uint32_t capacity, uint32_t *out_rank);

/// `AnimeSegmentationPipeline.downsample`: resamples RGBA8 bytes (area
/// average when shrinking on both axes, bilinear otherwise) with `double`
/// accumulation. `out_rgba` receives the first `to_width * to_height * 4`
/// bytes. Returns 0 on success and 1 (invalid argument) on bad sizes, lengths
/// or limits, without touching `out_rgba`.
int32_t castor_infer_segmentation_downsample(const uint8_t *rgba, size_t rgba_length,
                                             uint32_t width, uint32_t height,
                                             uint32_t to_width, uint32_t to_height,
                                             uint8_t *out_rgba, size_t out_rgba_length);

/// Starts the `probability` pipeline after validating the letterbox crop
/// against the 1024 x 1024 network input and the source image size. On
/// success the work handle holds a model request (model `AnimeSegmentation`,
/// input `image` shape `[1, 3, 1024, 1024]`, output `probability`). Returns 0
/// on success, 1 on invalid arguments, 2 in the wrong state.
int32_t castor_infer_segmentation_begin(CastorInferWork *work, int64_t box_top, int64_t box_left,
                                        int64_t box_width, int64_t box_height,
                                        uint32_t source_width, uint32_t source_height);

/// Writes the model input directly into caller storage from letterboxed RGBA8
/// pixels (`box.width * box.height * 4` bytes). Returns 0 on success, 1 on
/// invalid arguments, 2 in the wrong state, without touching `out_values` on
/// failure.
int32_t castor_infer_segmentation_write_input(CastorInferWork *work,
                                              const uint8_t *letterboxed,
                                              size_t letterboxed_length, float *out_values,
                                              size_t out_values_length);

/// Validates and consumes the model's `probability` answer (`1024 * 1024`
/// finite floats) and writes the source-size probability to `out_values`.
/// Returns 0 on success, 1 on a wrong length, a non-finite answer or invalid
/// arguments (without touching `out_values`), and 2 in the wrong state.
int32_t castor_infer_segmentation_finish(CastorInferWork *work, const float *answer,
                                         size_t answer_length, float *out_values,
                                         size_t out_values_length);

/// `AnimeFacePipeline.detect`: starts the three-model face pipeline for an
/// RGB8 image of `width` x `height`. On success the handle holds the
/// `AnimeFaceFeatures` request (input `image`, 14 outputs p2..p5,
/// rpn_score0..4 and rpn_delta0..4, shape `[1, 3, padH, padW]`). Returns 0 on
/// success, 1 on invalid arguments or limits, 2 in the wrong state.
int32_t castor_infer_face_begin(CastorInferWork *work, uint32_t width, uint32_t height);

/// Writes the features model input directly into caller storage from RGB8
/// pixels (`width * height * 3` bytes): keep-ratio resize, normalize and
/// zero-pad to stride 32. Returns 0 on success, 1 on bad sizes, lengths or
/// limits, 2 in the wrong state, without touching `out_values` on failure.
int32_t castor_infer_face_write_features_input(CastorInferWork *work, const uint8_t *rgb,
                                               size_t rgb_length, float *out_values,
                                               size_t out_values_length);

/// Consumes the lent `AnimeFaceFeatures` answer (14 tensors in request order),
/// validates every shape and finite value, computes RPN proposals and batched
/// NMS, and either asks for `AnimeFaceBoxHead` next (returns 0) or finishes
/// with no face (returns `CASTOR_INFER_FACE_NONE`, without running the box
/// head or landmark model). Returns 1 on a wrong shape/length, non-finite
/// answer or invalid arguments, 2 in the wrong state. The tensors are only
/// read during this call.
int32_t castor_infer_face_features_finish(CastorInferWork *work,
                                          const CastorInferTensorView *tensors,
                                          size_t count);

/// Writes the `[N, 256, 7, 7]` box-head input by RoIAlign over the lent
/// P2..P5 feature maps (4 tensors in request order) in the same call, so the
/// feature maps are never retained. Returns 0 on success, 1 on bad shapes,
/// lengths, non-finite values or limits, 2 in the wrong state, without
/// touching `out_values` on failure.
int32_t castor_infer_face_write_box_input(CastorInferWork *work,
                                          const CastorInferTensorView *tensors, size_t count,
                                          float *out_values, size_t out_values_length);

/// Consumes the lent `AnimeFaceBoxHead` answer (`class_logits` then
/// `box_deltas`), validates shapes and finite values, decodes boxes, applies
/// the score threshold and multiclass NMS, and prepares the 1.1-scaled
/// landmark box. Returns 0 to ask for `AnimeFaceLandmarks` next, or
/// `CASTOR_INFER_FACE_NONE` when no candidate box remains (without running
/// landmarks). Returns 1 on a wrong shape/length, non-finite answer or
/// invalid arguments, 2 in the wrong state.
int32_t castor_infer_face_box_finish(CastorInferWork *work,
                                     const CastorInferTensorView *tensors, size_t count);

/// Writes the normalized `[1, 3, 256, 256]` landmark crop directly into
/// caller storage from the RGB8 source image. Returns 0 on success, 1 on bad
/// sizes, lengths, limits or non-finite crop values, 2 in the wrong state,
/// without touching `out_values` on failure.
int32_t castor_infer_face_write_landmark_input(CastorInferWork *work, const uint8_t *rgb,
                                               size_t rgb_length, float *out_values,
                                               size_t out_values_length);

/// Consumes the lent `AnimeFaceLandmarks` answer (`heatmaps`, shape
/// `[1, 28, 64, 64]`), validates shape and finite values, decodes the 28
/// heatmaps with DARK refinement and writes 89 floats into `out_values`: box
/// x1, y1, x2, y2, detection score, then 28 `(x, y, score)` landmark triples
/// (`out_values_length` must be 89). Returns 0 on success, 1 on a wrong
/// shape/length, non-finite answer or invalid arguments (without touching
/// `out_values`), and 2 in the wrong state.
int32_t castor_infer_face_landmark_finish(CastorInferWork *work,
                                          const CastorInferTensorView *tensors, size_t count,
                                          float *out_values, size_t out_values_length);

#ifdef __cplusplus
}
#endif

#endif
