//! Conversation, settings and text handling support for Castor (phase 5).
//!
//! The preparation step provides shared limits and the text table foundation.
//! Module kernels (wave decoding, model names, feeling tokens, settings,
//! reply parsing, sentence streaming, speech segmentation, alignment, local
//! chat and agent bridges) are added separately and stay off by default until
//! their comparisons pass.

pub mod agent;
mod alloc;
pub mod agent_routing;
pub mod ai_alignment;
pub mod claude_bridge;
pub mod codex_server;
mod canonical;
mod canonical_tables;
mod space_tables;
pub mod desktop_preferences;
pub mod feeling;
pub mod http;
pub mod limits;
pub mod net;
pub mod model_names;
pub mod reply_parse;
pub mod sentence_stream;
pub mod speech_segments;
pub mod text;
mod text_tables;
pub mod wave;
pub mod websocket;

#[cfg(test)]
mod agent_tests;

#[cfg(test)]
mod text_tests;

#[cfg(test)]
mod transport_tests;

#[cfg(test)]
mod tests;
