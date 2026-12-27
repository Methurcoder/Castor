import Foundation
#if canImport(simd)
import simd
#endif

import ArilsCore
#if CASTOR_RUST_CORE
import CCastorCore
#endif

/// Geometry and coverage regressions measured for one evaluated rig pose.
///
/// Area values are fractions of the fixed-resolution coverage canvas (0...1),
/// which makes thresholds independent of the source artwork resolution.
public struct RigIntegrityMetrics: Codable, Equatable, Sendable {
    public var meshInversionCount: Int
    /// Vertices that cannot be projected by the renderer. This is a hard
    /// safety failure rather than a visual-quality score.
    public var nonFiniteVertexCount: Int
    public var holeArea: Float
    public var ghostArea: Float
    public var unknownExposure: Float

    public init(
        meshInversionCount: Int = 0,
        nonFiniteVertexCount: Int = 0,
        holeArea: Float = 0,
        ghostArea: Float = 0,
        unknownExposure: Float = 0
    ) {
        self.meshInversionCount = meshInversionCount
        self.nonFiniteVertexCount = nonFiniteVertexCount
        self.holeArea = holeArea
        self.ghostArea = ghostArea
        self.unknownExposure = unknownExposure
    }

    public var isFinite: Bool {
        holeArea.isFinite && ghostArea.isFinite && unknownExposure.isFinite
    }

    private enum CodingKeys: String, CodingKey {
        case meshInversionCount
        case nonFiniteVertexCount
        case holeArea
        case ghostArea
        case unknownExposure
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        meshInversionCount = try container.decode(Int.self, forKey: .meshInversionCount)
        nonFiniteVertexCount = try container.decodeIfPresent(
            Int.self,
            forKey: .nonFiniteVertexCount
        ) ?? 0
        holeArea = try container.decode(Float.self, forKey: .holeArea)
        ghostArea = try container.decode(Float.self, forKey: .ghostArea)
        unknownExposure = try container.decode(Float.self, forKey: .unknownExposure)
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(meshInversionCount, forKey: .meshInversionCount)
        try container.encode(nonFiniteVertexCount, forKey: .nonFiniteVertexCount)
        try container.encode(holeArea, forKey: .holeArea)
        try container.encode(ghostArea, forKey: .ghostArea)
        try container.encode(unknownExposure, forKey: .unknownExposure)
    }

    /// Measures a 2D evaluator result against the rig's rest geometry.
    ///
    /// `alphaCoverageByPartID` contains part-local alpha planes sampled using
    /// mesh UVs. Missing planes are treated as fully opaque, so geometry-only
    /// tests need no texture data. `unknownCoverageByPartID` marks pixels whose
    /// color was synthesized or is otherwise unsupported by the source image.
    public static func measure(
        rig: AvatarRig,
        evaluatedVertices: [String: [SIMD2<Float>]],
        referenceVertices: [String: [SIMD2<Float>]]? = nil,
        alphaCoverageByPartID: [String: FloatPlane] = [:],
        unknownCoverageByPartID: [String: FloatPlane] = [:],
        rasterResolution: Int = 256,
        backend: CoreBackend = .automatic
    ) -> RigIntegrityMetrics {
        let reference = referenceVertices
            ?? Dictionary(uniqueKeysWithValues: rig.parts.map { ($0.id, $0.mesh.vertices) })
        #if CASTOR_RUST_CORE
        if backend.runsRust(.integrity) {
            if let measured = RustIntegrity.measure(
                rig: rig, evaluated: evaluatedVertices, reference: reference, alpha: alphaCoverageByPartID,
                unknown: unknownCoverageByPartID, resolution: rasterResolution) {
                RustCoreActivity.recordRust(.integrity)
                var metrics = measured
                metrics.nonFiniteVertexCount = evaluatedVertices.values.reduce(0) { count, vertices in
                    count + vertices.filter { !$0.x.isFinite || !$0.y.isFinite }.count
                }
                return metrics
            }
            RustCoreActivity.recordFallback(.integrity)
        }
        #endif
        var metrics = RigIntegrityAnalyzer.measure(
            rig: rig,
            evaluatedVertices: evaluatedVertices,
            referenceVertices: reference,
            alphaCoverageByPartID: alphaCoverageByPartID,
            unknownCoverageByPartID: unknownCoverageByPartID,
            rasterResolution: rasterResolution
        )
        metrics.nonFiniteVertexCount = evaluatedVertices.values.reduce(0) { count, vertices in
            count + vertices.filter { !$0.x.isFinite || !$0.y.isFinite }.count
        }
        return metrics
    }

