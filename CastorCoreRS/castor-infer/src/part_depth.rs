//! Depth model preprocessing and per-part statistics, ported from
//! `PartDepthModel.estimate` in `PartDepth.swift` (14d2755).
//!
//! The network still runs in Swift through a one-model hand-off: the session
//! validates the description and input sizes, exposes the model request, lets
//! Rust write the model input directly into caller storage, and then validates
//! the lent answer and writes the per-pixel depth values and per-part means
//! directly into caller storage. `PartDepthFrame`, `canvasPlane`, the fixed
//! depth table and the model-vs-fixed choice stay in Swift.

use std::collections::HashSet;
use std::ffi::{CStr, CString};

use crate::description::validate_model_file_name;
use crate::limits::{self, LimitError};

pub const FRAME_MIN: usize = 16;
pub const FRAME_MAX: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthError {
    InvalidArgument,
    InvalidState,
    Allocation,
}

impl From<LimitError> for DepthError {
    fn from(error: LimitError) -> Self {
        match error {
            LimitError::InvalidArgument => DepthError::InvalidArgument,
            LimitError::Allocation => DepthError::Allocation,
        }
    }
}

pub struct DepthSpec {
    pub format: i64,
    pub model: String,
    pub onnx: Option<String>,
    pub input: String,
    pub output: String,
    pub height: usize,
    pub width: usize,
    pub input_tags: Vec<String>,
    pub depth_tags: Vec<String>,
    pub fallback: Vec<f32>,
}

/// Validated `PartDepthDescription` fields used by `estimate`, plus the
/// per-depth-tag fixed depths resolved in Swift (`depth.json` fixed values,
/// then `FixedPartDepth.defaults`, then `unknownDepth`).
pub struct OwnedDepthDescription {
    pub model: CString,
    pub input: CString,
    pub output: CString,
    pub height: usize,
    pub width: usize,
    pub input_tag_count: usize,
    pub depth_tag_count: usize,
    pub depth_indices: Vec<usize>,
    pub fallback: Vec<f32>,
    plane: usize,
    input_values: usize,
    output_values: usize,
}

impl OwnedDepthDescription {
    pub fn new(spec: DepthSpec) -> Result<Self, DepthError> {
        if spec.format != 1 {
            return Err(DepthError::InvalidArgument);
        }
        if !(FRAME_MIN..=FRAME_MAX).contains(&spec.height)
            || !(FRAME_MIN..=FRAME_MAX).contains(&spec.width)
        {
            return Err(DepthError::InvalidArgument);
        }
        if spec.input_tags.is_empty() || spec.depth_tags.is_empty() {
            return Err(DepthError::InvalidArgument);
        }
        if spec.input_tags.len() > limits::MAX_PARTS || spec.depth_tags.len() > limits::MAX_PARTS {
            return Err(DepthError::InvalidArgument);
        }
        validate_model_file_name(&spec.model)?;
        if let Some(onnx) = spec.onnx.as_deref() {
            validate_model_file_name(onnx)?;
        }
        if spec.input.is_empty() || spec.output.is_empty() {
            return Err(DepthError::InvalidArgument);
        }
        let mut input_seen = HashSet::new();
        for tag in &spec.input_tags {
            if !input_seen.insert(tag.as_str()) {
                return Err(DepthError::InvalidArgument);
            }
        }
        let mut depth_seen = HashSet::new();
        for tag in &spec.depth_tags {
            if !depth_seen.insert(tag.as_str()) {
                return Err(DepthError::InvalidArgument);
            }
        }
        if spec.fallback.len() != spec.depth_tags.len() {
            return Err(DepthError::InvalidArgument);
        }
        if spec
            .fallback
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0 || *value > 1.0)
        {
            return Err(DepthError::InvalidArgument);
        }
        let mut depth_indices = Vec::new();
        limits::reserve_exact(&mut depth_indices, spec.depth_tags.len())?;
        for tag in &spec.depth_tags {
            let index = spec
                .input_tags
                .iter()
                .position(|candidate| candidate == tag)
                .ok_or(DepthError::InvalidArgument)?;
            depth_indices.push(index);
        }
        let plane = limits::check_image_dimensions(spec.width, spec.height)?;
        let input_channels = limits::checked_add(4, spec.input_tags.len())?;
        let input_values = limits::check_model_tensor(input_channels, spec.height, spec.width)?;
        let output_values =
            limits::check_model_tensor(spec.depth_tags.len(), spec.height, spec.width)?;
        let model = CString::new(spec.model).map_err(|_| DepthError::InvalidArgument)?;
        let input = CString::new(spec.input).map_err(|_| DepthError::InvalidArgument)?;
        let output = CString::new(spec.output).map_err(|_| DepthError::InvalidArgument)?;
        Ok(Self {
            model,
            input,
            output,
            height: spec.height,
            width: spec.width,
            input_tag_count: spec.input_tags.len(),
            depth_tag_count: spec.depth_tags.len(),
            depth_indices,
            fallback: spec.fallback,
            plane,
            input_values,
            output_values,
        })
    }

    pub fn plane(&self) -> usize {
        self.plane
    }

    pub fn input_values(&self) -> usize {
        self.input_values
    }

    pub fn output_values(&self) -> usize {
        self.output_values
    }

    pub fn shape(&self) -> [u32; 4] {
        [
            1,
            (4 + self.input_tag_count) as u32,
            self.height as u32,
            self.width as u32,
        ]
    }
}

