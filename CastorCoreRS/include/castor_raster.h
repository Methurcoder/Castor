#ifndef CASTOR_RASTER_H
#define CASTOR_RASTER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// A part texture: premultiplied RGBA floats, row-major, top-down.
typedef struct CastorRasterTexture CastorRasterTexture;
/// Float accumulation and depth buffers reused between frames.
typedef struct CastorRasterizer CastorRasterizer;

/// One textured mesh, already projected to canvas pixels. All arrays are
/// borrowed for the duration of `castor_rasterizer_render` only.
typedef struct CastorRasterPart {
    const CastorRasterTexture *texture;
    float opacity;
    const float *screen_xyz;   /* x, y, depth per vertex */
    size_t vertex_count;
    const float *uvs;          /* u, v (0...1) per vertex */
    size_t uv_count;
    const uint32_t *indices;   /* triangle list */
    size_t index_count;
    const float *light;        /* per-vertex brightness, or NULL; when
                                  non-NULL, light_count must equal vertex_count
                                  or the call returns CASTOR_INVALID_ARGUMENT */
    size_t light_count;
} CastorRasterPart;

/// Copies `width*height*4` premultiplied floats. Status codes are the
/// CASTOR_GIF_* values (0 = success).
int32_t castor_raster_texture_create(uint32_t width, uint32_t height,
                                     const float *premultiplied_rgba, size_t float_count,
                                     CastorRasterTexture **out_texture);
/// Builds a texture from straight-alpha RGBA8 bytes (4 per pixel).
int32_t castor_raster_texture_create_rgba8(uint32_t width, uint32_t height,
                                           const uint8_t *rgba8, size_t byte_count,
                                           CastorRasterTexture **out_texture);
/// Box-filtered reduction by an integer factor; 0 or 1 copies.
int32_t castor_raster_texture_reduced(const CastorRasterTexture *texture, uint32_t factor,
                                      CastorRasterTexture **out_texture);
int32_t castor_raster_texture_size(const CastorRasterTexture *texture,
                                   uint32_t *out_width, uint32_t *out_height);
/// Alpha (4th component, 0...1) at normalized texture coordinates `u`, `v`
/// (0...1): `sample(u*width - 0.5, v*height - 0.5)`. On error the output is
/// not written.
int32_t castor_raster_texture_alpha(const CastorRasterTexture *texture,
                                    float u, float v, float *out_alpha);
void castor_raster_texture_destroy(CastorRasterTexture *texture);

int32_t castor_rasterizer_create(CastorRasterizer **out_rasterizer);
void castor_rasterizer_destroy(CastorRasterizer *rasterizer);

/// Draws `parts` in order into premultiplied BGRA (top-down). `use_depth`
/// selects the opaque + feather passes, otherwise one painter-order pass.
/// `view_opacity` must already be clamped to 0...1.
int32_t castor_rasterizer_render(CastorRasterizer *rasterizer, uint32_t width, uint32_t height,
                                 const CastorRasterPart *parts, size_t part_count,
                                 int32_t use_depth, float view_opacity,
                                 float opaque_alpha_threshold, float minimum_visible_alpha,
                                 uint8_t *bgra_out, size_t bgra_length);

#ifdef __cplusplus
}
#endif

#endif
