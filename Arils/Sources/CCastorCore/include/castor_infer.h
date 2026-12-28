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
#define CASTOR_INFER_MAX_PARALLAX_POINTS ((uint64_t)1 << 20)

/* Success status returned by the face finish steps when detection completed
   with no face. It is not an error: the caller returns nil without falling
   back to Swift. */
#define CASTOR_INFER_FACE_NONE 4

/* Success status returned by `castor_infer_part_decompose_begin` when the
   picture has no pixel with alpha > 0. It matches Swift's
   `PartDecompositionError.emptyImage` and is not a Rust failure. */
#define CASTOR_INFER_PART_EMPTY 5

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

/* One student model description (`PartModelDescription.Student`). Strings
   are NUL-terminated UTF-8 owned by the caller for the duration of
   `castor_infer_part_decompose_begin`; `onnx` may be NULL. `tags` points to
   `tags_length` bytes holding `tag_count` NUL-terminated UTF-8 names. */
typedef struct CastorInferStudentDescription {
    const char *model;
    const char *onnx;
    const char *input;
    const char *output;
    const uint8_t *tags;
    size_t tags_length;
    uint32_t height;
    uint32_t width;
    uint32_t tag_count;
    uint32_t has_crop_threshold;
    float crop_threshold;
} CastorInferStudentDescription;

/* One refiner description (`PartModelDescription.Refiner`). */
typedef struct CastorInferRefinerDescription {
    const char *model;
    const char *onnx;
    const char *input;
    const char *output;
    uint32_t tile;
    uint32_t overlap;
    float factor;
    float cull;
} CastorInferRefinerDescription;

/* `PartModelDescription` (`parts.json`) as passed to the part decomposer.
   `precision` and `onnx` may be NULL. `draw_order` points to
   `draw_order_length` bytes holding `draw_order_count` NUL-terminated UTF-8
   part names. */
typedef struct CastorInferPartDescription {
    int64_t format;
    const char *name;
    const char *version;
    const char *precision;
    CastorInferStudentDescription body;
    CastorInferStudentDescription head;
    CastorInferRefinerDescription refiner;
    const uint8_t *draw_order;
    size_t draw_order_length;
    uint32_t canvas_long_side;
    uint32_t canvas_multiple;
    uint32_t draw_order_count;
} CastorInferPartDescription;

/* Canvas mapping of a finished decomposition (`PartCanvasMapping`). */
typedef struct CastorInferPartMapping {
    int64_t source_width;
    int64_t source_height;
    int64_t crop_x;
    int64_t crop_y;
    int64_t pad_x;
    int64_t pad_y;
    int64_t padded_width;
    int64_t padded_height;
    int64_t canvas_width;
    int64_t canvas_height;
} CastorInferPartMapping;

/* Metadata of a finished decomposition. `head_box` is valid when
   `has_head_box` is 1; the depth frame and `has_depth_input` are valid when
   `has_depth_input` is 1. */
typedef struct CastorInferPartInfo {
    uint32_t canvas_width;
    uint32_t canvas_height;
    uint32_t part_count;
    uint32_t has_head_box;
    int64_t head_box[4];
    CastorInferPartMapping mapping;
    uint32_t refiner_tiles;
    uint32_t has_depth_input;
    uint32_t depth_frame_width;
    uint32_t depth_frame_height;
    int64_t depth_offset_x;
    int64_t depth_offset_y;
    uint32_t depth_fitted_width;
    uint32_t depth_fitted_height;
    uint32_t depth_canvas_width;
    uint32_t depth_canvas_height;
} CastorInferPartInfo;

/* `PartDepthDescription` (`depth.json`) as passed to `PartDepthModel.estimate`.
   `onnx` may be NULL. `input_tags` and `depth_tags` point to NUL-terminated
   UTF-8 buffers holding `input_tag_count` / `depth_tag_count` part names.
   `fallback` points to `fallback_length` (== `depth_tag_count`) per-depth-tag
   fixed depths resolved by Swift (`fixed` entry, then `FixedPartDepth.defaults`,
   then `unknownDepth`). */