    /// Measures a projected 3D evaluator result. Integrity is evaluated in the
    /// same image plane the renderer ultimately displays.
    public static func measure(
        rig: AvatarRig,
        evaluatedVertices: [String: [SIMD3<Float>]],
        referenceVertices: [String: [SIMD3<Float>]]? = nil,
        alphaCoverageByPartID: [String: FloatPlane] = [:],
        unknownCoverageByPartID: [String: FloatPlane] = [:],
        rasterResolution: Int = 256,
        backend: CoreBackend = .automatic
    ) -> RigIntegrityMetrics {
        let projection = RenderProjectionContract(
            imageWidth: rig.imageWidth,
            imageHeight: rig.imageHeight
        )
        let reference3D = referenceVertices ?? Dictionary(uniqueKeysWithValues: rig.parts.map { part in
            let vertices = part.mesh.vertices.indices.map { index in
                let vertex = part.mesh.vertices[index]
                let depth = index < part.mesh.depths.count ? part.mesh.depths[index] : 0
                return SIMD3(vertex.x, vertex.y, depth)
            }
            return (part.id, vertices)
        })
        let projected = evaluatedVertices.mapValues { vertices in
            vertices.map { vertex in
                let value = projection.project(vertex)
                return SIMD2(value.x, value.y)
            }
        }
        let projectedReference = reference3D.mapValues { vertices in
            vertices.map { vertex in
                let value = projection.project(vertex)
                return SIMD2(value.x, value.y)
            }
        }
        var metrics = measure(
            rig: rig,
            evaluatedVertices: projected,
            referenceVertices: projectedReference,
            alphaCoverageByPartID: alphaCoverageByPartID,
            unknownCoverageByPartID: unknownCoverageByPartID,
            rasterResolution: rasterResolution,
            backend: backend
        )
        metrics.nonFiniteVertexCount = evaluatedVertices.values.reduce(0) { count, vertices in
            count + vertices.filter {
                !$0.x.isFinite || !$0.y.isFinite || !$0.z.isFinite
            }.count
        }
        return metrics
    }
}

private enum RigIntegrityAnalyzer {
    private struct CoverageCanvas {
        var width: Int
        var height: Int
        var accumulated: [Float]
        var union: [Float]
        var visibleUnknown: [Float]

        init(width: Int, height: Int) {
            self.width = width
            self.height = height
            accumulated = [Float](repeating: 0, count: width * height)
            union = [Float](repeating: 0, count: width * height)
            visibleUnknown = [Float](repeating: 0, count: width * height)
        }

        mutating func composite(partCoverage: [Float], partUnknown: [Float]) {
            guard partCoverage.count == accumulated.count,
                  partUnknown.count == accumulated.count else { return }
            for index in accumulated.indices {
                let alpha = min(max(partCoverage[index], 0), 1)
                let unknown = min(max(partUnknown[index], 0), alpha)
                accumulated[index] += alpha
                union[index] = alpha + union[index] * (1 - alpha)
                visibleUnknown[index] = unknown + visibleUnknown[index] * (1 - alpha)
            }
        }
    }

