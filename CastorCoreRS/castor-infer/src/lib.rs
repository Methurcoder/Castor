//! Inference preprocessing and postprocessing for Castor (phase 4).
//!
//! The networks themselves stay on the platform (Core ML on macOS, ONNX
//! Runtime on Windows). This crate holds the shared calculations around
//! them. The shared limits, `PartModelDescription` range checks and the
//! segmentation kernel are here; the face, part, depth and parallax kernels
//! are added separately.

pub mod description;
pub mod face;
pub mod limits;
pub mod part;
pub mod part_depth;
pub mod part_parallax;
pub mod part_repair;
pub mod resampler;
pub mod segmentation;

#[cfg(test)]
mod tests;
