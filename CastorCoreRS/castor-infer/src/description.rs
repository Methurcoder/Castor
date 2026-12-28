//! Range checks for `PartModelDescription` (`parts.json`) matching
//! `PartModelDescription.validate` in Swift, plus the shared model-size and
//! part-count limits.
//!
//! Borrowed views keep validation allocation-free; the C ABI will build
//! these from its arguments when the part kernels are added.

use std::collections::HashSet;

use crate::limits::{self, LimitError};

pub const HEAD_PART_TAG: &str = "head";

#[derive(Debug, Clone, Copy)]
pub struct Student<'a> {
    pub model: &'a str,
    pub onnx: Option<&'a str>,
    pub input: &'a str,
    pub output: &'a str,
    pub height: usize,
    pub width: usize,
    pub tags: &'a [&'a str],
    pub crop_threshold: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct Refiner<'a> {
    pub model: &'a str,
    pub onnx: Option<&'a str>,
    pub input: &'a str,
    pub output: &'a str,
    pub tile: usize,
    pub overlap: usize,
    pub factor: f32,
    pub cull: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PartModelDescription<'a> {
    pub format: i64,
    pub name: &'a str,
    pub version: &'a str,
    pub precision: Option<&'a str>,
    pub canvas_long_side: usize,
    pub canvas_multiple: usize,
    pub body: Student<'a>,
    pub head: Student<'a>,
    pub refiner: Refiner<'a>,
    pub draw_order: &'a [&'a str],
}

/// Model file names must be plain file names, as in `validate()`.
pub fn validate_model_file_name(name: &str) -> Result<(), LimitError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains(':')
    {
        return Err(LimitError::InvalidArgument);
    }
    Ok(())
}

impl Student<'_> {
    pub fn validate(&self) -> Result<(), LimitError> {
        if !(16..=2048).contains(&self.height)
            || !(16..=2048).contains(&self.width)
            || self.tags.is_empty()
        {
            return Err(LimitError::InvalidArgument);
        }
        validate_model_file_name(self.model)?;
        if let Some(onnx) = self.onnx {
            validate_model_file_name(onnx)?;
        }
        // Model input `[1, 4, height, width]` and output
        // `[1, parts * 4, height, width]`, each at most 2^28 values.
        limits::check_model_tensor(4, self.height, self.width)?;
        let channels = limits::checked_mul(4, self.tags.len())?;
        limits::check_model_tensor(channels, self.height, self.width)?;
        Ok(())
    }
}

impl Refiner<'_> {
    pub fn validate(&self) -> Result<(), LimitError> {
        if !(16..=1024).contains(&self.tile) || self.overlap < 1 {
            return Err(LimitError::InvalidArgument);
        }
        if limits::checked_mul(self.overlap, 2)? >= self.tile {
            return Err(LimitError::InvalidArgument);
        }
        if !self.factor.is_finite() || self.factor < 1.0 || !self.cull.is_finite() {
            return Err(LimitError::InvalidArgument);
        }
        validate_model_file_name(self.model)?;
        if let Some(onnx) = self.onnx {
            validate_model_file_name(onnx)?;
        }
        // Refiner input has 12 planes and output 4 planes at tile x tile.
        limits::check_model_tensor(12, self.tile, self.tile)?;
        limits::check_model_tensor(4, self.tile, self.tile)?;
        Ok(())
    }
}

impl PartModelDescription<'_> {
    /// Same ranges as Swift `PartModelDescription.validate`, with the added
    /// part-count and model-tensor limits.
    pub fn validate(&self) -> Result<(), LimitError> {
        if self.format != 1 {
            return Err(LimitError::InvalidArgument);
        }
        if !(256..=4096).contains(&self.canvas_long_side)
            || !(1..=256).contains(&self.canvas_multiple)
        {
            return Err(LimitError::InvalidArgument);
        }
        self.body.validate()?;
        self.head.validate()?;
        if !self.body.tags.contains(&HEAD_PART_TAG) {
            return Err(LimitError::InvalidArgument);
        }
        self.refiner.validate()?;
        let total_parts = limits::check_part_counts(self.body.tags.len(), self.head.tags.len())?;
        if self.draw_order.len() > total_parts {
            return Err(LimitError::InvalidArgument);
        }
        let mut tags = HashSet::with_capacity(total_parts);
        for tag in self.body.tags.iter().chain(self.head.tags.iter()) {
            if !tags.insert(*tag) {
                return Err(LimitError::InvalidArgument);
            }
        }
        let mut ordered = HashSet::with_capacity(self.draw_order.len());
        for tag in self.draw_order {
            if !tags.contains(tag) || !ordered.insert(*tag) {
                return Err(LimitError::InvalidArgument);
            }
        }
        Ok(())
    }
}