    static func measure(
        rig: AvatarRig,
        evaluatedVertices: [String: [SIMD2<Float>]],
        referenceVertices: [String: [SIMD2<Float>]],
        alphaCoverageByPartID: [String: FloatPlane],
        unknownCoverageByPartID: [String: FloatPlane],
        rasterResolution: Int
    ) -> RigIntegrityMetrics {
        let canvasSize = canvasDimensions(
            imageWidth: rig.imageWidth,
            imageHeight: rig.imageHeight,
            resolution: rasterResolution
        )
        guard canvasSize.width > 0, canvasSize.height > 0 else {
            return RigIntegrityMetrics()
        }

        let reference = rasterize(
            rig: rig,
            verticesByPartID: referenceVertices,
            alphaCoverageByPartID: alphaCoverageByPartID,
            unknownCoverageByPartID: [:],
            canvasSize: canvasSize
        )
        let evaluated = rasterize(
            rig: rig,
            verticesByPartID: evaluatedVertices,
            alphaCoverageByPartID: alphaCoverageByPartID,
            unknownCoverageByPartID: unknownCoverageByPartID,
            canvasSize: canvasSize
        )
        let pixelCount = Float(max(1, canvasSize.width * canvasSize.height))
        var holeArea: Float = 0
        var ghostArea: Float = 0
        var unknownExposure: Float = 0
        for index in reference.union.indices {
            holeArea += max(0, reference.union[index] - evaluated.union[index])
            ghostArea += max(0, evaluated.accumulated[index] - reference.accumulated[index])
            unknownExposure += evaluated.visibleUnknown[index]
        }

        return RigIntegrityMetrics(
            meshInversionCount: inversionCount(
                rig: rig,
                evaluatedVertices: evaluatedVertices,
                referenceVertices: referenceVertices
            ),
            holeArea: holeArea / pixelCount,
            ghostArea: ghostArea / pixelCount,
            unknownExposure: unknownExposure / pixelCount
        )
    }

    private static func inversionCount(
        rig: AvatarRig,
        evaluatedVertices: [String: [SIMD2<Float>]],
        referenceVertices: [String: [SIMD2<Float>]]
    ) -> Int {
        var result = 0
        for part in rig.parts {
            guard let evaluated = evaluatedVertices[part.id],
                  let reference = referenceVertices[part.id] else { continue }
            let indices = part.mesh.indices
            for offset in stride(from: 0, to: indices.count - indices.count % 3, by: 3) {
                let i0 = Int(indices[offset])
                let i1 = Int(indices[offset + 1])
                let i2 = Int(indices[offset + 2])
                guard i0 < evaluated.count, i1 < evaluated.count, i2 < evaluated.count,
                      i0 < reference.count, i1 < reference.count, i2 < reference.count else {
                    continue
                }
                let restArea = signedDoubleArea(reference[i0], reference[i1], reference[i2])
                let evaluatedArea = signedDoubleArea(evaluated[i0], evaluated[i1], evaluated[i2])
                let epsilon = max(1e-6, abs(restArea) * 1e-6)
                if abs(restArea) > epsilon, restArea * evaluatedArea < -epsilon * epsilon {
                    result += 1
                }
            }
        }
        return result
    }

    private static func rasterize(
        rig: AvatarRig,
        verticesByPartID: [String: [SIMD2<Float>]],
        alphaCoverageByPartID: [String: FloatPlane],
        unknownCoverageByPartID: [String: FloatPlane],
        canvasSize: (width: Int, height: Int)
    ) -> CoverageCanvas {
        var canvas = CoverageCanvas(width: canvasSize.width, height: canvasSize.height)
        let scale = SIMD2(
            Float(canvasSize.width) / Float(max(1, rig.imageWidth)),
            Float(canvasSize.height) / Float(max(1, rig.imageHeight))
        )

        for part in rig.partsInDrawOrder {
            guard let vertices = verticesByPartID[part.id] else { continue }
            var partCoverage = [Float](repeating: 0, count: canvasSize.width * canvasSize.height)
            var partUnknown = [Float](repeating: 0, count: canvasSize.width * canvasSize.height)
            let alphaPlane = alphaCoverageByPartID[part.id]
            let unknownPlane = unknownCoverageByPartID[part.id]
            let indices = part.mesh.indices

            for offset in stride(from: 0, to: indices.count - indices.count % 3, by: 3) {
                let i0 = Int(indices[offset])
                let i1 = Int(indices[offset + 1])
                let i2 = Int(indices[offset + 2])
                guard i0 < vertices.count, i1 < vertices.count, i2 < vertices.count,
                      i0 < part.mesh.uvs.count, i1 < part.mesh.uvs.count, i2 < part.mesh.uvs.count else {
                    continue
                }
                rasterizeTriangle(
                    points: (
                        vertices[i0] * scale,
                        vertices[i1] * scale,
                        vertices[i2] * scale
                    ),
                    uvs: (part.mesh.uvs[i0], part.mesh.uvs[i1], part.mesh.uvs[i2]),
                    opacity: part.opacity,
                    alphaPlane: alphaPlane,
                    unknownPlane: unknownPlane,
                    canvasSize: canvasSize,
                    partCoverage: &partCoverage,
                    partUnknown: &partUnknown
                )
            }
            canvas.composite(partCoverage: partCoverage, partUnknown: partUnknown)
        }
        return canvas
    }

