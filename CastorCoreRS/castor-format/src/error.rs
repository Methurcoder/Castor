//! Error kinds reported by the archive reader and encoder.

/// Why an archive could not be read or encoded.
///
/// `Malformed` and `Limit` are input problems (the caller falls back to the
/// Swift reader); `Allocation` is an internal resource failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    /// The input is not a well-formed binary plist or avatar archive, or uses
    /// an unknown kind / operation / enum value.
    Malformed(&'static str),
    /// The input exceeds a structural or result-size safety limit.
    Limit(&'static str),
    /// A fallible allocation (`try_reserve`) failed.
    Allocation,
}

impl FormatError {
    pub fn is_allocation(self) -> bool {
        matches!(self, FormatError::Allocation)
    }
}

pub(crate) type Result<T> = core::result::Result<T, FormatError>;

pub(crate) fn malformed<T>(reason: &'static str) -> Result<T> {
    Err(FormatError::Malformed(reason))
}
