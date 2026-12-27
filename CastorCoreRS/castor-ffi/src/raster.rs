//! C ABI for `castor-raster`: part textures and the CPU rasterizer.

use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use castor_raster::{PartDraw, Rasterizer, Texture, Thresholds};

use crate::{FfiHandle, CASTOR_INTERNAL_ERROR, CASTOR_INVALID_ARGUMENT, CASTOR_OK};

/// Caller-supplied size limits. These cover every texture and canvas the Swift
/// tools can realistically allocate (65,535 matches GIF/PNG dimension limits;
/// 2^28 pixels is a 16,384 x 16,384 texture, about 1 GiB as premultiplied BGRA
/// floats) while keeping checked arithmetic and fallible allocation bounded.
const MAX_RASTER_DIMENSION: u32 = 65_535;
const MAX_RASTER_PIXELS: usize = 1 << 28;
const MAX_RASTER_PARTS: usize = 65_536;

fn raster_canvas_size(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_RASTER_DIMENSION || height > MAX_RASTER_DIMENSION {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels > MAX_RASTER_PIXELS {
        return None;
    }
    Some(pixels)
}

pub struct CastorRasterTexture {
    texture: Texture,
    poisoned: AtomicBool,
}

pub struct CastorRasterizer {
    rasterizer: Rasterizer,
    poisoned: AtomicBool,
}

impl FfiHandle for CastorRasterTexture {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

impl FfiHandle for CastorRasterizer {
    fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire)
    }

    fn poison(&self) {
        self.poisoned.store(true, Ordering::Release);
    }
}

/// Mirrors `CastorRasterPart` in castor_raster.h.
#[repr(C)]
pub struct CastorRasterPart {
    pub texture: *const CastorRasterTexture,
    pub opacity: f32,
    /// x, y, z per vertex.
    pub screen_xyz: *const f32,
    pub vertex_count: usize,
    /// u, v per vertex.
    pub uvs: *const f32,
    pub uv_count: usize,
    pub indices: *const u32,
    pub index_count: usize,
    /// Per-vertex brightness; null when the mesh has no refined shading.
    pub light: *const f32,
    pub light_count: usize,
}

unsafe fn make_texture(texture: Texture, out: *mut *mut CastorRasterTexture) -> i32 {
    let boxed = Box::new(CastorRasterTexture { texture, poisoned: AtomicBool::new(false) });
    *out = Box::into_raw(boxed);
    CASTOR_OK
}

