#if CASTOR_RUST_CORE
import CCastorCore

/// Checks that the C headers Swift compiled against describe the same ABI as
/// the linked Rust static library. The archive is not tracked by Git, so a
/// stale `libcastor_core.a` / `castor_core.lib` can otherwise survive a pull.
public enum CoreABIVersion {
    /// ABI revision declared by `castor_core.h`.
    public static let header: UInt32 = UInt32(CASTOR_CORE_ABI_VERSION)
    /// ABI revision reported by the linked static library.
    public static var linked: UInt32 { castor_core_abi_version() }
    /// True when headers and archive agree.
    public static var matches: Bool { header == linked }
}
#endif
