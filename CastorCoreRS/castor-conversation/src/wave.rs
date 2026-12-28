//! RIFF/WAVE decoder matching `WavePCM` in CastorCore.
//!
//! Accepts little-endian PCM16/24/32 and IEEE Float32, including the standard
//! extensible subformats; compressed codecs are rejected. The kernel works on
//! the input bytes only and never touches the filesystem.

use crate::alloc::reserve_exact;
use crate::limits::{check_input_len, ConversationError};

/// Decoded signed 16-bit samples plus the channel layout.
#[derive(Debug, Clone, PartialEq)]
pub struct WavePcm {
    pub channels: u32,
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

const EXTENSIBLE_SUFFIX: [u8; 14] = [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

fn malformed<T>() -> Result<T, ConversationError> {
    Err(ConversationError::Malformed("wave"))
}

fn u16_at(bytes: &[u8], index: usize) -> Result<u16, ConversationError> {
    let pair = bytes.get(index..index + 2).ok_or(ConversationError::Malformed("wave"))?;
    Ok(u16::from_le_bytes([pair[0], pair[1]]))
}

fn u32_at(bytes: &[u8], index: usize) -> Result<u32, ConversationError> {
    let quad = bytes.get(index..index + 4).ok_or(ConversationError::Malformed("wave"))?;
    Ok(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]))
}

fn tag_at(bytes: &[u8], index: usize, tag: &[u8; 4]) -> bool {
    bytes.get(index..index + 4) == Some(&tag[..])
}