fn check_alpha_lengths(alpha_lengths: &[usize], desc: &OwnedDepthDescription) -> Result<(), LimitError> {
    if alpha_lengths.len() != desc.input_tag_count {
        return Err(LimitError::InvalidArgument);
    }
    for &length in alpha_lengths {
        if length != desc.plane() {
            return Err(LimitError::InvalidArgument);
        }
    }
    Ok(())
}

fn check_alpha_slices(alphas: &[&[u8]], desc: &OwnedDepthDescription) -> Result<(), LimitError> {
    if alphas.len() != desc.input_tag_count {
        return Err(LimitError::InvalidArgument);
    }
    for alpha in alphas {
        if alpha.len() != desc.plane() {
            return Err(LimitError::InvalidArgument);
        }
    }
    Ok(())
}

/// Checks the picture and alpha lengths before the model request is exposed.
pub fn check_input_lengths(
    picture_length: usize,
    alpha_lengths: &[usize],
    desc: &OwnedDepthDescription,
) -> Result<(), LimitError> {
    let picture_values = limits::checked_mul(4, desc.plane())?;
    if picture_length != picture_values {
        return Err(LimitError::InvalidArgument);
    }
    check_alpha_lengths(alpha_lengths, desc)
}

/// Builds the depth model input `[1, 4 + inputTags, height, width]`: the
/// picture planes as given, then each alpha plane as `byte / 255`. The output
/// is written only after every length and value is validated.
pub fn write_input(
    desc: &OwnedDepthDescription,
    picture: &[f32],
    alphas: &[&[u8]],
    out: &mut [f32],
) -> Result<(), LimitError> {
    let plane = desc.plane();
    if picture.len() != limits::checked_mul(4, plane)? {
        return Err(LimitError::InvalidArgument);
    }
    check_alpha_slices(alphas, desc)?;
    if out.len() != desc.input_values() {
        return Err(LimitError::InvalidArgument);
    }
    if picture.iter().any(|value| !value.is_finite()) {
        return Err(LimitError::InvalidArgument);
    }
    out[..4 * plane].copy_from_slice(picture);
    for (index, alpha) in alphas.iter().enumerate() {
        let base = (4 + index) * plane;
        for i in 0..plane {
            out[base + i] = alpha[i] as f32 / 255.0;
        }
    }
    Ok(())
}