typedef struct CastorInferDepthDescription {
    int64_t format;
    const char *model;
    const char *onnx;
    const char *input;
    const char *output;
    uint32_t height;
    uint32_t width;
    const uint8_t *input_tags;
    size_t input_tags_length;
    uint32_t input_tag_count;
    const uint8_t *depth_tags;
    size_t depth_tags_length;
    uint32_t depth_tag_count;
    const float *fallback;
    size_t fallback_length;
} CastorInferDepthDescription;

/* Borrowed inputs for building `PartParallax` canvas planes once. `tags` and
   `draw_order` are NUL-separated UTF-8 names. `layers` points to `layer_count`
   (== `tag_count`) straight RGBA8 canvas layers of `width * height * 4` bytes
   in tag order; the pointers are only read during `castor_infer_part_parallax_begin`. */
typedef struct CastorInferParallaxParts {
    uint32_t width;
    uint32_t height;
    CastorInferPartMapping mapping;
    const uint8_t *tags;
    size_t tags_length;
    uint32_t tag_count;
    const uint8_t *const *layers;
    const size_t *layer_lengths;
    size_t layer_count;
    const uint8_t *draw_order;
    size_t draw_order_length;
    uint32_t draw_order_count;
} CastorInferParallaxParts;

/* Depth model frame of `PartDepthMap.frame`. */
typedef struct CastorInferParallaxFrame {
    uint32_t width;
    uint32_t height;
    int64_t offset_x;
    int64_t offset_y;
    uint32_t fitted_width;
    uint32_t fitted_height;
    uint32_t canvas_width;
    uint32_t canvas_height;
} CastorInferParallaxFrame;

/* `PartDepthMap` as read by `CanvasPlanes`: `tags` is NUL-separated, `means`
   has one resolved mean per tag, and when `has_planes` is nonzero `has_frame`
   must be nonzero and `planes` holds `plane_count` (== `tag_count`) planes of
   `frame.width * frame.height` finite floats. */
typedef struct CastorInferParallaxDepth {
    const uint8_t *tags;
    size_t tags_length;
    uint32_t tag_count;
    const float *means;
    size_t means_length;
    uint32_t has_frame;
    uint32_t has_planes;
    CastorInferParallaxFrame frame;
    const float *const *planes;
    const size_t *plane_lengths;
    size_t plane_count;
} CastorInferParallaxDepth;

typedef struct CastorInferRect {
    double x;
    double y;
    double width;
    double height;
} CastorInferRect;

/* `HeadRegionProfile(plan:)` inputs for the body layer's ownership weight.
   The Rust side builds the shared castor-rig `HeadProfile` from them. */
typedef struct CastorInferParallaxOwnership {
    uint32_t has_ownership;
    CastorInferRect head;
    CastorInferRect eye_left;
    CastorInferRect eye_right;
    CastorInferRect mouth;
} CastorInferParallaxOwnership;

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

/// Number of tensors in the active model request: 1 for the single-tensor
/// requests and the number of tiles for a refiner batch request; 0 when no
/// request is pending. Each batched tensor has the request's input shape.
uint32_t castor_infer_work_request_batch_count(const CastorInferWork *work);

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

/// `PartDecomposer.decompose`: starts the part decomposition for RGBA8 pixels
/// (`width * height * 4` bytes), validating the description and canvas sizes.
/// `keeps_depth_input` nonzero keeps the depth model's input; `refiner_batch`
/// is the maximum number of tiles per refiner call (0 is treated as 1). On
/// success the handle holds the body student request. Returns 0 on success,
/// 1 on invalid arguments/limits, 2 in the wrong state, 3 on allocation
/// failure, and `CASTOR_INFER_PART_EMPTY` when no pixel has alpha > 0 (Swift's
/// `emptyImage`, not a Rust failure).
int32_t castor_infer_part_decompose_begin(CastorInferWork *work,
                                          const CastorInferPartDescription *description,
                                          const uint8_t *rgba, size_t rgba_length,
                                          uint32_t width, uint32_t height,
                                          uint8_t keeps_depth_input, uint32_t refiner_batch);

