#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import CCastorCore
import CStbImage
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
    /// Per-frame scratch for refined pinch meshes; only those parts use it.
    private var refinedUvs: [Float] = []
    private var refinedIndices: [UInt32] = []
    private var refinedLight: [Float] = []
    #if DEBUG
    /// Test hook (Debug builds only): fail the next render once, as a caught
    /// panic on the Rust handle would, so PetPlayer's Swift fallback runs.
    var debugFailNextRender = false
    #endif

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

    /// Alpha at normalized texture coordinates `u`, `v` (0...1), sampled the
    /// same way as `PetPlayer.contact` (and the rasterizer). nil when the part
    /// has no texture or the core reports an error; the caller treats both as 0.
    func alpha(at id: String, u: Float, v: Float) -> Float? {
        guard let texture = textures[id] else { return nil }
        var value: Float = 0
        guard castor_raster_texture_alpha(texture, u, v, &value) == Int32(CASTOR_GIF_OK) else { return nil }
        RustCoreActivity.recordRust(.raster)
        return value
    }

    private enum TextureResult {
        case texture(OpaquePointer)
        /// The PNG itself cannot be decoded; skip that part like Swift does.
        case unreadable
        /// Rust rejected the texture (including a caught panic); switch to Swift.
        case failed
    }

    /// Decodes one PNG to straight RGBA8 with stb_image and builds its
    /// premultiplied float texture in Rust, the same peak shape as the Swift
    /// path (raw RGBA8 plus one float buffer, no Swift float array).
    private static func makeTexture(png: Data) -> TextureResult {
        var width: Int32 = 0
        var height: Int32 = 0
        var channels: Int32 = 0
        let decoded: UnsafeMutablePointer<UInt8>? = png.withUnsafeBytes { raw in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return nil }
            return stbi_load_from_memory(base, Int32(raw.count), &width, &height, &channels, 4)
        }
        guard let decoded, width > 0, height > 0 else { return .unreadable }
        defer { stbi_image_free(decoded) }
        var texture: OpaquePointer?
        let status = castor_raster_texture_create_rgba8(
            UInt32(width), UInt32(height), decoded, Int(width) * Int(height) * 4, &texture)
        guard status == Int32(CASTOR_GIF_OK), let texture else { return .failed }
        return .texture(texture)
    }

    /// Decodes each PNG (Swift, stb_image) and reduces it in Rust. Returns
    /// false when the core reports an error (including a caught panic); the
    /// caller then switches the player to the Swift rasterizer. An unreadable
    /// PNG only skips that part, matching the Swift rasterizer.
    func prepareTextures(pngs: [String: Data], factor: Int) -> Bool {
        releaseTextures()
        for (id, png) in pngs {
            let full: OpaquePointer
            switch Self.makeTexture(png: png) {
            case .unreadable:
                continue
            case .failed:
                releaseTextures()
                return false
            case let .texture(texture):
                full = texture
            }
            if factor <= 1 {
                // `PetTexture.reduced(by: 1)` returns the same texture; keep the
                // full one instead of allocating a second copy in Rust.
                textures[id] = full
                continue
            }
            var reduced: OpaquePointer?
            let reducedStatus = castor_raster_texture_reduced(full, UInt32(factor), &reduced)
            castor_raster_texture_destroy(full)
            guard reducedStatus == Int32(CASTOR_GIF_OK), let reduced else {
                releaseTextures()
                return false
            }
            textures[id] = reduced
        }
        RustCoreActivity.recordRust(.raster)
        return true
    }

    /// Returns false when the core reports an error (including a caught panic).
    func render(parts: [AvatarPart], projected: [String: [SIMD3<Float>]],
                refined: [String: SurfacePatch.Mesh], parameters: [ParameterID: Float],
                usesDepth: Bool, viewOpacity: Float, into canvas: inout PetCanvas) -> Bool {
        #if DEBUG
        if debugFailNextRender {
            debugFailNextRender = false
            return false
        }
        #endif
        screen.removeAll(keepingCapacity: true)
        refinedUvs.removeAll(keepingCapacity: true)
        refinedIndices.removeAll(keepingCapacity: true)
        refinedLight.removeAll(keepingCapacity: true)
        var layout: [(texture: OpaquePointer, opacity: Float, screenOffset: Int, vertexCount: Int,
                      refined: Bool, uvOffset: Int, uvCount: Int, indexOffset: Int, indexCount: Int,
                      lightOffset: Int, lightCount: Int)] = []
        for part in parts {
            guard let texture = textures[part.id], let points = projected[part.id] else { continue }
            let opacity = BlinkFade.opacity(base: part.opacity, parameter: BlinkFade.parameter(for: part),
                                            parameters: parameters)
            if let mesh = refined[part.id] {
                layout.append((texture, opacity, screen.count / 3, points.count, true,
                               refinedUvs.count / 2, mesh.uvs.count,
                               refinedIndices.count, mesh.indices.count,
                               refinedLight.count, mesh.light.count))
                for uv in mesh.uvs { refinedUvs.append(uv.x); refinedUvs.append(uv.y) }
                refinedIndices.append(contentsOf: mesh.indices)
                refinedLight.append(contentsOf: mesh.light)
            } else {
                guard let span = spans[part.id] else { continue }
                layout.append((texture, opacity, screen.count / 3, points.count, false,
                               span.uvOffset, span.uvCount, span.indexOffset, span.indexCount, 0, 0))
            }
            for p in points { screen.append(p.x); screen.append(p.y); screen.append(p.z) }
        }
        let width = canvas.width, height = canvas.height
        let status: Int32 = screen.withUnsafeBufferPointer { screenBuffer in
            uvs.withUnsafeBufferPointer { uvBuffer in
                indices.withUnsafeBufferPointer { indexBuffer in
                    refinedUvs.withUnsafeBufferPointer { refinedUvBuffer in
                        refinedIndices.withUnsafeBufferPointer { refinedIndexBuffer in
                            refinedLight.withUnsafeBufferPointer { refinedLightBuffer in
                                let screenBase = screenBuffer.baseAddress
                                let uvBase = uvBuffer.baseAddress
                                let indexBase = indexBuffer.baseAddress
                                let refinedUvBase = refinedUvBuffer.baseAddress
                                let refinedIndexBase = refinedIndexBuffer.baseAddress
                                let refinedLightBase = refinedLightBuffer.baseAddress
                                let rasterParts = layout.map { item in
                                    CastorRasterPart(
                                        texture: item.texture,
                                        opacity: item.opacity,
                                        screen_xyz: screenBase.map { $0 + item.screenOffset * 3 },
                                        vertex_count: item.vertexCount,
                                        uvs: (item.refined ? refinedUvBase : uvBase).map { $0 + item.uvOffset * 2 },
                                        uv_count: item.uvCount,
                                        indices: (item.refined ? refinedIndexBase : indexBase).map { $0 + item.indexOffset },
                                        index_count: item.indexCount,
                                        light: item.refined ? refinedLightBase.map { $0 + item.lightOffset } : nil,
                                        light_count: item.refined ? item.lightCount : 0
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
                }
            }
        }
        guard status == Int32(CASTOR_GIF_OK) else {
            for i in canvas.bgra.indices { canvas.bgra[i] = 0 }
            return false
        }
        RustCoreActivity.recordRust(.raster)
        return true
    }
}
#endif
