#ifndef CASTOR_INSTALL_H
#define CASTOR_INSTALL_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Shared limits for install, package verification and in-app setup. They
   mirror PackageZIP, the download manifest checks and InAppSetup. */
#define CASTOR_INSTALL_MAX_ARCHIVE_BYTES ((uint64_t)2 * 1024 * 1024 * 1024)
#define CASTOR_INSTALL_MAX_EXPANDED_BYTES ((uint64_t)4 * 1024 * 1024 * 1024)
#define CASTOR_INSTALL_MAX_ENTRIES 65534u
#define CASTOR_INSTALL_MAX_FILES 20000u
#define CASTOR_INSTALL_MAX_PATH_BYTES 1024u
#define CASTOR_INSTALL_MAX_REQUEST_BYTES 8192u
#define CASTOR_INSTALL_REQUEST_LIFETIME_SECONDS 60u

/* Kernel status codes (ABI 19). 0 is success; 1/2/3 are invalid argument,
   invalid state and internal/allocation failure; 4 means the package, ZIP or
   file is refused (Swift throws its existing error and counts no fallback);
   5 is a Rust limit (Swift records one fallback and retries in Swift); 6
   means Rust leaves this input to Swift (non-ASCII ZIP names or version
   strings) and Swift runs its own implementation without counting a fallback. */
#define CASTOR_INSTALL_OK 0
#define CASTOR_INSTALL_INVALID_ARGUMENT 1
#define CASTOR_INSTALL_INVALID_STATE 2
#define CASTOR_INSTALL_INTERNAL_ERROR 3
#define CASTOR_INSTALL_INVALID 4
#define CASTOR_INSTALL_LIMIT 5
#define CASTOR_INSTALL_DELEGATE 6
#define CASTOR_INSTALL_LINK_REFUSED 7
#define CASTOR_INSTALL_LAYOUT_NOT_SELECTED 8
#define CASTOR_INSTALL_LAYOUT_OCCUPIED 9

/* Reusable state for install-flow kernels. Handles use the same poison rule
   as other core handles. The OS lock (`castor_install_lock`) is always held
   by the Swift host across calls into Rust; Rust never acquires its own lock. */
typedef struct CastorInstallHandle CastorInstallHandle;

/// Checks a downloaded archive size against the 2 GiB limit. Returns 0 on
/// success and 1 (invalid argument) when over the limit.
int32_t castor_install_check_archive_size(uint64_t byte_length);

/// Checks an in-app setup request or status file size against the 8 KiB
/// limit. Returns 0 on success and 1 (invalid argument) when over the limit.
int32_t castor_install_check_request_size(size_t byte_length);

/* Result blobs are owned by Rust and released with the result-free export
   below, passing the exact length written by the call. Failures leave output
   parameters untouched. */

/// SHA-256 of one byte buffer (at most 2 GiB) as a `CSHA` v1 blob:
/// magic "CSHA", u32 little-endian version 1, 64 lowercase ASCII hex bytes.
int32_t castor_install_sha256_data(const uint8_t *data, size_t data_length,
                                   uint8_t **out_blob, size_t *out_length);

/// SHA-256 of one file, read in 64 KiB chunks, as a `CSHA` v1 blob. File I/O
/// failures return CASTOR_INSTALL_INVALID so Swift can reopen the file and
/// throw its own error.
int32_t castor_install_sha256_file(const uint8_t *path, size_t path_length,
                                   uint8_t **out_blob, size_t *out_length);

/// Validates one in-memory package ZIP against PackageZIP.validate.
/// Platform is one of macos_arm64, macos_x86_64, windows_x86_64. Component is
/// 0 app, 1 NeuralTTS, 2 Feelings, 3 SeeThrough, 4 Depth. Returns
/// CASTOR_INSTALL_OK, CASTOR_INSTALL_INVALID, CASTOR_INSTALL_DELEGATE (any
/// non-ASCII filename: Hand to Swift) or a limit/allocation/argument status.
int32_t castor_install_zip_validate(const uint8_t *data, size_t data_length,
                                    const uint8_t *platform, size_t platform_length,
                                    uint32_t component);

/// Runs the manifest package/URL check on one packed `CPKG` v1 request (see
/// `castor_install::package::package_check` for the field layout). Returns
/// CASTOR_INSTALL_OK when accepted, CASTOR_INSTALL_INVALID for the same
/// refusal as Swift's invalidManifest, or a limit/allocation/argument status.
int32_t castor_install_package_check(const uint8_t *request, size_t request_length);

