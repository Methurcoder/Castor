#ifndef CASTOR_CORE_H
#define CASTOR_CORE_H

/* Umbrella header for the single Rust static library (castor_core). */
#include "castor_gif.h"
#include "castor_raster.h"
#include "castor_rig.h"
#include "castor_motion.h"
#include "castor_player.h"
#include "castor_surface.h"
#include "castor_format.h"
#include "castor_infer.h"
#include "castor_conversation.h"
#include "castor_install.h"

#define CASTOR_CORE_ABI_VERSION 27

#ifdef __cplusplus
extern "C" {
#endif

/// Static, NUL-terminated version string of the core; do not free.
const uint8_t *castor_core_version(void);

/// ABI revision implemented by the linked library; matches CASTOR_CORE_ABI_VERSION.
uint32_t castor_core_abi_version(void);

/// Sets whether the calling Swift binary uses unoptimized Debug math (1) or
/// optimized Release math (0) for fused sin/cos pairs. Optional; the static
/// library defaults to optimized Swift behavior.
void castor_core_set_swift_debug_math(uint8_t enabled);

#ifdef __cplusplus
}
#endif

#endif
