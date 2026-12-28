//! Inference preprocessing and postprocessing for Castor (phase 4).
//!
//! The networks themselves stay on the platform (Core ML on macOS, ONNX
//! Runtime on Windows). This crate holds the shared calculations around
//! them. The preparation step provides the shared limits and the
//! `PartModelDescription` range checks; the segmentation, face, part, depth
//! and parallax kernels are added separately.

pub mod description;
pub mod limits;

#[cfg(test)]
mod tests;