/// Compares ASCII version strings like InAppSetup.isNewer, writing 1 to
/// out_newer when tag is newer and 0 otherwise. Non-ASCII strings return
/// CASTOR_INSTALL_DELEGATE without writing out_newer.
int32_t castor_install_version_newer(const uint8_t *tag, size_t tag_length,
                                     const uint8_t *than, size_t than_length,
                                     uint8_t *out_newer);

/// Formats an ASCII version tag like InAppSetup.displayName into a `CVSN` v1
/// blob: magic "CVSN", u32 little-endian version 1, UTF-8 text. Non-ASCII
/// input returns CASTOR_INSTALL_DELEGATE and leaves outputs untouched.
int32_t castor_install_version_display_name(const uint8_t *version_data,
                                             size_t version_length,
                                             uint8_t **out_blob,
                                             size_t *out_length);

/// Releases a result blob returned by an install kernel. blob_length must be
/// the length written by that call.
void castor_install_result_free(uint8_t *blob, size_t blob_length);

/// Streams one package ZIP from archive_path into destination_path (a package
/// that passed zip_validate, or the same archive during comparison). The
/// destination must be absent (Rust creates it and removes it again on
/// failure) or an empty real directory. Regular files and directories only;
/// declared sizes are budgeted, CRC-32 and size are verified, permissions are
/// the recorded lower 9 bits, and no existing file is overwritten. Returns
/// CASTOR_INSTALL_OK on success; CASTOR_INSTALL_DELEGATE without writing when
/// a filename is not ASCII; CASTOR_INSTALL_INVALID after removing everything
/// written when the archive is corrupt, unsafe, or fails CRC/size checks;
/// CASTOR_INSTALL_INVALID_STATE when the destination is not an empty real
/// directory; and limit/allocation/argument statuses for Rust-side failures.
int32_t castor_install_zip_extract(const uint8_t *archive_path,
                                   size_t archive_path_length,
                                   const uint8_t *destination_path,
                                   size_t destination_path_length);

/* Install-flow session API (ABI 21). One handle carries one active install
   or prune session; it uses the same poison rule as other core handles
   (a panic poisons the handle and frees its stage cleanup guard on destroy).
   Swift holds castor_install_lock across every mutating call and passes
   lock_held = 1. Actions are CACT v1 blobs:

     magic "CACT" | u32 version (1) | u8 tag | payload

   Tags (1..15): DoneInstall (u32 len + record JSON), DoneCount (u64),
   DoneVoid, DoneSelected (u8 present + u32 len + JSON), DoneBool (u8),
   Error (u8 kind), Cancelled, CheckCancellation, Download (u32 url len + url
   + u32 path len + path), Extract (archive + destination paths), Stamp
   (path), Progress (u8 code + i64 received + i64 total), ValidateZip (path +
   platform + u8 component), Trash (path), Delegate. Error kinds: 0
   invalidManifest, 1 integrity, 2 missingApp, 3 existing, 4 busy, 5
   ZIPError.invalid, 6 callback error, 7 notSelected, 8 occupied. Progress
   codes: 0 downloading, 1 verifying, 2 extracting, 3 reusing, 4 finishing,
   5 fetch complete (Swift reports downloading(total) then verifying).

   Swift resumes a flow with an event: 0 ok, 1 caller cancellation
   (CancellationError / Task cancelled), 2 URLError.cancelled, 3
   InstallError.downloadFailed(0), 4 other downloadFailed status, 5 other
   URLError, 6 other callback error, 7 ZIP validation refused. */
int32_t castor_install_handle_create(CastorInstallHandle **out_handle);

/// Frees an install-flow handle even when poisoned. Dropping an active
/// install session removes its stage folder (partial work).
void castor_install_handle_free(CastorInstallHandle *handle);

/// Starts DesktopInstaller.install from one JSON request. Returns 0 and an
/// action blob, or a kernel status (1/2/3/4/5) on malformed input or a
/// Rust-side failure (Swift records one fallback and restarts in Swift).
int32_t castor_install_flow_install(CastorInstallHandle *handle, uint8_t lock_held,
                                    const uint8_t *request, size_t request_length,
                                    uint8_t **out_blob, size_t *out_length);

/// Starts DesktopInstaller.pruneOldVersions (lock held). Emits Trash actions
/// and ends with DoneCount; a malformed record may return a Delegate action.
int32_t castor_install_flow_prune(CastorInstallHandle *handle, uint8_t lock_held,
                                  const uint8_t *root, size_t root_length,
                                  uint8_t **out_blob, size_t *out_length);

/// Resumes the active install or prune flow with Swift's event code.
int32_t castor_install_flow_resume(CastorInstallHandle *handle, uint8_t lock_held,
                                   uint32_t event, uint8_t **out_blob,
                                   size_t *out_length);

