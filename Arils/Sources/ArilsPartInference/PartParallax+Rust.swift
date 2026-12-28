#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import CCastorCore
import CoreGraphics
import Foundation
import simd

extension PartParallax {
    /// Rust hand-off for `apply`: Rust builds the `CanvasPlanes` once by
    /// borrowing the part layers (never copying them), then runs the layer
    /// cutting, hair/pulled removal, batched mesh depth and exposed-leg cover
    /// calls while Swift builds the rig and layers. Only `PartRustFailure` is
    /// thrown for Rust failures; `nil` (including too-small hair/clothes) is a
    /// normal success.
    static func rustApply(to build: RigLayerBuild, source: Bitmap, parts: PartLayers, depth: PartDepthMap,
                          drawOrder: [String], settings: Settings,
                          poseSweep: PoseSweepPlan) throws -> (build: RigLayerBuild, summary: Summary)? {
        guard let inputs = validInputs(to: build, source: source, parts: parts) else { return nil }
        let rustCanvas = try RustParallaxCanvas(parts: parts, drawOrder: drawOrder, depth: depth,
                                                plan: build.plan)
        var canvas = rustCanvas
        return try applyBody(canvas: &canvas, to: build, source: source, parts: parts, depth: depth,
                             drawOrder: drawOrder, settings: settings, poseSweep: poseSweep,
                             head: inputs.head, bodyID: inputs.bodyID)
    }

    fileprivate static func groupCode(_ group: Group) -> UInt32 {
        switch group {
        case .front: return 0
        case .back: return 1
        case .eyebrow: return 2
        case .rest: return 3
        }
    }

    fileprivate static func replacementCode(_ kind: Replacement) -> UInt32 {
        switch kind {
        case .head: return 0
        case .body: return 1
        case .all: return 2
        }
    }
}

/// Points at one `CastorInferWork` holding the Rust `CanvasPlanes` for one
/// `PartParallax.apply`. Destroyed when the apply ends (also on Rust failure).
private final class RustParallaxCanvas: ParallaxCanvasOps {
    private let work: OpaquePointer

