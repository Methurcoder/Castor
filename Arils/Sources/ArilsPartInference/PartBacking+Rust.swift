#if CASTOR_RUST_CORE
import ArilsCore
import ArilsInference
import ArilsRigPortable
import CCastorCore
import Foundation

/// Rust hand-off for `partRepair`: `straightRGBA`, then `repairBacking`'s
/// ordinary `decompose` (whose own module selection decides between the Rust
/// hand-off and Swift), then `repaired`. Only `PartRustFailure` is thrown for
/// Rust failures; model errors, wrong answer sizes and cancellation propagate
/// unchanged.
extension PartDecomposer {
    static func rustRepairBacking(decomposer: PartDecomposer, source: Bitmap, repairMask: Bitmap,
                                  subjectMask: FloatPlane?, keepsDepthInput: Bool,
                                  isCancelled: @Sendable () -> Bool) throws -> (image: Bitmap, parts: PartLayers) {
        // One hook switch per Rust window: straight, decompose, repaired.
        if rustInferShouldFail(.partRepair) { throw PartRustFailure.failed }
        let straight = try rustStraightRGBA(source, subjectMask: subjectMask)
        if rustInferShouldFail(.partRepair) { throw PartRustFailure.failed }
        let parts = try decomposer.decompose(rgba: straight, width: source.width, height: source.height,
                                             keepsDepthInput: keepsDepthInput, isCancelled: isCancelled)
        if rustInferShouldFail(.partRepair) { throw PartRustFailure.failed }
        let image = try rustRepaired(source: source, repairMask: repairMask, parts: parts,
                                     backing: decomposer.backingTags)
        return (image, parts)
    }

