//! Conversation, settings and text handling support for Castor (phase 5).
//!
//! The preparation step provides shared limits and the text table foundation.
//! Module kernels (wave decoding, model names, feeling tokens, settings,
//! reply parsing, sentence streaming, speech segmentation, alignment, local
//! chat and agent bridges) are added separately and stay off by default until
//! their comparisons pass.

pub mod limits;

#[cfg(test)]
mod tests;