    init(parts: PartLayers, drawOrder: [String], depth: PartDepthMap, plan: PartPlan) throws {
        var created: OpaquePointer?
        guard castor_infer_work_create(&created) == 0, let handle = created else {
            throw PartRustFailure.failed
        }
        var succeeded = false
        defer { if !succeeded { castor_infer_work_destroy(handle) } }

        if rustInferShouldFail(.partParallax) { throw PartRustFailure.failed }

        let tagBytes = Self.nulSeparated(parts.tags)
        let orderBytes = Self.nulSeparated(drawOrder)
        let depthTagBytes = Self.nulSeparated(depth.tags)
        let means = depth.tags.map { depth.means[$0] ?? FixedPartDepth.unknownDepth }
        let usesPlanes = depth.planes != nil && depth.frame != nil
        let planeSource: [[Float]]? = usesPlanes ? depth.planes : nil

        var rawMapping = CastorInferPartMapping()
        rawMapping.source_width = Int64(parts.mapping.sourceWidth)
        rawMapping.source_height = Int64(parts.mapping.sourceHeight)
        rawMapping.crop_x = Int64(parts.mapping.cropX)
        rawMapping.crop_y = Int64(parts.mapping.cropY)
        rawMapping.pad_x = Int64(parts.mapping.padX)
        rawMapping.pad_y = Int64(parts.mapping.padY)
        rawMapping.padded_width = Int64(parts.mapping.paddedWidth)
        rawMapping.padded_height = Int64(parts.mapping.paddedHeight)
        rawMapping.canvas_width = Int64(parts.mapping.canvasWidth)
        rawMapping.canvas_height = Int64(parts.mapping.canvasHeight)

        var frameStruct = CastorInferParallaxFrame()
        if let frame = depth.frame {
            frameStruct.width = UInt32(clamping: frame.width)
            frameStruct.height = UInt32(clamping: frame.height)
            frameStruct.offset_x = Int64(frame.offsetX)
            frameStruct.offset_y = Int64(frame.offsetY)
            frameStruct.fitted_width = UInt32(clamping: frame.fittedWidth)
            frameStruct.fitted_height = UInt32(clamping: frame.fittedHeight)
            frameStruct.canvas_width = UInt32(clamping: frame.canvasWidth)
            frameStruct.canvas_height = UInt32(clamping: frame.canvasHeight)
        }

        var ownershipStruct = CastorInferParallaxOwnership()
        ownershipStruct.has_ownership = 1
        func rect(_ value: CGRect) -> CastorInferRect {
            var out = CastorInferRect()
            out.x = Double(value.origin.x)
            out.y = Double(value.origin.y)
            out.width = Double(value.size.width)
            out.height = Double(value.size.height)
            return out
        }
        ownershipStruct.head = rect(plan.headRect)
        ownershipStruct.eye_left = rect(plan.eyeLeftRect)
        ownershipStruct.eye_right = rect(plan.eyeRightRect)
        ownershipStruct.mouth = rect(plan.mouthRect)

        let status = tagBytes.withUnsafeBufferPointer { tagBuffer in
            orderBytes.withUnsafeBufferPointer { orderBuffer in
                Self.withLayerPointers(parts.layers) { layerPointers, layerLengths in
                    depthTagBytes.withUnsafeBufferPointer { depthTagBuffer in
                        means.withUnsafeBufferPointer { meansBuffer in
                            Self.withFloatPointers(planeSource) { planePointers, planeLengths in
                                var partsStruct = CastorInferParallaxParts()
                                partsStruct.width = UInt32(clamping: parts.width)
                                partsStruct.height = UInt32(clamping: parts.height)
                                partsStruct.mapping = rawMapping
                                partsStruct.tags = tagBuffer.baseAddress
                                partsStruct.tags_length = tagBuffer.count
                                partsStruct.tag_count = UInt32(clamping: parts.tags.count)
                                partsStruct.layers = layerPointers.baseAddress
                                partsStruct.layer_lengths = layerLengths.baseAddress
                                partsStruct.layer_count = layerPointers.count
                                partsStruct.draw_order = orderBuffer.baseAddress
                                partsStruct.draw_order_length = orderBuffer.count
                                partsStruct.draw_order_count = UInt32(clamping: drawOrder.count)

                                var depthStruct = CastorInferParallaxDepth()
                                depthStruct.tags = depthTagBuffer.baseAddress
                                depthStruct.tags_length = depthTagBuffer.count
                                depthStruct.tag_count = UInt32(clamping: depth.tags.count)
                                depthStruct.means = meansBuffer.baseAddress
                                depthStruct.means_length = meansBuffer.count
                                depthStruct.has_frame = usesPlanes ? 1 : 0
                                depthStruct.has_planes = usesPlanes ? 1 : 0
                                depthStruct.frame = frameStruct
                                depthStruct.planes = planePointers.baseAddress
                                depthStruct.plane_lengths = planeLengths.baseAddress
                                depthStruct.plane_count = planePointers.count
                                return castor_infer_part_parallax_begin(handle, &partsStruct, &depthStruct,
                                                                        &ownershipStruct)
                            }
                        }
                    }
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        work = handle
        succeeded = true
    }

    deinit {
        castor_infer_work_destroy(work)
    }

    private func handoff() throws {
        if rustInferShouldFail(.partParallax) { throw PartRustFailure.failed }
    }

    func layer(_ group: PartParallax.Group, source: Bitmap) throws -> (CGRect, Bitmap)? {
        try handoff()
        let status = source.pixels.withUnsafeBufferPointer { buffer in
            castor_infer_part_parallax_layer(
                work, PartParallax.groupCode(group), buffer.baseAddress, buffer.count,
                UInt32(clamping: source.width), UInt32(clamping: source.height))
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return try takeOutput()
    }

    func pulledLayer(_ tag: String, source: Bitmap, body: Bitmap, bodyOrigin: (x: Int, y: Int),
                     xRange: ClosedRange<Float>?, minimumAreaDivisor: Float) throws -> (CGRect, Bitmap)? {
        try handoff()
        let hasRange: UInt8 = xRange == nil ? 0 : 1
        let lower = xRange?.lowerBound ?? 0
        let upper = xRange?.upperBound ?? 0
        let status = tag.withCString { tagPointer in
            source.pixels.withUnsafeBufferPointer { sourceBuffer in
                body.pixels.withUnsafeBufferPointer { bodyBuffer in
                    castor_infer_part_parallax_pulled_layer(
                        work, tagPointer,
                        sourceBuffer.baseAddress, sourceBuffer.count,
                        UInt32(clamping: source.width), UInt32(clamping: source.height),
                        bodyBuffer.baseAddress, bodyBuffer.count,
                        UInt32(clamping: body.width), UInt32(clamping: body.height),
                        Int64(bodyOrigin.x), Int64(bodyOrigin.y),
                        hasRange, lower, upper, minimumAreaDivisor)
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return try takeOutput()
    }

    private func takeOutput() throws -> (CGRect, Bitmap)? {
        var has: UInt32 = 0
        var rect = [Int64](repeating: 0, count: 4)
        let infoStatus = rect.withUnsafeMutableBufferPointer { buffer in
            castor_infer_part_parallax_output_info(work, &has, buffer.baseAddress)
        }
        guard infoStatus == 0 else { throw PartRustFailure.failed }
        if has == 0 { return nil }
        guard has == 1, rect[0] >= 0, rect[1] >= 0, rect[2] > 0, rect[3] > 0,
              rect[2] <= 65_535, rect[3] <= 65_535 else { throw PartRustFailure.failed }
        let width = Int(rect[2]), height = Int(rect[3])
        let (pixels, pixelOverflow) = width.multipliedReportingOverflow(by: height)
        guard !pixelOverflow, pixels <= 1 << 28 else { throw PartRustFailure.failed }
        let (bytes, byteOverflow) = pixels.multipliedReportingOverflow(by: 4)
        guard !byteOverflow else { throw PartRustFailure.failed }
        var buffer = [UInt8](repeating: 0, count: bytes)
        let takeStatus = buffer.withUnsafeMutableBufferPointer { pixels in
            castor_infer_part_parallax_take_output(work, pixels.baseAddress, pixels.count)
        }
        guard takeStatus == 0 else { throw PartRustFailure.failed }
        return (CGRect(x: Int(rect[0]), y: Int(rect[1]), width: width, height: height),
                Bitmap(width: width, height: height, pixels: buffer))
    }

    func removingHair(_ texture: Bitmap, origin: (x: Int, y: Int), source: Bitmap,
                      kind: PartParallax.Replacement, ownership: HeadRegionProfile?,
                      removingFront: Bool, removingBack: Bool, removingEyebrow: Bool) throws -> Bitmap {
        try handoff()
        var out = [UInt8](repeating: 0, count: texture.pixels.count)
        let status = texture.pixels.withUnsafeBufferPointer { textureBuffer in
            source.pixels.withUnsafeBufferPointer { sourceBuffer in
                out.withUnsafeMutableBufferPointer { outBuffer in
                    castor_infer_part_parallax_removing_hair(
                        work,
                        textureBuffer.baseAddress, textureBuffer.count,
                        UInt32(clamping: texture.width), UInt32(clamping: texture.height),
                        Int64(origin.x), Int64(origin.y),
                        sourceBuffer.baseAddress, sourceBuffer.count,
                        UInt32(clamping: source.width), UInt32(clamping: source.height),
                        PartParallax.replacementCode(kind),
                        removingFront ? 1 : 0, removingBack ? 1 : 0, removingEyebrow ? 1 : 0,
                        outBuffer.baseAddress, outBuffer.count)
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return Bitmap(width: texture.width, height: texture.height, pixels: out)
    }

    func removingPulled(_ texture: Bitmap, tags: Set<String>, origin: (x: Int, y: Int),
                        source: Bitmap) throws -> Bitmap {
        try handoff()
        // Emit tags in pulledTags order; Rust also processes in that order.
        var tagBytes: [UInt8] = []
        var tagCount: UInt32 = 0
        for tag in PartParallax.pulledTags where tags.contains(tag) {
            tagBytes.append(contentsOf: tag.utf8)
            tagBytes.append(0)
            tagCount += 1
        }
        var out = [UInt8](repeating: 0, count: texture.pixels.count)
        let status = texture.pixels.withUnsafeBufferPointer { textureBuffer in
            source.pixels.withUnsafeBufferPointer { sourceBuffer in
                tagBytes.withUnsafeBufferPointer { tagBuffer in
                    out.withUnsafeMutableBufferPointer { outBuffer in
                        castor_infer_part_parallax_removing_pulled(
                            work,
                            textureBuffer.baseAddress, textureBuffer.count,
                            UInt32(clamping: texture.width), UInt32(clamping: texture.height),
                            Int64(origin.x), Int64(origin.y),
                            sourceBuffer.baseAddress, sourceBuffer.count,
                            UInt32(clamping: source.width), UInt32(clamping: source.height),
                            tagBuffer.baseAddress, tagBuffer.count, tagCount,
                            outBuffer.baseAddress, outBuffer.count)
                    }
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return Bitmap(width: texture.width, height: texture.height, pixels: out)
    }

    func limitPulledVisibility(_ tag: String, to ranges: [ClosedRange<Float>]) throws {
        if ranges.isEmpty { return }
        try handoff()
        var values: [Float] = []
        values.reserveCapacity(ranges.count * 2)
        for range in ranges {
            values.append(range.lowerBound)
            values.append(range.upperBound)
        }
        let status = tag.withCString { tagPointer in
            values.withUnsafeBufferPointer { buffer in
                castor_infer_part_parallax_limiting_pulled_visibility(
                    work, tagPointer, buffer.baseAddress, ranges.count)
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
    }

    func depthBatch(_ group: PartParallax.Group, sourcePoints: [SIMD2<Float>],
                    reach: Float) throws -> (z: [Float], weight: [Float]) {
        if sourcePoints.isEmpty { return ([], []) }
        try handoff()
        var points: [Float] = []
        points.reserveCapacity(sourcePoints.count * 2)
        for point in sourcePoints {
            points.append(point.x)
            points.append(point.y)
        }
        var z = [Float](repeating: 0, count: sourcePoints.count)
        var weight = [Float](repeating: 0, count: sourcePoints.count)
        let status = points.withUnsafeBufferPointer { pointBuffer in
            z.withUnsafeMutableBufferPointer { zBuffer in
                weight.withUnsafeMutableBufferPointer { weightBuffer in
                    castor_infer_part_parallax_depth(
                        work, PartParallax.groupCode(group), pointBuffer.baseAddress, sourcePoints.count,
                        reach, zBuffer.baseAddress, weightBuffer.baseAddress)
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return (z, weight)
    }

    func exposedLegCoverBatch(at points: [SIMD2<Float>]) throws -> [Float] {
        if points.isEmpty { return [] }
        try handoff()
        var flat: [Float] = []
        flat.reserveCapacity(points.count * 2)
        for point in points {
            flat.append(point.x)
            flat.append(point.y)
        }
        var out = [Float](repeating: 0, count: points.count)
        let status = flat.withUnsafeBufferPointer { pointBuffer in
            out.withUnsafeMutableBufferPointer { outBuffer in
                castor_infer_part_parallax_exposed_leg_cover(
                    work, pointBuffer.baseAddress, points.count, outBuffer.baseAddress)
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return out
    }

    private static func nulSeparated(_ names: [String]) -> [UInt8] {
        var bytes: [UInt8] = []
        for name in names {
            bytes.append(contentsOf: name.utf8)
            bytes.append(0)
        }
        return bytes
    }

    private static func withLayerPointers<R>(
        _ layers: [[UInt8]],
        _ body: (UnsafeBufferPointer<UnsafePointer<UInt8>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        var pointers = [UnsafePointer<UInt8>?](repeating: nil, count: layers.count)
        var lengths = [Int](repeating: 0, count: layers.count)
        func fill(_ index: Int) -> R {
            if index == layers.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return layers[index].withUnsafeBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1)
            }
        }
        return fill(0)
    }

    private static func withFloatPointers<R>(
        _ planes: [[Float]]?,
        _ body: (UnsafeBufferPointer<UnsafePointer<Float>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        guard let planes else {
            let pointers: [UnsafePointer<Float>?] = []
            let lengths: [Int] = []
            return pointers.withUnsafeBufferPointer { pointerBuffer in
                lengths.withUnsafeBufferPointer { lengthBuffer in
                    body(pointerBuffer, lengthBuffer)
                }
            }
        }
        var pointers = [UnsafePointer<Float>?](repeating: nil, count: planes.count)
        var lengths = [Int](repeating: 0, count: planes.count)
        func fill(_ index: Int) -> R {
            if index == planes.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return planes[index].withUnsafeBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1)
            }
        }
        return fill(0)
    }
}
#endif
