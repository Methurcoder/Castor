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
/// The returned strings are owned by the library and must not be freed.
const char *castor_infer_work_request_model(const CastorInferWork *work);
const char *castor_infer_work_request_input(const CastorInferWork *work);
const char *castor_infer_work_request_output(const CastorInferWork *work);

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

#ifdef __cplusplus
}
#endif

#endif