/// Writes the `[1, 4, bodyH, bodyW]` body student input directly into
/// `out_values` from the letterboxed canvas. Returns 0 on success, 1 on a
/// wrong length or invalid arguments, 2 in the wrong state.
int32_t castor_infer_part_decompose_write_body_input(CastorInferWork *work, float *out_values,
                                                     size_t out_values_length);

/// Consumes the lent body student answer (`4 * bodyTags * bodyH * bodyW`
/// finite floats; non-finite values or wrong lengths are rejected without
/// changing the result). Finds the head, prepares head or refiner work and
/// exposes the next request. Returns 0 on success, 1 on invalid answer or
/// limits, 2 in the wrong state.
int32_t castor_infer_part_decompose_body_finish(CastorInferWork *work, const float *answer,
                                                size_t answer_length);

/// Writes the `[1, 4, headH, headW]` head student input directly into
/// `out_values` (head crop, premultiplied Lanczos resize, straight, planar).
/// Returns 0 on success, 1 on bad lengths/limits, 2 in the wrong state.
int32_t castor_infer_part_decompose_write_head_input(CastorInferWork *work, float *out_values,
                                                     size_t out_values_length);

/// Consumes the lent head student answer (`4 * headTags * headH * headW`
/// finite floats) and prepares the refiner requests. Returns 0 on success,
/// 1 on invalid answer or limits, 2 in the wrong state.
int32_t castor_infer_part_decompose_head_finish(CastorInferWork *work, const float *answer,
                                                size_t answer_length);

/// Writes item `item` (0-based, in order) of the pending refiner batch input
/// (`[1, 12, tile, tile]` floats) directly into `out_values`. A request's
/// batch size is `castor_infer_work_request_batch_count`. Returns 0 on
/// success, 1 on bad item/length/arguments, 2 in the wrong state.
int32_t castor_infer_part_decompose_write_refiner_input(CastorInferWork *work, uint32_t item,
                                                        float *out_values,
                                                        size_t out_values_length);

/// Consumes the lent refiner batch answers. `answers[i]` points to `lengths[i]`
/// finite floats, each expected to be `4 * tile * tile` values (shape
/// `[1, 4, tile, tile]`); `count` may be smaller than the requested batch
/// size (matching Swift's `zip`) but not larger. Non-finite values or wrong
/// lengths are rejected before any tile is accumulated. Advances to the next
/// batch request or finishes the part. Returns 0 on success, 1 on invalid
/// answers/limits, 2 in the wrong state.
int32_t castor_infer_part_decompose_refiner_finish(CastorInferWork *work,
                                                   const float *const *answers,
                                                   const size_t *lengths, size_t count);

/// Writes the finished decomposition metadata (canvas size, part count,
/// head box, mapping, refiner tiles and depth frame) to `out_info`. Returns 0
/// on success, 1 on invalid arguments, 2 while the decomposition is unfinished.
int32_t castor_infer_part_decompose_info(const CastorInferWork *work,
                                         CastorInferPartInfo *out_info);

/// Copies layer `index` (straight RGBA8, `canvas_width * canvas_height * 4`
/// bytes) into `out_bytes` and releases Rust's buffer for that layer. Layers
/// are in `PartDecomposer.tags` order. Returns 0 on success, 1 on bad
/// index/length/arguments, 2 in the wrong state.
int32_t castor_infer_part_decompose_take_layer(CastorInferWork *work, uint32_t index,
                                               uint8_t *out_bytes, size_t out_bytes_length);

/// Copies the straight RGBA8 canvas into `out_bytes` and releases Rust's
/// canvas buffer. Returns 0 on success, 1 on bad length/arguments, 2 in the
/// wrong state.
int32_t castor_infer_part_decompose_take_canvas(CastorInferWork *work, uint8_t *out_bytes,
                                                size_t out_bytes_length);