    private static func rasterizeTriangle(
        points: (SIMD2<Float>, SIMD2<Float>, SIMD2<Float>),
        uvs: (SIMD2<Float>, SIMD2<Float>, SIMD2<Float>),
        opacity: Float,
        alphaPlane: FloatPlane?,
        unknownPlane: FloatPlane?,
        canvasSize: (width: Int, height: Int),
        partCoverage: inout [Float],
        partUnknown: inout [Float]
    ) {
        guard points.0.x.isFinite, points.0.y.isFinite,
              points.1.x.isFinite, points.1.y.isFinite,
              points.2.x.isFinite, points.2.y.isFinite,
              canvasSize.width > 0, canvasSize.height > 0 else { return }
        let area = signedDoubleArea(points.0, points.1, points.2)
        guard area.isFinite, abs(area) > 1e-7 else { return }
        // Clamp in Float space before converting to Int: a projected vertex
        // from an infinite or huge coordinate must not trap in Int(...).
        let lowerX = min(max(min(points.0.x, min(points.1.x, points.2.x)).rounded(.down), 0), Float(canvasSize.width - 1))
        let upperX = min(max(max(points.0.x, max(points.1.x, points.2.x)).rounded(.up), 0), Float(canvasSize.width - 1))
        let lowerY = min(max(min(points.0.y, min(points.1.y, points.2.y)).rounded(.down), 0), Float(canvasSize.height - 1))
        let upperY = min(max(max(points.0.y, max(points.1.y, points.2.y)).rounded(.up), 0), Float(canvasSize.height - 1))
        let minX = Int(lowerX), maxX = Int(upperX)
        let minY = Int(lowerY), maxY = Int(upperY)
        guard minX <= maxX, minY <= maxY else { return }

        for y in minY...maxY {
            for x in minX...maxX {
                let point = SIMD2(Float(x) + 0.5, Float(y) + 0.5)
                let w0 = signedDoubleArea(points.1, points.2, point) / area
                let w1 = signedDoubleArea(points.2, points.0, point) / area
                let w2 = 1 - w0 - w1
                let epsilon: Float = -1e-5
                guard w0 >= epsilon, w1 >= epsilon, w2 >= epsilon else { continue }

                let uv = uvs.0 * w0 + uvs.1 * w1 + uvs.2 * w2
                guard uv.x.isFinite, uv.y.isFinite else { continue }
                let textureAlpha = alphaPlane?.sample(u: uv.x, v: uv.y) ?? 1
                let alpha = min(max(textureAlpha * opacity, 0), 1)
                guard alpha > 0 else { continue }
                let index = y * canvasSize.width + x
                partCoverage[index] = max(partCoverage[index], alpha)
                if let unknownPlane {
                    let unknown = min(max(unknownPlane.sample(u: uv.x, v: uv.y), 0), 1)
                    partUnknown[index] = max(partUnknown[index], alpha * unknown)
                }
            }
        }
    }

    private static func canvasDimensions(
        imageWidth: Int,
        imageHeight: Int,
        resolution: Int
    ) -> (width: Int, height: Int) {
        guard imageWidth > 0, imageHeight > 0, resolution > 0 else { return (0, 0) }
        if imageWidth >= imageHeight {
            return (
                resolution,
                max(1, Int((Float(imageHeight) / Float(imageWidth) * Float(resolution)).rounded()))
            )
        }
        return (
            max(1, Int((Float(imageWidth) / Float(imageHeight) * Float(resolution)).rounded())),
            resolution
        )
    }

