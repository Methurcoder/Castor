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

/* Reusable per-picture state for the inference kernels. The current
   preparation step only reserves the opaque handle; the kernels that create
   and destroy it are added together with their entry points. */
typedef struct CastorInferWork CastorInferWork;

/// Checks an image size against the shared limits (sides <= 65,535 and at
/// most 2^28 pixels). On success writes `width * height` to `out_pixels` when
/// it is non-null and returns 0. On failure returns 1 (invalid argument)
/// without touching `out_pixels`.
int32_t castor_infer_check_image(uint32_t width, uint32_t height, uint64_t *out_pixels);

#ifdef __cplusplus
}
#endif

#endif