/// Copies the depth model picture (`[1, 4, bodyH, bodyW]` floats) into
/// `out_values` and releases Rust's copy. Returns 0 on success, 1 on bad
/// length/arguments, 2 when depth input was not kept or the state is wrong.
int32_t castor_infer_part_decompose_take_depth_picture(CastorInferWork *work, float *out_values,
                                                       size_t out_values_length);

/// Copies depth alpha `index` (`bodyH * bodyW` bytes, zero when the head was
/// not found) into `out_bytes` and releases Rust's copy. Returns 0 on success,
/// 1 on bad index/length/arguments, 2 when depth input was not kept or the
/// state is wrong.
int32_t castor_infer_part_decompose_take_depth_alpha(CastorInferWork *work, uint32_t index,
                                                     uint8_t *out_bytes,
                                                     size_t out_bytes_length);

/// `PartDecomposer.straightRGBA`: writes straight RGBA of a premultiplied
/// bitmap (`source_length` and `out_rgba_length` must both be
/// `width * height * 4`) into caller storage. `subject_mask` may be NULL; when
/// non-null and `mask_width * mask_height` matches the source, its values
/// multiply alpha (clamped to 0...1), while a mask of another size is ignored
/// as in Swift. Non-finite mask values, bad sizes or lengths return 1 without
/// touching `out_rgba`; allocation failures return 3.
int32_t castor_infer_part_repair_straight(const uint8_t *source, size_t source_length,
                                          uint32_t width, uint32_t height,
                                          const float *subject_mask, size_t subject_mask_length,
                                          uint32_t mask_width, uint32_t mask_height,
                                          uint8_t *out_rgba, size_t out_rgba_length);

/// `PartDecomposer.repaired`: writes `width * height * 4` bytes of the opaque
/// source colour everywhere except masked pixels (`repair_mask[i * 4] >= 128`)
/// covered by the resolved backing layers. `layers` points to `layer_count`
/// pointers (at most `CASTOR_INFER_MAX_PARTS`), each a straight RGBA canvas of
/// `canvas_width * canvas_height * 4` bytes; the layers are read directly for
/// the duration of the call. `mapping` is the decomposition's
/// `PartCanvasMapping`. Bad sizes, lengths, mapping or layers return 1
/// without touching `out_pixels`; allocation failures return 3.
int32_t castor_infer_part_repair_repaired(const uint8_t *source, size_t source_length,
                                          uint32_t width, uint32_t height,
                                          const uint8_t *repair_mask,
                                          size_t repair_mask_length,
                                          uint32_t canvas_width, uint32_t canvas_height,
                                          const CastorInferPartMapping *mapping,
                                          const uint8_t *const *layers,
                                          const size_t *layer_lengths, size_t layer_count,
                                          uint8_t *out_pixels, size_t out_pixels_length);

/// `PartDepthModel.estimate`: starts the one-model depth hand-off for the
/// validated `depth.json` description (`height`/`width` in 16...2048, tags
/// unique and depth tags a subset of input tags, `fallback` finite in 0...1,
/// model tensor values at most `CASTOR_INFER_MAX_MODEL_VALUES`). `picture`
/// (`4 * height * width` floats) and `alphas` (`input_tag_count` planes of
/// `height * width` bytes) are borrowed only for validation here and read
/// again by `write_input` and `finish`; they are never retained. On success
/// the handle holds the depth request (shape
/// `[1, 4 + inputTagCount, height, width]`). Returns 0 on success, 1 on
/// invalid arguments/limits or description, 2 in the wrong state, 3 on
/// allocation failure.
int32_t castor_infer_part_depth_begin(CastorInferWork *work,
                                      const CastorInferDepthDescription *description,
                                      const float *picture, size_t picture_length,
                                      const uint8_t *const *alphas,
                                      const size_t *alpha_lengths, size_t alpha_count);

