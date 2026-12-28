//! Install, update and package verification support for Castor (phase 5).
//!
//! The preparation step provides shared limits and the install-lock contract.
//! Package checks, ZIP extraction, install flow, in-app records, layout and
//! model-file kernels are added separately and stay off by default until their
//! comparisons pass.

pub mod archive;
pub mod hash;
pub mod in_app;
pub mod install_flow;
pub mod layout;
pub mod models;
pub mod limits;
pub mod lock;
pub mod package;
pub mod version;
pub mod zip;

pub(crate) mod fsutil;
pub(crate) mod json_support;
pub mod record;

#[cfg(test)]
mod tests;
