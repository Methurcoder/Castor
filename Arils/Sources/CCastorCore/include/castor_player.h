#ifndef CASTOR_PLAYER_H
#define CASTOR_PLAYER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Rig deformation (DeformationEvaluator3D) built from the little-endian
/// version-2 rig blob written by Swift (RustDeformation.swift). Older blob
/// versions and malformed blobs are rejected with an invalid-argument status.
typedef struct CastorDeformer CastorDeformer;

int32_t castor_deformer_create(const uint8_t *blob, size_t blob_length, CastorDeformer **out_deformer);
void castor_deformer_destroy(CastorDeformer *deformer);
/// Total vertex count over all parts.
size_t castor_deformer_vertex_count(const CastorDeformer *deformer);
/// `values`: one float per parameter-table entry, NaN = absent. Writes x, y,
/// depth per vertex, parts in rig order, into `out_xyz`.
int32_t castor_deformer_evaluate(const CastorDeformer *deformer, const float *values, size_t value_count,
                                 float *out_xyz, size_t out_length);

#ifdef __cplusplus
}
#endif

#endif
