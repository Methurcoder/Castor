#ifndef CASTOR_CORE_H
#define CASTOR_CORE_H

/* Umbrella header for the single Rust static library (castor_core). */
#include "castor_gif.h"
#include "castor_raster.h"
#include "castor_rig.h"
#include "castor_motion.h"
#include "castor_player.h"

#define CASTOR_CORE_ABI_VERSION 1

#ifdef __cplusplus
extern "C" {
#endif

/// Static, NUL-terminated version string of the core; do not free.
const uint8_t *castor_core_version(void);

/// ABI revision implemented by the linked library; matches CASTOR_CORE_ABI_VERSION.
uint32_t castor_core_abi_version(void);

#ifdef __cplusplus
}
#endif

#endif