crate::castor_ffi! {
    /// Premultiplied RGBA floats, 4 per pixel.
    fn castor_raster_texture_create(
        width: u32,
        height: u32,
        premultiplied_rgba: *const f32,
        float_count: usize,
        out_texture: *mut *mut CastorRasterTexture,
    ) -> i32 {
        if premultiplied_rgba.is_null() || out_texture.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(pixels_count) = raster_canvas_size(width, height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let Some(needed) = pixels_count.checked_mul(4) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if float_count < needed {
            return CASTOR_INVALID_ARGUMENT;
        }
        let mut pixels: Vec<f32> = Vec::new();
        if pixels.try_reserve_exact(needed).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        pixels.extend_from_slice(slice::from_raw_parts(premultiplied_rgba, needed));
        match Texture::new(width as usize, height as usize, pixels) {
            Some(texture) => make_texture(texture, out_texture),
            None => CASTOR_INVALID_ARGUMENT,
        }
    }
}

crate::castor_ffi! {
    /// Builds a premultiplied texture from straight-alpha RGBA8 bytes, 4 per
    /// pixel (the form decoded PNGs arrive in), without a Swift-side float copy.
    fn castor_raster_texture_create_rgba8(
        width: u32,
        height: u32,
        rgba8: *const u8,
        byte_count: usize,
        out_texture: *mut *mut CastorRasterTexture,
    ) -> i32 {
        if rgba8.is_null() || out_texture.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(pixels_count) = raster_canvas_size(width, height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let Some(needed) = pixels_count.checked_mul(4) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if byte_count < needed {
            return CASTOR_INVALID_ARGUMENT;
        }
        let rgba = slice::from_raw_parts(rgba8, needed);
        let Some(texture) = Texture::try_from_rgba8(width as usize, height as usize, rgba) else {
            return CASTOR_INTERNAL_ERROR;
        };
        make_texture(texture, out_texture)
    }
}

crate::castor_ffi! {
    /// Box-filtered reduction; a factor of 0 or 1 copies the texture.
    fn castor_raster_texture_reduced(
        texture: *const CastorRasterTexture,
        factor: u32,
        out_texture: *mut *mut CastorRasterTexture,
    ) handle(texture) -> i32 {
        if texture.is_null() || out_texture.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        match (*texture).texture.try_reduced(factor as usize) {
            Some(reduced) => make_texture(reduced, out_texture),
            None => CASTOR_INTERNAL_ERROR,
        }
    }
}

crate::castor_ffi! {
    fn castor_raster_texture_size(
        texture: *const CastorRasterTexture,
        out_width: *mut u32,
        out_height: *mut u32,
    ) handle(texture) -> i32 {
        if texture.is_null() || out_width.is_null() || out_height.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let width = (*texture).texture.width() as u32;
        let height = (*texture).texture.height() as u32;
        *out_width = width;
        *out_height = height;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_raster_texture_destroy(texture: *mut CastorRasterTexture) -> () {
        if !texture.is_null() {
            drop(Box::from_raw(texture));
        }
    }
}

crate::castor_ffi! {
    /// Alpha (0...1) at normalized texture coordinates `(u, v)` (0...1),
    /// sampled like the rasterizer and `PetPlayer.contact`.
    fn castor_raster_texture_alpha(
        texture: *const CastorRasterTexture,
        u: f32,
        v: f32,
        out_alpha: *mut f32,
    ) handle(texture) -> i32 {
        if texture.is_null() || out_alpha.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        let alpha = (*texture).texture.sample_alpha(u, v);
        *out_alpha = alpha;
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_rasterizer_create(out_rasterizer: *mut *mut CastorRasterizer) -> i32 {
        if out_rasterizer.is_null() {
            return CASTOR_INVALID_ARGUMENT;
        }
        *out_rasterizer = Box::into_raw(Box::new(CastorRasterizer {
            rasterizer: Rasterizer::new(),
            poisoned: AtomicBool::new(false),
        }));
        CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_rasterizer_destroy(rasterizer: *mut CastorRasterizer) -> () {
        if !rasterizer.is_null() {
            drop(Box::from_raw(rasterizer));
        }
    }
}

crate::castor_ffi! {
    /// Draws the parts in order into `bgra_out` (premultiplied BGRA, top-down).
    fn castor_rasterizer_render(
        rasterizer: *mut CastorRasterizer,
        width: u32,
        height: u32,
        parts: *const CastorRasterPart,
        part_count: usize,
        use_depth: i32,
        view_opacity: f32,
        opaque_alpha_threshold: f32,
        minimum_visible_alpha: f32,
        bgra_out: *mut u8,
        bgra_length: usize,
    ) handle(rasterizer) -> i32 {
        if rasterizer.is_null() || bgra_out.is_null() || (parts.is_null() && part_count > 0) {
            return CASTOR_INVALID_ARGUMENT;
        }
        let Some(pixels_count) = raster_canvas_size(width, height) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        let Some(needed) = pixels_count.checked_mul(4) else {
            return CASTOR_INVALID_ARGUMENT;
        };
        if bgra_length < needed || part_count > MAX_RASTER_PARTS {
            return CASTOR_INVALID_ARGUMENT;
        }
        let raw_parts: &[CastorRasterPart] = if part_count == 0 { &[] } else { slice::from_raw_parts(parts, part_count) };
        for part in raw_parts {
            let light_invalid = if part.light.is_null() {
                part.light_count > 0
            } else {
                part.light_count != part.vertex_count
            };
            if part.texture.is_null()
                || (part.vertex_count > 0 && part.screen_xyz.is_null())
                || (part.uv_count > 0 && part.uvs.is_null())
                || (part.index_count > 0 && part.indices.is_null())
                || light_invalid
            {
                return CASTOR_INVALID_ARGUMENT;
            }
        }
        for part in raw_parts {
            if (*part.texture).is_poisoned() {
                return CASTOR_INTERNAL_ERROR;
            }
        }
        let mut draws: Vec<PartDraw> = Vec::new();
        if draws.try_reserve_exact(raw_parts.len()).is_err() {
            return CASTOR_INTERNAL_ERROR;
        }
        for part in raw_parts {
            let screen: &[[f32; 3]] = if part.vertex_count == 0 {
                &[]
            } else {
                slice::from_raw_parts(part.screen_xyz as *const [f32; 3], part.vertex_count)
            };
            let uvs: &[[f32; 2]] = if part.uv_count == 0 { &[] } else { slice::from_raw_parts(part.uvs as *const [f32; 2], part.uv_count) };
            let indices: &[u32] = if part.index_count == 0 { &[] } else { slice::from_raw_parts(part.indices, part.index_count) };
            let light: Option<&[f32]> = if part.light.is_null() {
                None
            } else if part.light_count == 0 {
                Some(&[])
            } else {
                Some(slice::from_raw_parts(part.light, part.light_count))
            };
            draws.push(PartDraw { texture: &(*part.texture).texture, opacity: part.opacity, screen, uvs, indices, light });
        }
        let out = slice::from_raw_parts_mut(bgra_out, needed);
        let thresholds = Thresholds { opaque_alpha: opaque_alpha_threshold, minimum_visible_alpha };
        match (*rasterizer).rasterizer.render(width as usize, height as usize, &draws, use_depth != 0, view_opacity, thresholds, out) {
            Ok(()) => CASTOR_OK,
            Err(castor_raster::RenderError::OutOfMemory) => CASTOR_INTERNAL_ERROR,
            Err(_) => CASTOR_INVALID_ARGUMENT,
        }
    }
}