/// Runs DesktopInstaller.uninstall (lock held). Returns a DoneVoid/Error
/// action blob, or CASTOR_INSTALL_DELEGATE when Swift must run its own
/// implementation to reproduce a record read/decode error without counting a
/// fallback.
int32_t castor_install_flow_uninstall(CastorInstallHandle *handle, uint8_t lock_held,
                                      const uint8_t *root, size_t root_length,
                                      uint8_t **out_blob, size_t *out_length);

/* B-4 in-app setup records (ABI 22). Request/status JSON is produced and
   consumed by Swift's Codable types; Rust validates the fields, writes the
   files atomically, enforces the 8 KiB / 60 s / 0700 / no-symlink rules and
   returns "CIRQ"/"CIRS" v1 blobs: magic, u32 version 1, u8 present, and when
   present u32 JSON length + UTF-8 JSON. Statuses: 0 ok, 1 invalid argument,
   2 invalid state, 3 internal/allocation, 4 invalid input, 5 limit, 6 let
   Swift reproduce its Foundation error, 7 symlink refused (Swift throws
   CocoaError.fileWriteInvalidFileName). */
int32_t castor_install_inapp_submit(const uint8_t *request, size_t request_length,
                                    const uint8_t *directory, size_t directory_length);
int32_t castor_install_inapp_withdraw(const uint8_t *directory, size_t directory_length);
int32_t castor_install_inapp_take_request(const uint8_t *directory, size_t directory_length,
                                          double now_reference, uint8_t **out_blob,
                                          size_t *out_length);
int32_t castor_install_inapp_report(const uint8_t *status, size_t status_length,
                                    const uint8_t *directory, size_t directory_length);
int32_t castor_install_inapp_status(const uint8_t *id, size_t id_length,
                                    const uint8_t *directory, size_t directory_length,
                                    uint8_t **out_blob, size_t *out_length);
int32_t castor_install_inapp_cancel(const uint8_t *id, size_t id_length,
                                    const uint8_t *directory, size_t directory_length);
int32_t castor_install_inapp_is_cancelled(const uint8_t *id, size_t id_length,
                                          const uint8_t *directory, size_t directory_length,
                                          uint8_t *out_cancelled);
int32_t castor_install_inapp_clear_cancel(const uint8_t *id, size_t id_length,
                                          const uint8_t *directory, size_t directory_length);

/* B-5 install layout (ABI 23). Link/remove requests are JSON:
   {"app":{"folder":"...","component":code},"root":"...","launch_folder":"...",
    "legacy_roots":["..."]}; component 0 app, 1..4 helpers. Retire requests:
   {"legacy_root":"...","root":"...","component":code,"empty_folders":["..."]}.
   Statuses: 0 ok, 4 invalid selection record, 6 let Swift reproduce its exact
   error (no fallback), 8 not selected, 9 occupied, plus kernel statuses. */
int32_t castor_install_layout_selected_root(const uint8_t *root, size_t root_length,
                                            const uint8_t *legacy_root, size_t legacy_root_length,
                                            uint8_t *out_legacy);
int32_t castor_install_layout_link(const uint8_t *request, size_t request_length);
int32_t castor_install_layout_remove(const uint8_t *request, size_t request_length);
int32_t castor_install_flow_retire(CastorInstallHandle *handle, uint8_t lock_held,
                                   const uint8_t *request, size_t request_length,
                                   uint8_t **out_blob, size_t *out_length);

/* B-6 model files (ABI 24). Swift reads environment variables and passes
   candidate folders. validate returns a CMDV v1 blob: magic/version + u8
   outcome (0 valid, 1 invalid + u32 UTF-8 reason length + reason text, 2 let
   Swift reproduce exact read/JSON-decoding errors). locate returns a CMLC v1
   blob: magic/version + u8 found + (if found) u32 index into the candidate
   array. kind: 0 parts.json, 1 depth.json, 2 feelings.json; runtime: 0 Core ML,
   1 ONNX. Non-zero statuses are Rust-side kernel failures (Swift records one
   fallback and uses its Swift implementation). */
int32_t castor_install_models_validate(uint8_t kind, const uint8_t *directory,
                                       size_t directory_length,
                                       uint8_t **out_blob, size_t *out_length);
int32_t castor_install_models_locate(uint8_t kind, const uint8_t *candidates,
                                     size_t candidates_length, uint8_t runtime,
                                     uint8_t **out_blob, size_t *out_length);

#ifdef __cplusplus
}
#endif

#endif