/// Writes the depth model input directly into `out_values` (`(4 +
/// inputTagCount) * height * width` floats): the picture planes copied
/// unchanged, then each alpha plane as `byte / 255` in `inputTags` order.
/// Non-finite picture values, bad lengths or pointers return 1 without
/// touching `out_values`; 2 in the wrong state; 3 on allocation failure.
int32_t castor_infer_part_depth_write_input(CastorInferWork *work,
                                            const float *picture, size_t picture_length,
                                            const uint8_t *const *alphas,
                                            const size_t *alpha_lengths, size_t alpha_count,
                                            float *out_values, size_t out_values_length);

/// Consumes the lent depth answer (`depthTagCount * height * width` finite
/// floats), then writes each depth plane directly into `out_planes[k]`
/// (`depthTagCount` caller buffers, each `height * width` floats, `depthTags`
/// order) and the per-part means into `out_means` (`depthTagCount` floats; a
/// part with no alpha byte above 127 gets its resolved fixed fallback).
/// Pointers and lengths are all validated before anything is written. A wrong
/// answer size, non-finite answer, bad alpha/plane/means lengths or pointers
/// returns 1 without touching the outputs; 2 in the wrong state; 3 on
/// allocation failure.
int32_t castor_infer_part_depth_finish(CastorInferWork *work,
                                       const float *answer, size_t answer_length,
                                       const uint8_t *const *alphas,
                                       const size_t *alpha_lengths, size_t alpha_count,
                                       float *const *out_planes,
                                       const size_t *out_plane_lengths,
                                       size_t out_plane_count,
                                       float *out_means, size_t out_means_length);

/// `PartParallax.apply`: builds the `CanvasPlanes` for one image once from
/// borrowed part layers (`parts->layers`, never copied) and depth data. The
/// layers and depth buffers are only read during this call. Returns 0 on
/// success, 1 on invalid arguments/limits or non-finite depth data, 2 in the
/// wrong state, 3 on allocation failure.
int32_t castor_infer_part_parallax_begin(CastorInferWork *work,
                                         const CastorInferParallaxParts *parts,
                                         const CastorInferParallaxDepth *depth,
                                         const CastorInferParallaxOwnership *ownership);

/// Computes `CanvasPlanes.layer(group)` from the borrowed premultiplied
/// `source` bitmap and stores the optional result as the pending output.
/// `group`: 0 front hair, 1 back hair, 2 eyebrow, 3 none. Returns 0 on
/// success (a too-small layer is `nil`, not an error), 1 on invalid
/// arguments/limits, 2 in the wrong state, 3 on allocation failure.
int32_t castor_infer_part_parallax_layer(CastorInferWork *work, uint32_t group,
                                         const uint8_t *source, size_t source_length,
                                         uint32_t source_width, uint32_t source_height);

/// Computes `CanvasPlanes.pulledLayer(tag, ...)` from borrowed source and body
/// bitmaps and stores the optional result as pending output. When `has_x_range`
/// is nonzero only picture columns in `[x_range_lower, x_range_upper]` count.
/// Returns 0 on success (nil is a success), 1 on invalid arguments/limits, 2
/// in the wrong state, 3 on allocation failure.
int32_t castor_infer_part_parallax_pulled_layer(
    CastorInferWork *work, const char *tag,
    const uint8_t *source, size_t source_length, uint32_t source_width, uint32_t source_height,
    const uint8_t *body, size_t body_length, uint32_t body_width, uint32_t body_height,
    int64_t body_origin_x, int64_t body_origin_y, uint8_t has_x_range, float x_range_lower,
    float x_range_upper, float minimum_area_divisor);

/// Reports the pending layer output: `out_has` becomes 1 and `out_rect`
/// receives `x, y, width, height` when one exists, otherwise `out_has` is 0.
/// Returns 0 on success, 1 on invalid arguments, 2 in the wrong state.
int32_t castor_infer_part_parallax_output_info(const CastorInferWork *work, uint32_t *out_has,
                                               int64_t *out_rect);

