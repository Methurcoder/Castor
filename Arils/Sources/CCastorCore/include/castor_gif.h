#ifndef CASTOR_GIF_H
#define CASTOR_GIF_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Opaque state for one GIF89a stream.
typedef struct CastorGifWriter CastorGifWriter;

enum {
    CASTOR_GIF_OK = 0,
    CASTOR_GIF_INVALID_ARGUMENT = 1,
    CASTOR_GIF_INVALID_STATE = 2,
    CASTOR_GIF_INTERNAL_ERROR = 3
};

/// Create a writer for a fixed canvas size. The caller owns the result and
/// must release it with `castor_gif_writer_destroy`.
int32_t castor_gif_writer_create(uint32_t width, uint32_t height,
                                 CastorGifWriter **out_writer);

/// Append one top-down BGRA frame. `bgra` must hold width*height*4 bytes and
/// `preview_out` must hold at least the same number of bytes. The preview is
/// the quantized frame the caller can display.
int32_t castor_gif_writer_append(CastorGifWriter *writer,
                                 const uint8_t *bgra, size_t length,
                                 uint16_t delay_centiseconds,
                                 uint8_t *preview_out, size_t preview_length);

/// Finish the stream and transfer the encoded bytes to the caller. Release
/// the result with `castor_gif_buffer_free`. The writer must still be
/// destroyed afterwards.
int32_t castor_gif_writer_finish(CastorGifWriter *writer,
                                 uint8_t **out_data, size_t *out_length);

/// Current encoded byte count, excluding the final trailer.
size_t castor_gif_writer_size(const CastorGifWriter *writer);

void castor_gif_writer_destroy(CastorGifWriter *writer);

void castor_gif_buffer_free(uint8_t *data, size_t length);

/// Static version string; do not free.
const uint8_t *castor_gif_core_version(void);

#ifdef __cplusplus
}
#endif

#endif