/// Decodes one WAV buffer. Inputs above the 4 MiB conversation limit fail with
/// `Limit`; corrupt or unsupported WAV data fails with `Malformed`.
pub fn decode_wave(bytes: &[u8]) -> Result<WavePcm, ConversationError> {
    check_input_len(bytes.len())?;
    if bytes.len() < 44 {
        return malformed();
    }
    if !tag_at(bytes, 0, b"RIFF") || !tag_at(bytes, 8, b"WAVE") {
        return malformed();
    }
    let riff_size = u32_at(bytes, 4)? as usize;
    let end = riff_size.checked_add(8).ok_or(ConversationError::Malformed("wave"))?;
    if end > bytes.len() || end < 44 {
        return malformed();
    }

    let mut offset = 12usize;
    let mut format = 0usize;
    let mut channels = 0usize;
    let mut rate = 0usize;
    let mut bits = 0usize;
    let mut alignment = 0usize;
    let mut audio: Option<(usize, usize)> = None;
    while offset.checked_add(8).map_or(false, |next| next <= end) {
        let length = u32_at(bytes, offset + 4)? as usize;
        let start = offset + 8;
        if length > end - start {
            return malformed();
        }
        if tag_at(bytes, offset, b"fmt ") {
            if format != 0 || length < 16 {
                return malformed();
            }
            format = u16_at(bytes, start)? as usize;
            channels = u16_at(bytes, start + 2)? as usize;
            rate = u32_at(bytes, start + 4)? as usize;
            alignment = u16_at(bytes, start + 12)? as usize;
            bits = u16_at(bytes, start + 14)? as usize;
            if format == 65534 {
                if length < 40
                    || u16_at(bytes, start + 16)? < 22
                    || u16_at(bytes, start + 18)? as usize != bits
                {
                    return malformed();
                }
                let suffix = bytes
                    .get(start + 26..start + 40)
                    .ok_or(ConversationError::Malformed("wave"))?;
                if suffix != EXTENSIBLE_SUFFIX {
                    return malformed();
                }
                format = u16_at(bytes, start + 24)? as usize;
            }
            let valid_format = (format == 1 && matches!(bits, 16 | 24 | 32))
                || (format == 3 && bits == 32);
            let expected_alignment = channels
                .checked_mul(bits / 8)
                .ok_or(ConversationError::Malformed("wave"))?;
            let expected_byte_rate = rate
                .checked_mul(alignment)
                .ok_or(ConversationError::Malformed("wave"))?;
            if !(1..=8).contains(&channels)
                || !(8000..=192000).contains(&rate)
                || !valid_format
                || alignment != expected_alignment
                || u32_at(bytes, start + 8)? as usize != expected_byte_rate
            {
                return malformed();
            }
        } else if tag_at(bytes, offset, b"data") {
            if audio.is_some() {
                return malformed();
            }
            audio = Some((start, start + length));
        }
        offset = start
            .checked_add(length)
            .and_then(|value| value.checked_add(length & 1))
            .ok_or(ConversationError::Malformed("wave"))?;
    }

    let Some((audio_start, audio_end)) = audio else {
        return malformed();
    };
    if format == 0 || audio_start >= audio_end || alignment == 0 {
        return malformed();
    }
    let audio_length = audio_end - audio_start;
    if audio_length % alignment != 0 {
        return malformed();
    }
    let denominator = rate
        .checked_mul(alignment)
        .ok_or(ConversationError::Malformed("wave"))?;
    if denominator == 0 || audio_length as f64 / denominator as f64 > 300.0 {
        return malformed();
    }

    let bytes_per_sample = bits / 8;
    if bytes_per_sample == 0 || audio_length % bytes_per_sample != 0 {
        return malformed();
    }
    let sample_count = audio_length / bytes_per_sample;
    let mut samples: Vec<i16> = Vec::new();
    reserve_exact(&mut samples, sample_count)?;
    let audio_slice = &bytes[audio_start..audio_end];
    let mut index = 0usize;
    while index < audio_slice.len() {
        let sample = match (format, bits) {
            (3, 32) => {
                let raw = u32::from_le_bytes([
                    audio_slice[index],
                    audio_slice[index + 1],
                    audio_slice[index + 2],
                    audio_slice[index + 3],
                ]);
                let value = f32::from_bits(raw);
                if !value.is_finite() {
                    return malformed();
                }
                let value = f64::from(value);
                let limited = value.max(-1.0).min(1.0);
                (limited * 32767.0).round() as i16
            }
            (1, 16) => i16::from_le_bytes([audio_slice[index], audio_slice[index + 1]]),
            (1, 24) => i16::from_le_bytes([audio_slice[index + 1], audio_slice[index + 2]]),
            (1, 32) => i16::from_le_bytes([audio_slice[index + 2], audio_slice[index + 3]]),
            _ => return malformed(),
        };
        samples.push(sample);
        index += bytes_per_sample;
    }
    Ok(WavePcm {
        channels: channels as u32,
        sample_rate: rate as u32,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(format: u16, bits: u16, channels: u16, rate: u32, audio: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&((36 + audio.len() + (audio.len() & 1)) as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&format.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * channels as u32 * (bits as u32 / 8)).to_le_bytes());
        bytes.extend_from_slice(&(channels * (bits / 8)).to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
        bytes.extend_from_slice(audio);
        if audio.len() & 1 == 1 {
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn decodes_pcm16_like_swift() {
        let bytes = fixture(1, 16, 1, 24000, &[0, 128, 255, 127, 0, 0]);
        let decoded = decode_wave(&bytes).unwrap();
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.sample_rate, 24000);
        assert_eq!(decoded.samples, vec![-32768, 32767, 0]);
    }

    #[test]
    fn decodes_float_and_24bit_and_rejects_nan() {
        let mut float_audio = Vec::new();
        float_audio.extend_from_slice(&1.0f32.to_le_bytes());
        float_audio.extend_from_slice(&(-1.0f32).to_le_bytes());
        let decoded = decode_wave(&fixture(3, 32, 1, 24000, &float_audio)).unwrap();
        assert_eq!(decoded.samples, vec![32767, -32767]);

        let decoded24 = decode_wave(&fixture(1, 24, 1, 24000, &[0, 0, 128, 0, 255, 127])).unwrap();
        assert_eq!(decoded24.samples, vec![-32768, 32767]);

        let nan = fixture(3, 32, 1, 24000, &f32::NAN.to_le_bytes());
        assert!(matches!(decode_wave(&nan), Err(ConversationError::Malformed(_))));
        let infinity = fixture(3, 32, 1, 24000, &f32::INFINITY.to_le_bytes());
        assert!(matches!(decode_wave(&infinity), Err(ConversationError::Malformed(_))));
    }

    #[test]
    fn decodes_extensible_and_rejects_corruption() {
        let mut body = Vec::new();
        body.extend_from_slice(&f32::from(0.5f32).to_le_bytes());
        let mut bytes = Vec::new();
        let channels: u16 = 1;
        let rate: u32 = 48000;
        let bits: u16 = 32;
        let align = channels * (bits / 8);
        bytes.extend_from_slice(b"RIFF");
        let mut rest = Vec::new();
        rest.extend_from_slice(b"WAVEfmt ");
        rest.extend_from_slice(&40u32.to_le_bytes());
        rest.extend_from_slice(&65534u16.to_le_bytes());
        rest.extend_from_slice(&channels.to_le_bytes());
        rest.extend_from_slice(&rate.to_le_bytes());
        rest.extend_from_slice(&(rate * align as u32).to_le_bytes());
        rest.extend_from_slice(&align.to_le_bytes());
        rest.extend_from_slice(&bits.to_le_bytes());
        rest.extend_from_slice(&22u16.to_le_bytes());
        rest.extend_from_slice(&bits.to_le_bytes());
        rest.extend_from_slice(&0u32.to_le_bytes());
        rest.extend_from_slice(&3u16.to_le_bytes());
        rest.extend_from_slice(&EXTENSIBLE_SUFFIX);
        rest.extend_from_slice(b"data");
        rest.extend_from_slice(&(body.len() as u32).to_le_bytes());
        rest.extend_from_slice(&body);
        bytes.extend_from_slice(&(rest.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&rest);
        let decoded = decode_wave(&bytes).unwrap();
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.sample_rate, 48000);
        assert_eq!(decoded.samples, vec![16384]);

        let mut corrupt = fixture(1, 16, 1, 24000, &[0, 0]);
        corrupt[40] = 255; // data chunk length byte now exceeds the file
        assert!(decode_wave(&corrupt).is_err());
        assert!(decode_wave(&fixture(17, 16, 1, 24000, &[0, 0])).is_err());
        assert!(decode_wave(&fixture(1, 16, 1, 24000, &[0])).is_err());
        assert!(decode_wave(b"RIFFinvalid").is_err());
    }

    #[test]
    fn rejects_over_limit_before_decoding() {
        let huge = vec![0u8; 4 * 1024 * 1024 + 1];
        assert_eq!(decode_wave(&huge), Err(ConversationError::Limit("input bytes")));
    }
}