/// Copies the pending layer output's premultiplied RGBA8 pixels into
/// `out_pixels` and clears the pending output. Returns 0 on success, 1 on a
/// wrong length or arguments, 2 when no output is pending or in the wrong
/// state.
int32_t castor_infer_part_parallax_take_output(CastorInferWork *work, uint8_t *out_pixels,
                                               size_t out_pixels_length);

/// `CanvasPlanes.removingHair` written directly into `out_pixels` (same
/// `texture_width * texture_height * 4` bytes as the borrowed premultiplied
/// texture). `kind`: 0 head, 1 body (uses the ownership profile from `begin`),
/// 2 all. Returns 0 on success, 1 on invalid arguments/limits, 2 in the wrong
/// state, 3 on allocation failure; `out_pixels` is untouched when validation
/// fails.
int32_t castor_infer_part_parallax_removing_hair(
    CastorInferWork *work, const uint8_t *texture, size_t texture_length, uint32_t texture_width,
    uint32_t texture_height, int64_t origin_x, int64_t origin_y, const uint8_t *source,
    size_t source_length, uint32_t source_width, uint32_t source_height, uint32_t kind,
    uint8_t removing_front, uint8_t removing_back, uint8_t removing_eyebrow, uint8_t *out_pixels,
    size_t out_pixels_length);

/// `CanvasPlanes.removingPulled` written directly into `out_pixels` (same size
/// as the borrowed premultiplied texture). `tags` is `tag_count` NUL-separated
/// pulled tag names; Rust always processes them in `PartParallax.pulledTags`
/// order. Returns 0 on success, 1 on invalid arguments/limits, 2 in the wrong
/// state, 3 on allocation failure; `out_pixels` is untouched when validation
/// fails.
int32_t castor_infer_part_parallax_removing_pulled(
    CastorInferWork *work, const uint8_t *texture, size_t texture_length, uint32_t texture_width,
    uint32_t texture_height, int64_t origin_x, int64_t origin_y, const uint8_t *source,
    size_t source_length, uint32_t source_width, uint32_t source_height, const uint8_t *tags,
    size_t tags_length, uint32_t tag_count, uint8_t *out_pixels, size_t out_pixels_length);

/// `CanvasPlanes.limitingPulledVisibility(tag, toPictureXRanges:)`: keeps only
/// canvas columns mapping into the `range_count` inclusive `[lower, upper]`
/// ranges (interleaved float pairs) of `tag`'s stored visibility. Empty ranges
/// or an absent tag is a no-op. Returns 0 on success, 1 on invalid
/// arguments/limits, 2 in the wrong state, 3 on allocation failure.
int32_t castor_infer_part_parallax_limiting_pulled_visibility(CastorInferWork *work,
                                                              const char *tag,
                                                              const float *ranges,
                                                              size_t range_count);

/// One batched `CanvasPlanes.depth` call for `point_count` picture points
/// (interleaved x, y floats), writing the depth and motion weight of every
/// point into `out_z` and `out_weight`. Returns 0 on success, 1 on invalid
/// arguments/limits or non-finite input, 2 in the wrong state, 3 on allocation
/// failure.
int32_t castor_infer_part_parallax_depth(const CastorInferWork *work, uint32_t group,
                                         const float *points, size_t point_count, float reach,
                                         float *out_z, float *out_weight);

/// One batched `CanvasPlanes.exposedLegCover` call for `point_count` picture
/// points (interleaved x, y floats), writing one cover value per point. Returns
/// 0 on success, 1 on invalid arguments/limits or non-finite input, 2 in the
/// wrong state, 3 on allocation failure.
int32_t castor_infer_part_parallax_exposed_leg_cover(const CastorInferWork *work,
                                                     const float *points, size_t point_count,
                                                     float *out_cover);

#ifdef __cplusplus
}
#endif

#endif
