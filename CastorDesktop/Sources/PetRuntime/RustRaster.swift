#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import CCastorCore
import Foundation

/// Owner of the Rust rasterizer and the part textures it draws
/// (CastorCoreRS/castor-raster). PetPlayer decides placement, motion and
/// projection; this class only turns projected meshes into BGRA pixels.
final class RustRaster {
    private let rasterizer: OpaquePointer
    private var textures: [String: OpaquePointer] = [:]
    /// UVs and triangle indices never change, so they are flattened once.
    private let uvs: [Float]
    private let indices: [UInt32]
    private let spans: [String: (uvOffset: Int, uvCount: Int, indexOffset: Int, indexCount: Int)]
    private var screen: [Float] = []

    init?(parts: [AvatarPart]) {
        var created: OpaquePointer?
        guard castor_rasterizer_create(&created) == Int32(CASTOR_GIF_OK), let created else { return nil }
        rasterizer = created
        var uvs: [Float] = [], indices: [UInt32] = []
        var spans: [String: (Int, Int, Int, Int)] = [:]
        for part in parts where spans[part.id] == nil {
            spans[part.id] = (uvs.count / 2, part.mesh.uvs.count, indices.count, part.mesh.indices.count)
            for uv in part.mesh.uvs { uvs.append(uv.x); uvs.append(uv.y) }
            indices.append(contentsOf: part.mesh.indices)
        }
        self.uvs = uvs
        self.indices = indices
        self.spans = spans.mapValues { (uvOffset: $0.0, uvCount: $0.1, indexOffset: $0.2, indexCount: $0.3) }
    }

    deinit {
        releaseTextures()
        castor_rasterizer_destroy(rasterizer)
    }

    private func releaseTextures() {
        for handle in textures.values { castor_raster_texture_destroy(handle) }
        textures = [:]
    }

    func hasTexture(_ id: String) -> Bool { textures[id] != nil }
    var hasAnyTexture: Bool { !textures.isEmpty }

    /// Decodes each PNG (Swift, stb_image) and reduces it in Rust. Returns
    /// false when the core reports an error (including a caught panic); the
    /// caller then switches the player to the Swift rasterizer.
    func prepareTextures(pngs: [String: Data], factor: Int) -> Bool {
        releaseTextures()
        for (id, png) in pngs {
            guard let decoded = PetTexture(png: png) else { continue }
            var full: OpaquePointer?
            let status = decoded.pixels.withUnsafeBufferPointer {
                castor_raster_texture_create(UInt32(decoded.width), UInt32(decoded.height), $0.baseAddress, $0.count, &full)
            }
            guard status == Int32(CASTOR_GIF_OK), let full else {
                releaseTextures()
                return false
            }
            var reduced: OpaquePointer?
            let reducedStatus = castor_raster_texture_reduced(full, UInt32(max(1, factor)), &reduced)
            castor_raster_texture_destroy(full)
            guard reducedStatus == Int32(CASTOR_GIF_OK), let reduced else {
                releaseTextures()
                return false
            }
            textures[id] = reduced
        }
        return true
    }

    /// Returns false when the core reports an error (including a caught panic).
    func render(parts: [AvatarPart], projected: [String: [SIMD3<Float>]], usesDepth: Bool,
                viewOpacity: Float, into canvas: inout PetCanvas) -> Bool {
        screen.removeAll(keepingCapacity: true)
        var layout: [(texture: OpaquePointer, opacity: Float, screenOffset: Int, vertexCount: Int,
                      uvOffset: Int, uvCount: Int, indexOffset: Int, indexCount: Int)] = []
        for part in parts {
            guard let texture = textures[part.id], let points = projected[part.id], let span = spans[part.id] else { continue }
            layout.append((texture, part.opacity, screen.count / 3, points.count,
                           span.uvOffset, span.uvCount, span.indexOffset, span.indexCount))
            for p in points { screen.append(p.x); screen.append(p.y); screen.append(p.z) }
        }
        let width = canvas.width, height = canvas.height
        let status: Int32 = screen.withUnsafeBufferPointer { screenBuffer in
            uvs.withUnsafeBufferPointer { uvBuffer in
                indices.withUnsafeBufferPointer { indexBuffer in
                    let rasterParts = layout.map { item in
                        CastorRasterPart(
                            texture: item.texture,
                            opacity: item.opacity,
                            screen_xyz: screenBuffer.baseAddress.map { $0 + item.screenOffset * 3 },
                            vertex_count: item.vertexCount,
                            uvs: uvBuffer.baseAddress.map { $0 + item.uvOffset * 2 },
                            uv_count: item.uvCount,
                            indices: indexBuffer.baseAddress.map { $0 + item.indexOffset },
                            index_count: item.indexCount
                        )
                    }
                    return rasterParts.withUnsafeBufferPointer { partBuffer in
                        canvas.bgra.withUnsafeMutableBufferPointer { out in
                            castor_rasterizer_render(
                                rasterizer, UInt32(width), UInt32(height),
                                partBuffer.baseAddress, partBuffer.count,
                                usesDepth ? 1 : 0, viewOpacity,
                                RenderProjectionContract.opaqueAlphaThreshold,
                                RenderProjectionContract.minimumVisibleAlpha,
                                out.baseAddress, out.count
                            )
                        }
                    }
                }
            }
        }
        guard status == Int32(CASTOR_GIF_OK) else {
            for i in canvas.bgra.indices { canvas.bgra[i] = 0 }
            return false
        }
        return true
    }
}
#endif