    /// `straightRGBA` in Rust. Returns the straight RGBA bytes, or throws
    /// `PartRustFailure` on any Rust status failure.
    static func rustStraightRGBA(_ source: Bitmap, subjectMask: FloatPlane?) throws -> [UInt8] {
        let width = source.width, height = source.height
        guard width > 0, height > 0, width <= 65_535, height <= 65_535 else {
            throw PartRustFailure.failed
        }
        let (pixels, pixelOverflow) = width.multipliedReportingOverflow(by: height)
        guard !pixelOverflow, pixels <= 1 << 28 else { throw PartRustFailure.failed }
        let (bytes, byteOverflow) = pixels.multipliedReportingOverflow(by: 4)
        guard !byteOverflow, source.pixels.count == bytes else { throw PartRustFailure.failed }
        var out = [UInt8](repeating: 0, count: bytes)
        let status: Int32
        if let mask = subjectMask {
            status = source.pixels.withUnsafeBufferPointer { src in
                mask.values.withUnsafeBufferPointer { maskValues in
                    out.withUnsafeMutableBufferPointer { dst in
                        castor_infer_part_repair_straight(
                            src.baseAddress, src.count,
                            UInt32(clamping: width), UInt32(clamping: height),
                            maskValues.baseAddress, maskValues.count,
                            UInt32(clamping: mask.width), UInt32(clamping: mask.height),
                            dst.baseAddress, dst.count)
                    }
                }
            }
        } else {
            status = source.pixels.withUnsafeBufferPointer { src in
                out.withUnsafeMutableBufferPointer { dst in
                    castor_infer_part_repair_straight(
                        src.baseAddress, src.count,
                        UInt32(clamping: width), UInt32(clamping: height),
                        nil, 0, 0, 0,
                        dst.baseAddress, dst.count)
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return out
    }

    /// `repaired` in Rust: borrows the resolved backing layers without copying
    /// and writes the opaque repaired bitmap into a fresh `Bitmap`.
    static func rustRepaired(source: Bitmap, repairMask: Bitmap, parts: PartLayers,
                             backing: [String]) throws -> Bitmap {
        let width = source.width, height = source.height
        guard width > 0, height > 0, repairMask.width == width, repairMask.height == height else {
            throw PartRustFailure.failed
        }
        let (pixels, pixelOverflow) = width.multipliedReportingOverflow(by: height)
        guard !pixelOverflow, pixels <= 1 << 28 else { throw PartRustFailure.failed }
        let (bytes, byteOverflow) = pixels.multipliedReportingOverflow(by: 4)
        guard !byteOverflow, source.pixels.count == bytes, repairMask.pixels.count == bytes else {
            throw PartRustFailure.failed
        }
        let canvasWidth = parts.width, canvasHeight = parts.height
        guard canvasWidth > 0, canvasHeight > 0, canvasWidth <= 65_535, canvasHeight <= 65_535 else {
            throw PartRustFailure.failed
        }
        let (canvasPixels, canvasOverflow) = canvasWidth.multipliedReportingOverflow(by: canvasHeight)
        guard !canvasOverflow, canvasPixels <= 1 << 28 else { throw PartRustFailure.failed }
        let (canvasBytes, canvasByteOverflow) = canvasPixels.multipliedReportingOverflow(by: 4)
        guard !canvasByteOverflow else { throw PartRustFailure.failed }
        let indices = backing.compactMap { parts.tags.firstIndex(of: $0) }
        guard indices.count <= 1024 else { throw PartRustFailure.failed }
        for index in indices where parts.layers[index].count != canvasBytes {
            throw PartRustFailure.failed
        }
        var mapping = CastorInferPartMapping()
        mapping.source_width = Int64(parts.mapping.sourceWidth)
        mapping.source_height = Int64(parts.mapping.sourceHeight)
        mapping.crop_x = Int64(parts.mapping.cropX)
        mapping.crop_y = Int64(parts.mapping.cropY)
        mapping.pad_x = Int64(parts.mapping.padX)
        mapping.pad_y = Int64(parts.mapping.padY)
        mapping.padded_width = Int64(parts.mapping.paddedWidth)
        mapping.padded_height = Int64(parts.mapping.paddedHeight)
        mapping.canvas_width = Int64(parts.mapping.canvasWidth)
        mapping.canvas_height = Int64(parts.mapping.canvasHeight)
        var out = Bitmap(width: width, height: height)
        let status = withLayerPointers(parts.layers, indices) { layerPointers, layerLengths in
            source.pixels.withUnsafeBufferPointer { src in
                repairMask.pixels.withUnsafeBufferPointer { mask in
                    out.pixels.withUnsafeMutableBufferPointer { dst in
                        castor_infer_part_repair_repaired(
                            src.baseAddress, src.count,
                            UInt32(clamping: width), UInt32(clamping: height),
                            mask.baseAddress, mask.count,
                            UInt32(clamping: canvasWidth), UInt32(clamping: canvasHeight),
                            &mapping,
                            layerPointers.baseAddress, layerLengths.baseAddress, layerPointers.count,
                            dst.baseAddress, dst.count)
                    }
                }
            }
        }
        guard status == 0 else { throw PartRustFailure.failed }
        return out
    }

    /// Borrows each resolved layer's storage for one Rust call without copying.
    private static func withLayerPointers<R>(
        _ layers: [[UInt8]], _ indices: [Int],
        _ body: (UnsafeBufferPointer<UnsafePointer<UInt8>?>, UnsafeBufferPointer<Int>) -> R
    ) -> R {
        var pointers = [UnsafePointer<UInt8>?](repeating: nil, count: indices.count)
        var lengths = [Int](repeating: 0, count: indices.count)
        func fill(_ index: Int) -> R {
            if index == indices.count {
                return pointers.withUnsafeBufferPointer { pointerBuffer in
                    lengths.withUnsafeBufferPointer { lengthBuffer in
                        body(pointerBuffer, lengthBuffer)
                    }
                }
            }
            return layers[indices[index]].withUnsafeBufferPointer { buffer in
                pointers[index] = buffer.baseAddress
                lengths[index] = buffer.count
                return fill(index + 1)
            }
        }
        return fill(0)
    }
}
#endif
