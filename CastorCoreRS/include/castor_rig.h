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

#ifdef __cplusplus
}
#endif

#endif
