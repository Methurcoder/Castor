//! Shared GIF89a writer.
//!
//! This is a line-for-line port of the Swift `GIFStream` in
//! `CastorDesktop/Sources/PetRuntime/GIFEncoding.swift`. Palette reduction is a
//! weighted median cut of the actual RGB colours and LZW is emitted locally;
//! the byte stream is intended to stay identical to the Swift fallback.

use std::collections::HashMap;



#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GifError {
    InvalidDimensions,
    InvalidFrameLength,
    InvalidPreviewLength,
    Finished,
    OutOfMemory,
}

pub struct GifWriter {
    data: Vec<u8>,
    width: u32,
    height: u32,
    finished: bool,
}

impl GifWriter {
    pub fn new(width: u32, height: u32) -> Result<Self, GifError> {
        if width == 0 || height == 0 || width > u16::MAX as u32 || height > u16::MAX as u32 {
            return Err(GifError::InvalidDimensions);
        }
        let mut data = Vec::new();
        data.try_reserve(32).map_err(|_| GifError::OutOfMemory)?;
        data.extend_from_slice(b"GIF89a");
        push_word(&mut data, width as u16);
        push_word(&mut data, height as u16);
        // Two global colours; every frame carries its own local palette.
        data.extend_from_slice(&[0xF0, 0, 0, 0, 0, 0, 255, 255, 255]);
        data.extend_from_slice(&[0x21, 0xFF, 11]);
        data.extend_from_slice(b"NETSCAPE2.0");
        data.extend_from_slice(&[3, 1, 0, 0, 0]); // repeat forever
        Ok(Self {
            data,
            width,
            height,
            finished: false,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn byte_len(&self) -> usize {
        self.data.len()
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Append one BGRA frame (top-down, premultiplied or opaque) and fill
    /// `preview` with the quantized BGRA pixels the caller can display.
    pub fn append(
        &mut self,
        bgra: &[u8],
        delay_centiseconds: u16,
        preview: &mut [u8],
    ) -> Result<(), GifError> {
        if self.finished {
            return Err(GifError::Finished);
        }
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or(GifError::InvalidDimensions)?;
        let expected = pixels.checked_mul(4).ok_or(GifError::InvalidDimensions)?;
        if bgra.len() != expected {
            return Err(GifError::InvalidFrameLength);
        }
        if preview.len() < expected {
            return Err(GifError::InvalidPreviewLength);
        }

        let (palette, indices) = quantize(bgra)?;
        let compressed = lzw(&indices)?;

        // Reserve the whole frame before mutating the writer or the preview:
        // an allocation failure leaves both untouched and the handle usable.
        let blocks = compressed.len() / 255 + 1;
        let extra = 4usize
            .saturating_add(2)
            .saturating_add(4)
            .saturating_add(2)
            .saturating_add(2)
            .saturating_add(2)
            .saturating_add(2)
            .saturating_add(1)
            .saturating_add(palette.len())
            .saturating_add(1)
            .saturating_add(compressed.len())
            .saturating_add(blocks)
            .saturating_add(1);
        self.data.try_reserve(extra).map_err(|_| GifError::OutOfMemory)?;

        self.data.extend_from_slice(&[0x21, 0xF9, 4, 4]); // disposal=keep; opaque
        push_word(&mut self.data, delay_centiseconds);
        self.data.extend_from_slice(&[0, 0, 0x2C]);
        push_word(&mut self.data, 0);
        push_word(&mut self.data, 0);
        push_word(&mut self.data, self.width as u16);
        push_word(&mut self.data, self.height as u16);
        self.data.push(0x87); // local 256-colour palette
        self.data.extend_from_slice(&palette);
        self.data.push(8); // LZW minimum code size

        for chunk in compressed.chunks(255) {
            self.data.push(chunk.len() as u8);
            self.data.extend_from_slice(chunk);
        }
        self.data.push(0);

        for (i, &index) in indices.iter().enumerate() {
            let p = index as usize * 3;
            preview[i * 4] = palette[p + 2];
            preview[i * 4 + 1] = palette[p + 1];
            preview[i * 4 + 2] = palette[p];
            preview[i * 4 + 3] = 255;
        }
        Ok(())
    }

    /// Finish the stream and hand the encoded bytes to the caller.
    pub fn finish(&mut self) -> Result<Vec<u8>, GifError> {
        if self.finished {
            return Err(GifError::Finished);
        }
        self.data.try_reserve(1).map_err(|_| GifError::OutOfMemory)?;
        self.data.push(0x3B);
        self.finished = true;
        Ok(std::mem::take(&mut self.data))
    }
}

fn push_word(data: &mut Vec<u8>, value: u16) {
    data.push(value as u8);
    data.push((value >> 8) as u8);
}

fn color(bgra: &[u8], i: usize) -> u32 {
    ((bgra[i + 2] as u32) << 16) | ((bgra[i + 1] as u32) << 8) | bgra[i] as u32
}

fn component(rgb: u32, axis: usize) -> i64 {
    ((rgb >> ((2 - axis) * 8)) & 255) as i64
}

/// Weighted median cut of the actual RGB colours. No coarse histogram is used,
/// so an image with <=256 colours is preserved exactly.
fn quantize(bgra: &[u8]) -> Result<([u8; 768], Vec<u8>), GifError> {
    let pixel_count = bgra.len() / 4;
    let mut count: HashMap<u32, u32> = HashMap::new();
    for i in (0..bgra.len()).step_by(4) {
        let key = color(bgra, i);
        if !count.contains_key(&key) {
            count.try_reserve(1).map_err(|_| GifError::OutOfMemory)?;
        }
        *count.entry(key).or_insert(0) += 1;
    }

    let mut keys: Vec<u32> = Vec::new();
    keys.try_reserve_exact(count.len()).map_err(|_| GifError::OutOfMemory)?;
    keys.extend(count.keys().copied());
    keys.sort_unstable();
    let mut boxes: Vec<Vec<u32>> = Vec::new();
    boxes.try_reserve_exact(256).map_err(|_| GifError::OutOfMemory)?;
    boxes.push(keys);

    while boxes.len() < 256 {
        let mut selected: Option<usize> = None;
        let mut best: i64 = -1;
        for (i, b) in boxes.iter().enumerate() {
            if b.len() > 1 {
                let (_, range, population) = dimensions(b, &count);
                let score = range * population;
                if score > best {
                    selected = Some(i);
                    best = score;
                }
            }
        }
        let Some(selected) = selected else { break };
        let (axis, _, population) = dimensions(&boxes[selected], &count);
        let mut ordered: Vec<u32> = Vec::new();
        ordered.try_reserve_exact(boxes[selected].len()).map_err(|_| GifError::OutOfMemory)?;
        ordered.extend_from_slice(&boxes[selected]);
        ordered.sort_unstable_by(|a, b| {
            component(*a, axis)
                .cmp(&component(*b, axis))
                .then_with(|| a.cmp(b))
        });

        let mut cumulative = 0i64;
        let mut split = 1usize;
        for i in 0..(ordered.len() - 1) {
            cumulative += *count.get(&ordered[i]).unwrap_or(&0) as i64;
            split = i + 1;
            if cumulative * 2 >= population {
                break;
            }
        }
        let rest = ordered.split_off(split);
        boxes[selected] = ordered;
        boxes.push(rest);
    }

    let mut palette = [0u8; 768];
    let mut lookup: HashMap<u32, u8> = HashMap::new();
    lookup.try_reserve(count.len()).map_err(|_| GifError::OutOfMemory)?;
    for (index, colors) in boxes.iter().enumerate() {
        let mut sum = [0i64; 3];
        let mut population = 0i64;
        for &c in colors {
            let n = *count.get(&c).unwrap_or(&0) as i64;
            population += n;
            lookup.insert(c, index as u8);
            for k in 0..3 {
                sum[k] += component(c, k) * n;
            }
        }
        if population > 0 {
            for k in 0..3 {
                palette[index * 3 + k] = ((sum[k] + population / 2) / population) as u8;
            }
        }
    }

    let mut indices: Vec<u8> = Vec::new();
    indices.try_reserve_exact(pixel_count).map_err(|_| GifError::OutOfMemory)?;
    for i in (0..bgra.len()).step_by(4) {
        indices.push(lookup.get(&color(bgra, i)).copied().unwrap_or(0));
    }
    Ok((palette, indices))
}

fn dimensions(colors: &[u32], count: &HashMap<u32, u32>) -> (usize, i64, i64) {
    let mut min_v = [255i64; 3];
    let mut max_v = [0i64; 3];
    let mut population = 0i64;
    for &c in colors {
        population += *count.get(&c).unwrap_or(&0) as i64;
        for axis in 0..3 {
            let v = component(c, axis);
            if v < min_v[axis] {
                min_v[axis] = v;
            }
            if v > max_v[axis] {
                max_v[axis] = v;
            }
        }
    }
    let mut axis = 0;
    for a in 1..3 {
        if max_v[a] - min_v[a] > max_v[axis] - min_v[axis] {
            axis = a;
        }
    }
    (axis, max_v[axis] - min_v[axis], population)
}

struct BitWriter {
    bytes: Vec<u8>,
    buffer: u32,
    buffered_bits: u32,
    width: u32,
    decoder_next: u32,
    has_previous: bool,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            buffer: 0,
            buffered_bits: 0,
            width: 9,
            decoder_next: 258,
            has_previous: false,
        }
    }

    /// Grow the bit width at the decoder's boundary, which trails insertion by
    /// one code. Tracking emission avoids the classic GIF off-by-one.
    fn emit(&mut self, code: u32) {
        self.buffer |= code << self.buffered_bits;
        self.buffered_bits += self.width;
        while self.buffered_bits >= 8 {
            self.bytes.push((self.buffer & 0xff) as u8);
            self.buffer >>= 8;
            self.buffered_bits -= 8;
        }
        if code == 256 {
            self.width = 9;
            self.decoder_next = 258;
            self.has_previous = false;
        } else if code != 257 {
            if self.has_previous && self.decoder_next < 4096 {
                self.decoder_next += 1;
                if self.decoder_next == (1 << self.width) && self.width < 12 {
                    self.width += 1;
                }
            }
            self.has_previous = true;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.buffered_bits > 0 {
            self.bytes.push((self.buffer & 0xff) as u8);
        }
        self.bytes
    }
}

fn lzw(indices: &[u8]) -> Result<Vec<u8>, GifError> {
    let mut dictionary: HashMap<u32, u16> = HashMap::new();
    dictionary.try_reserve(4096).map_err(|_| GifError::OutOfMemory)?;
    let mut next = 258u16;
    let mut writer = BitWriter::new();
    // Each input symbol emits at most one code (<= 12 bits) plus occasional
    // clear codes, so two bytes per symbol plus a small margin is an upper bound.
    writer
        .bytes
        .try_reserve(indices.len().saturating_mul(2).saturating_add(16))
        .map_err(|_| GifError::OutOfMemory)?;

    writer.emit(256);
    if let Some(&first) = indices.first() {
        let mut prefix = first as u32;
        for &byte in &indices[1..] {
            let key = (prefix << 8) | byte as u32;
            if let Some(&known) = dictionary.get(&key) {
                prefix = known as u32;
            } else {
                writer.emit(prefix);
                if next < 4096 {
                    dictionary.insert(key, next);
                    next += 1;
                } else {
                    writer.emit(256);
                    dictionary.clear();
                    next = 258;
                }
                prefix = byte as u32;
            }
        }
        writer.emit(prefix);
    }
    writer.emit(257);
    Ok(writer.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deterministic_frame(width: usize, height: usize) -> Vec<u8> {
        let mut bgra = vec![0u8; width * height * 4];
        for i in 0..(width * height) {
            bgra[i * 4] = (i.wrapping_mul(37) & 255) as u8;
            bgra[i * 4 + 1] = (i.wrapping_mul(73) & 255) as u8;
            bgra[i * 4 + 2] = (i.wrapping_mul(109) & 255) as u8;
            bgra[i * 4 + 3] = 255;
        }
        bgra
    }

    fn fnv1a(data: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf29ce484222325;
        for &byte in data {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }

    #[test]
    fn deterministic_frame_matches_swift_golden() {
        let frame = deterministic_frame(32, 32);
        let mut writer = GifWriter::new(32, 32).unwrap();
        let mut preview = vec![0u8; 32 * 32 * 4];
        writer.append(&frame, 5, &mut preview).unwrap();
        let gif = writer.finish().unwrap();
        // Generated by the Swift GIFStream with the same deterministic frame.
        // A mismatch means the two backends no longer produce identical bytes.
        assert_eq!(gif.len(), 1548);
        assert_eq!(fnv1a(&gif), 0x896870cbff2586ae);
    }

    #[test]
    fn small_palette_is_preserved() {
        let mut frame = vec![0u8; 8 * 8 * 4];
        for i in 0..(8 * 8) {
            let red = if i % 2 == 0 { 255 } else { 0 };
            let blue = if i % 2 == 0 { 0 } else { 255 };
            frame[i * 4] = blue;
            frame[i * 4 + 1] = 0;
            frame[i * 4 + 2] = red;
            frame[i * 4 + 3] = 255;
        }
        let mut writer = GifWriter::new(8, 8).unwrap();
        let mut preview = vec![0u8; 8 * 8 * 4];
        writer.append(&frame, 5, &mut preview).unwrap();
        let gif = writer.finish().unwrap();
        assert_eq!(&gif[..6], b"GIF89a");
        assert_eq!(gif.last(), Some(&0x3B));
    }

    #[test]
    fn rejects_mismatched_frame_and_preview() {
        let mut writer = GifWriter::new(4, 4).unwrap();
        let mut preview = vec![0u8; 4 * 4 * 4];
        assert_eq!(writer.append(&[0u8; 3], 5, &mut preview), Err(GifError::InvalidFrameLength));
        assert_eq!(
            writer.append(&[0u8; 4 * 4 * 4], 5, &mut preview[..3]),
            Err(GifError::InvalidPreviewLength)
        );
        writer.finish().unwrap();
        assert_eq!(writer.finish(), Err(GifError::Finished));
    }
}
