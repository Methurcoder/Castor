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

/* Reusable state for install-flow kernels. The preparation step only reserves
   the opaque handle; create/destroy and module entry points are added together
   with the kernels. Handles use the same poison rule as other core handles.
   The OS lock (`castor_install_lock`) is always held by the Swift host across
   calls into Rust; Rust never acquires its own lock. */
typedef struct CastorInstallHandle CastorInstallHandle;

/// Checks a downloaded archive size against the 2 GiB limit. Returns 0 on
/// success and 1 (invalid argument) when over the limit.
int32_t castor_install_check_archive_size(uint64_t byte_length);

/// Checks an in-app setup request or status file size against the 8 KiB
/// limit. Returns 0 on success and 1 (invalid argument) when over the limit.
int32_t castor_install_check_request_size(size_t byte_length);

#ifdef __cplusplus
}
#endif

#endif
