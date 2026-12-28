//! Install, update and package verification support for Castor (phase 5).
//!
//! The preparation step provides shared limits and the install-lock contract.
//! Package checks, ZIP extraction, install flow, in-app records, layout and
//! model-file kernels are added separately and stay off by default until their
//! comparisons pass.

pub mod limits;
pub mod lock;

#[cfg(test)]
mod tests;