/// Consumes the lent depth answer: validates its length and finite values,
/// then writes each depth plane into `out_planes[k]` (`depthTags` order, each
/// `plane` floats) and each part's mean into `out_means`. A part with no pixel
/// above alpha 127 gets its fixed fallback depth. Nothing is written when a
/// check fails.
pub fn finish(
    desc: &OwnedDepthDescription,
    answer: &[f32],
    alphas: &[&[u8]],
    out_planes: &mut [&mut [f32]],
    out_means: &mut [f32],
) -> Result<(), LimitError> {
    let plane = desc.plane();
    if answer.len() != desc.output_values()
        || out_planes.len() != desc.depth_tag_count
        || out_means.len() != desc.depth_tag_count
    {
        return Err(LimitError::InvalidArgument);
    }
    for plane_out in out_planes.iter() {
        if plane_out.len() != plane {
            return Err(LimitError::InvalidArgument);
        }
    }
    check_alpha_slices(alphas, desc)?;
    if answer.iter().any(|value| !value.is_finite()) {
        return Err(LimitError::InvalidArgument);
    }
    for k in 0..desc.depth_tag_count {
        let depth = &answer[k * plane..(k + 1) * plane];
        out_planes[k].copy_from_slice(depth);
        let alpha = alphas[desc.depth_indices[k]];
        let mut sum = 0.0f32;
        let mut weight = 0.0f32;
        for i in 0..plane {
            if alpha[i] > 127 {
                sum += depth[i];
                weight += 1.0;
            }
        }
        out_means[k] = if weight > 0.0 {
            sum / weight
        } else {
            desc.fallback[k]
        };
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepthPhase {
    Request,
    Answer,
    Done,
}

pub struct DepthRequest<'a> {
    pub model: &'a CStr,
    pub input: &'a CStr,
    pub output: &'a CStr,
    pub shape: [u32; 4],
}

/// Per-estimate state machine for the one-model depth hand-off.
pub struct DepthSession {
    pub desc: OwnedDepthDescription,
    phase: DepthPhase,
}

impl DepthSession {
    pub fn new(desc: OwnedDepthDescription) -> Self {
        Self { desc, phase: DepthPhase::Request }
    }

    pub fn request(&self) -> Option<DepthRequest<'_>> {
        if self.phase != DepthPhase::Request {
            return None;
        }
        Some(DepthRequest {
            model: self.desc.model.as_c_str(),
            input: self.desc.input.as_c_str(),
            output: self.desc.output.as_c_str(),
            shape: self.desc.shape(),
        })
    }

    pub fn is_request(&self) -> bool {
        self.phase == DepthPhase::Request
    }

    pub fn is_answer(&self) -> bool {
        self.phase == DepthPhase::Answer
    }

    pub fn check_inputs(
        &self,
        picture_length: usize,
        alpha_lengths: &[usize],
    ) -> Result<(), DepthError> {
        if self.phase != DepthPhase::Request {
            return Err(DepthError::InvalidState);
        }
        check_input_lengths(picture_length, alpha_lengths, &self.desc)?;
        Ok(())
    }

    pub fn write_input(
        &mut self,
        picture: &[f32],
        alphas: &[&[u8]],
        out: &mut [f32],
    ) -> Result<(), DepthError> {
        if self.phase != DepthPhase::Request {
            return Err(DepthError::InvalidState);
        }
        crate::part_depth::write_input(&self.desc, picture, alphas, out)?;
        self.phase = DepthPhase::Answer;
        Ok(())
    }

    pub fn finish(
        &mut self,
        answer: &[f32],
        alphas: &[&[u8]],
        out_planes: &mut [&mut [f32]],
        out_means: &mut [f32],
    ) -> Result<(), DepthError> {
        if self.phase != DepthPhase::Answer {
            return Err(DepthError::InvalidState);
        }
        crate::part_depth::finish(&self.desc, answer, alphas, out_planes, out_means)?;
        self.phase = DepthPhase::Done;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> DepthSpec {
        DepthSpec {
            format: 1,
            model: "depth.mlmodelc".into(),
            onnx: Some("depth.onnx".into()),
            input: "x".into(),
            output: "depth".into(),
            height: 16,
            width: 16,
            input_tags: vec!["head".into(), "face".into(), "neck".into()],
            depth_tags: vec!["neck".into(), "face".into()],
            fallback: vec![0.6, 0.5],
        }
    }

    #[test]
    fn description_accepts_valid_and_rejects_bad_shapes_names_and_fallbacks() {
        let desc = OwnedDepthDescription::new(spec()).unwrap();
        assert_eq!(desc.shape(), [1, 7, 16, 16]);
        assert_eq!(desc.plane(), 256);
        assert_eq!(desc.input_values(), 7 * 256);
        assert_eq!(desc.output_values(), 2 * 256);
        assert_eq!(desc.depth_indices, vec![2, 1]);

        let mut bad = spec();
        bad.format = 2;
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.height = 15;
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.width = 2049;
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.model = "../escape.mlmodelc".into();
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.onnx = Some("a/b.onnx".into());
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.input_tags = vec!["face".into(), "face".into()];
        bad.depth_tags = vec!["face".into()];
        bad.fallback = vec![0.5];
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.depth_tags = vec!["face".into(), "missing".into()];
        assert!(OwnedDepthDescription::new(bad).is_err());
        let mut bad = spec();
        bad.fallback = vec![0.6];
        assert!(OwnedDepthDescription::new(bad).is_err());
        for value in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            let mut bad = spec();
            bad.fallback = vec![value, 0.5];
            assert!(OwnedDepthDescription::new(bad).is_err(), "fallback {value}");
        }
        let mut bad = spec();
        bad.input_tags = (0..65).map(|i| format!("part {i}")).collect();
        bad.depth_tags = vec!["part 0".into()];
        bad.fallback = vec![0.5];
        bad.height = 2048;
        bad.width = 2048;
        // 69 channels * 4M pixels exceeds the 2^28 model-value limit.
        assert!(OwnedDepthDescription::new(bad).is_err());
    }

    #[test]
    fn write_input_copies_picture_and_alpha_planes_without_touching_output_on_failure() {
        let desc = OwnedDepthDescription::new(spec()).unwrap();
        let plane = desc.plane();
        let picture: Vec<f32> = (0..4 * plane).map(|i| (i % 97) as f32 / 97.0).collect();
        let alphas: Vec<Vec<u8>> = (0..3)
            .map(|k| (0..plane).map(|i| ((i * 7 + k * 31) % 256) as u8).collect())
            .collect();
        let refs: Vec<&[u8]> = alphas.iter().map(Vec::as_slice).collect();
        let mut out = vec![-1.0f32; desc.input_values()];
        write_input(&desc, &picture, &refs, &mut out).unwrap();
        assert_eq!(&out[..4 * plane], &picture[..]);
        for (k, alpha) in alphas.iter().enumerate() {
            for i in 0..plane {
                assert_eq!(out[(4 + k) * plane + i].to_bits(), (alpha[i] as f32 / 255.0).to_bits());
            }
        }
        // Non-finite picture, wrong lengths and wrong alpha counts fail
        // before writing anything.
        let mut sentinel = vec![9.0f32; desc.input_values()];
        let mut bad_picture = picture.clone();
        bad_picture[5] = f32::NAN;
        assert_eq!(write_input(&desc, &bad_picture, &refs, &mut sentinel), Err(LimitError::InvalidArgument));
        bad_picture[5] = f32::INFINITY;
        assert_eq!(write_input(&desc, &bad_picture, &refs, &mut sentinel), Err(LimitError::InvalidArgument));
        assert_eq!(write_input(&desc, &picture[..picture.len() - 1], &refs, &mut sentinel), Err(LimitError::InvalidArgument));
        assert_eq!(write_input(&desc, &picture, &refs[..2], &mut sentinel), Err(LimitError::InvalidArgument));
        let short: Vec<&[u8]> = vec![&alphas[0][..plane - 1], &alphas[1], &alphas[2]];
        assert_eq!(write_input(&desc, &picture, &short, &mut sentinel), Err(LimitError::InvalidArgument));
        let mut short_out = vec![9.0f32; desc.input_values() - 1];
        assert_eq!(write_input(&desc, &picture, &refs, &mut short_out), Err(LimitError::InvalidArgument));
        assert!(sentinel.iter().all(|&value| value == 9.0));
        assert!(short_out.iter().all(|&value| value == 9.0));
    }

    #[test]
    fn finish_copies_planes_and_computes_means_with_alpha_threshold_and_fallback() {
        let desc = OwnedDepthDescription::new(spec()).unwrap();
        let plane = desc.plane();
        let answer: Vec<f32> = (0..2 * plane).map(|i| ((i * 13) % 251) as f32 / 251.0).collect();
        // Depth tags are ["neck", "face"] -> input alpha indices 2 and 1.
        // neck alpha has bytes 0..=255 so pixels > 127 exist; face alpha is all
        // 127 (threshold is strictly > 127) so face uses its fallback 0.5.
        let neck_alpha: Vec<u8> = (0..plane).map(|i| (i % 256) as u8).collect();
        let face_alpha = vec![127u8; plane];
        let head_alpha = vec![255u8; plane];
        let alphas: Vec<&[u8]> = vec![&head_alpha, &face_alpha, &neck_alpha];
        let mut plane0 = vec![9.0f32; plane];
        let mut plane1 = vec![9.0f32; plane];
        let mut values: Vec<&mut [f32]> = vec![&mut plane0, &mut plane1];
        let mut means = vec![9.0f32; 2];
        finish(&desc, &answer, &alphas, &mut values, &mut means).unwrap();
        assert_eq!(&values[0][..], &answer[..plane]);
        assert_eq!(&values[1][..], &answer[plane..]);
        let mut sum = 0.0f32;
        let mut weight = 0.0f32;
        for i in 0..plane {
            if neck_alpha[i] > 127 {
                sum += answer[i];
                weight += 1.0;
            }
        }
        assert!(weight > 0.0);
        assert_eq!(means[0].to_bits(), (sum / weight).to_bits());
        assert_eq!(means[1].to_bits(), 0.5f32.to_bits());

        // Non-finite answers, wrong lengths and alpha counts fail untouched.
        let mut sentinel0 = vec![9.0f32; plane];
        let mut sentinel1 = vec![9.0f32; plane];
        let mut sentinel_values: Vec<&mut [f32]> = vec![&mut sentinel0, &mut sentinel1];
        let mut sentinel_means = vec![9.0f32; 2];
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut answer = answer.clone();
            answer[17] = bad;
            assert_eq!(finish(&desc, &answer, &alphas, &mut sentinel_values, &mut sentinel_means), Err(LimitError::InvalidArgument));
        }
        assert_eq!(finish(&desc, &answer[..answer.len() - 1], &alphas, &mut sentinel_values, &mut sentinel_means), Err(LimitError::InvalidArgument));
        assert_eq!(finish(&desc, &answer, &alphas[..2], &mut sentinel_values, &mut sentinel_means), Err(LimitError::InvalidArgument));
        let mut short_plane = vec![9.0f32; plane - 1];
        let mut normal_plane = vec![9.0f32; plane];
        let mut short_values: Vec<&mut [f32]> = vec![&mut short_plane, &mut normal_plane];
        assert_eq!(finish(&desc, &answer, &alphas, &mut short_values, &mut sentinel_means), Err(LimitError::InvalidArgument));
        let mut short_means = vec![9.0f32; 1];
        assert_eq!(finish(&desc, &answer, &alphas, &mut sentinel_values, &mut short_means), Err(LimitError::InvalidArgument));
        let mut wrong_count: Vec<&mut [f32]> = vec![&mut sentinel0];
        assert_eq!(finish(&desc, &answer, &alphas, &mut wrong_count, &mut sentinel_means), Err(LimitError::InvalidArgument));
        assert!(sentinel0.iter().all(|&value| value == 9.0));
        assert!(sentinel1.iter().all(|&value| value == 9.0));
        assert!(sentinel_means.iter().all(|&value| value == 9.0));
        assert!(short_plane.iter().all(|&value| value == 9.0));
        assert!(normal_plane.iter().all(|&value| value == 9.0));
        assert!(short_means.iter().all(|&value| value == 9.0));
    }

    #[test]
    fn session_enforces_request_answer_order() {
        let desc = OwnedDepthDescription::new(spec()).unwrap();
        let mut session = DepthSession::new(desc);
        let plane = session.desc.plane();
        let picture = vec![0.25f32; 4 * plane];
        let alphas_owned: Vec<Vec<u8>> = (0..3).map(|_| vec![200u8; plane]).collect();
        let alphas: Vec<&[u8]> = alphas_owned.iter().map(Vec::as_slice).collect();
        let mut input = vec![0.0f32; session.desc.input_values()];
        let answer = vec![0.5f32; session.desc.output_values()];
        let mut plane0 = vec![0.0f32; plane];
        let mut plane1 = vec![0.0f32; plane];
        let mut values: Vec<&mut [f32]> = vec![&mut plane0, &mut plane1];
        let mut means = vec![0.0f32; 2];
        let request = session.request().unwrap();
        assert_eq!(request.model.to_str().unwrap(), "depth.mlmodelc");
        assert_eq!(request.input.to_str().unwrap(), "x");
        assert_eq!(request.output.to_str().unwrap(), "depth");
        assert_eq!(request.shape, [1, 7, 16, 16]);
        assert_eq!(session.check_inputs(picture.len(), &[plane, plane, plane]), Ok(()));
        assert_eq!(session.check_inputs(picture.len(), &[plane, plane]), Err(DepthError::InvalidArgument));
        assert_eq!(session.finish(&answer, &alphas, &mut values, &mut means), Err(DepthError::InvalidState));
        session.write_input(&picture, &alphas, &mut input).unwrap();
        assert!(session.request().is_none());
        assert_eq!(session.write_input(&picture, &alphas, &mut input), Err(DepthError::InvalidState));
        session.finish(&answer, &alphas, &mut values, &mut means).unwrap();
        assert!(session.request().is_none());
        assert_eq!(session.finish(&answer, &alphas, &mut values, &mut means), Err(DepthError::InvalidState));
    }
}
