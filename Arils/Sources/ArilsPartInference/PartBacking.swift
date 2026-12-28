import ArilsRigPortable
import Foundation

/// Hidden-region repair from the parts: the pixels a turning head reveals
/// (marked by the repair mask) take the colour of the parts drawn behind the
/// head (back hair, neck, clothes …) instead of a smeared guess. The same
/// contract as the See-through helper: same-size opaque picture out, only
/// masked pixels changed.
public extension PartDecomposer {
    /// Parts composited into the backing, back to front: every part that does not move with the head.
    var backingTags: [String] {
        description.drawOrder.filter { !PartModelDescription.headParts.contains($0) }
    }

    /// Straight RGBA of a premultiplied bitmap, with the subject mask (when
    /// given, same size) multiplied into alpha so the background is left out.
    static func straightRGBA(_ source: Bitmap, subjectMask: FloatPlane?) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: source.width * source.height * 4)
        let useMask = subjectMask.map { $0.width == source.width && $0.height == source.height } ?? false
        for i in 0..<(source.width * source.height) {
            let a = Int(source.pixels[i * 4 + 3])
            for c in 0..<3 {
                let v = Int(source.pixels[i * 4 + c])
                out[i * 4 + c] = UInt8(a == 0 ? 0 : min(255, (v * 255 + a / 2) / a))
            }
            let m = useMask ? min(max(subjectMask!.values[i], 0), 1) : 1
            out[i * 4 + 3] = UInt8((Float(a) * m).rounded())
        }
        return out
    }

    /// The repaired picture: opaque, the source colour everywhere except the
    /// masked pixels the backing parts cover (white in `repairMask`).
    func repairBacking(source: Bitmap, repairMask: Bitmap, subjectMask: FloatPlane?, keepsDepthInput: Bool = false,
                       isCancelled: @Sendable () -> Bool = { false }) throws -> (image: Bitmap, parts: PartLayers) {
        guard repairMask.width == source.width, repairMask.height == source.height else {
            throw PartDecompositionError.invalidImage
        }
        #if CASTOR_RUST_CORE
        if source.width > 0, source.height > 0, backend.runsRust(.partRepair) {
            do {
                let result = try Self.rustRepairBacking(decomposer: self, source: source, repairMask: repairMask,
                                                        subjectMask: subjectMask, keepsDepthInput: keepsDepthInput,
                                                        isCancelled: isCancelled)
                RustCoreActivity.recordRust(.partRepair)
                return result
            } catch PartRustFailure.failed {
                RustCoreActivity.recordFallback(.partRepair)
            }
            // Rust failed part-way: restart the whole public entry in Swift.
            return try repairBackingInSwift(source: source, repairMask: repairMask, subjectMask: subjectMask,
                                            keepsDepthInput: keepsDepthInput, isCancelled: isCancelled,
                                            decomposeInSwiftOnly: true)
        }
        #endif
        return try repairBackingInSwift(source: source, repairMask: repairMask, subjectMask: subjectMask,
                                        keepsDepthInput: keepsDepthInput, isCancelled: isCancelled,
                                        decomposeInSwiftOnly: false)
    }

    /// The original Swift path, unchanged: straight pixels, `decompose` (which
    /// may select `partDecompose`'s Rust backend), then `repaired`. When the
    /// Rust `partRepair` attempt failed, `decomposeInSwiftOnly` keeps the whole
    /// retry in Swift so no partial Rust result is mixed in.
    private func repairBackingInSwift(source: Bitmap, repairMask: Bitmap, subjectMask: FloatPlane?,
                                      keepsDepthInput: Bool, isCancelled: @Sendable () -> Bool,
                                      decomposeInSwiftOnly: Bool) throws -> (image: Bitmap, parts: PartLayers) {
        guard repairMask.width == source.width, repairMask.height == source.height else {
            throw PartDecompositionError.invalidImage
        }
        let straight = Self.straightRGBA(source, subjectMask: subjectMask)
        let parts: PartLayers
        if decomposeInSwiftOnly {
            parts = try decomposeInSwift(rgba: straight, width: source.width, height: source.height,
                                         keepsDepthInput: keepsDepthInput, isCancelled: isCancelled)
        } else {
            parts = try decompose(rgba: straight, width: source.width, height: source.height,
                                  keepsDepthInput: keepsDepthInput, isCancelled: isCancelled)
        }
        return (Self.repaired(source: source, repairMask: repairMask, parts: parts, backing: backingTags), parts)
    }

    static func repaired(source: Bitmap, repairMask: Bitmap, parts: PartLayers, backing: [String]) -> Bitmap {
        let layers = backing.compactMap { parts.layer($0) }
        var out = Bitmap(width: source.width, height: source.height)
        let W = parts.width, H = parts.height
        for y in 0..<source.height {
            for x in 0..<source.width {
                let i = (y * source.width + x) * 4
                // Opaque source colour, as the helper's RGB PNG.
                let a = Int(source.pixels[i + 3])
                for c in 0..<3 {
                    let v = Int(source.pixels[i + c])
                    out.pixels[i + c] = UInt8(a == 0 ? 0 : min(255, (v * 255 + a / 2) / a))
                }
                out.pixels[i + 3] = 255
                guard repairMask.pixels[i] >= 128 else { continue }
                let (cx, cy) = parts.mapping.canvasPoint(sourceX: x, sourceY: y)
                guard cx > -1, cy > -1, cx < Double(W), cy < Double(H) else { continue }
                var color: (Float, Float, Float) = (0, 0, 0)
                var alpha: Float = 0
                for layer in layers {
                    let (r, g, b, la) = sample(layer, width: W, height: H, x: cx, y: cy)
                    color = (r + color.0 * (1 - la), g + color.1 * (1 - la), b + color.2 * (1 - la))
                    alpha = la + alpha * (1 - la)
                }
                guard alpha > 0.5 else { continue }
                out.pixels[i] = UInt8(min(max(color.0 / alpha * 255 + 0.5, 0), 255))
                out.pixels[i + 1] = UInt8(min(max(color.1 / alpha * 255 + 0.5, 0), 255))
                out.pixels[i + 2] = UInt8(min(max(color.2 / alpha * 255 + 0.5, 0), 255))
            }
        }
        return out
    }

    /// Bilinear sample of a straight RGBA layer, returned premultiplied (0...1).
    private static func sample(_ layer: [UInt8], width W: Int, height H: Int, x: Double,
                               y: Double) -> (Float, Float, Float, Float) {
        let x0 = Int(floor(x)), y0 = Int(floor(y))
        let fx = Float(x - Double(x0)), fy = Float(y - Double(y0))
        var r: Float = 0, g: Float = 0, b: Float = 0, a: Float = 0
        for (dy, wy) in [(0, 1 - fy), (1, fy)] {
            let yy = min(max(y0 + dy, 0), H - 1)
            for (dx, wx) in [(0, 1 - fx), (1, fx)] {
                let xx = min(max(x0 + dx, 0), W - 1)
                let w = wx * wy
                guard w > 0 else { continue }
                let i = (yy * W + xx) * 4
                let pa = Float(layer[i + 3]) / 255 * w
                r += Float(layer[i]) / 255 * pa
                g += Float(layer[i + 1]) / 255 * pa
                b += Float(layer[i + 2]) / 255 * pa
                a += pa
            }
        }
        return (r, g, b, a)
    }
}
