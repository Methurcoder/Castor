//! Character-creation image processing shared by macOS and Windows.
//!
//! Ports of `Arils/Sources/ArilsRigPortable`. Each function keeps the Swift
//! floating-point order so both backends produce identical bytes.

pub mod depth;
pub mod face;
pub mod following_hair;
pub mod hole_filler;
pub mod image;
pub mod integrity;
pub mod layers;
pub mod mascot;
pub mod matte;
pub mod plan;
pub mod pose_sweep;
pub mod pupil;
pub mod side_hair;
pub mod review;
pub mod mask_fusion;
pub mod mask_refinement;
pub mod subject_mask;