    @inline(__always)
    private static func signedDoubleArea(
        _ a: SIMD2<Float>,
        _ b: SIMD2<Float>,
        _ c: SIMD2<Float>
    ) -> Float {
        let ab = b - a
        let ac = c - a
        return ab.x * ac.y - ab.y * ac.x
    }
}

#if CASTOR_RUST_CORE
/// Calls castor-rig's integrity measure with every part flattened into shared buffers.
enum RustIntegrity {
    static func measure(rig: AvatarRig, evaluated: [String: [SIMD2<Float>]], reference: [String: [SIMD2<Float>]],
                        alpha: [String: FloatPlane], unknown: [String: FloatPlane], resolution: Int) -> RigIntegrityMetrics? {
        struct Span { var uv = 0, uvCount = 0, index = 0, indexCount = 0, opacity: Float = 1
            var evaluated = -1, evaluatedCount = 0, reference = -1, referenceCount = 0
            var alpha = -1, alphaWidth = 0, alphaHeight = 0, unknown = -1, unknownWidth = 0, unknownHeight = 0 }
        var uvs: [Float] = [], indices: [UInt32] = [], vertices: [Float] = [], planes: [Float] = []
        var spans: [Span] = []
        for part in rig.partsInDrawOrder {
            var span = Span()
            span.uv = uvs.count; span.uvCount = part.mesh.uvs.count
            for uv in part.mesh.uvs { uvs.append(uv.x); uvs.append(uv.y) }
            span.index = indices.count; span.indexCount = part.mesh.indices.count
            indices.append(contentsOf: part.mesh.indices)
            span.opacity = part.opacity
            if let e = evaluated[part.id] {
                span.evaluated = vertices.count; span.evaluatedCount = e.count
                for v in e { vertices.append(v.x); vertices.append(v.y) }
            }
            if let r = reference[part.id] {
                span.reference = vertices.count; span.referenceCount = r.count
                for v in r { vertices.append(v.x); vertices.append(v.y) }
            }
            if let a = alpha[part.id] {
                span.alpha = planes.count; span.alphaWidth = a.width; span.alphaHeight = a.height
                planes.append(contentsOf: a.values)
            }
            if let u = unknown[part.id] {
                span.unknown = planes.count; span.unknownWidth = u.width; span.unknownHeight = u.height
                planes.append(contentsOf: u.values)
            }
            spans.append(span)
        }
        uvs.append(0); indices.append(0); vertices.append(0); planes.append(0)
        var inversions: Int64 = 0
        var areas = [Float](repeating: 0, count: 3)
        let status = uvs.withUnsafeBufferPointer { u in
            indices.withUnsafeBufferPointer { i in
                vertices.withUnsafeBufferPointer { v in
                    planes.withUnsafeBufferPointer { p in
                        let raw = spans.map { s in
                            CastorIntegrityPart(
                                uvs: u.baseAddress! + s.uv, uv_count: s.uvCount,
                                indices: i.baseAddress! + s.index, index_count: s.indexCount, opacity: s.opacity,
                                evaluated: s.evaluated < 0 ? nil : v.baseAddress! + s.evaluated, evaluated_count: s.evaluatedCount,
                                reference: s.reference < 0 ? nil : v.baseAddress! + s.reference, reference_count: s.referenceCount,
                                alpha: s.alpha < 0 ? nil : p.baseAddress! + s.alpha,
                                alpha_width: UInt32(s.alphaWidth), alpha_height: UInt32(s.alphaHeight),
                                unknown: s.unknown < 0 ? nil : p.baseAddress! + s.unknown,
                                unknown_width: UInt32(s.unknownWidth), unknown_height: UInt32(s.unknownHeight))
                        }
                        return raw.withUnsafeBufferPointer { r in
                            areas.withUnsafeMutableBufferPointer { a in
                                rustRigStatus(.integrity) {
                                    castor_rig_integrity(r.baseAddress, r.count, Int64(rig.imageWidth), Int64(rig.imageHeight),
                                                         Int64(resolution), &inversions, a.baseAddress)
                                }
                            }
                        }
                    }
                }
            }
        }
        guard status == 0 else { return nil }
        return RigIntegrityMetrics(meshInversionCount: Int(inversions), holeArea: areas[0], ghostArea: areas[1],
                                   unknownExposure: areas[2])
    }
}
#endif
