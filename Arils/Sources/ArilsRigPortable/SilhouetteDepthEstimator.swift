import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif
import ArilsCore

public struct ThicknessProfile: Codable, Equatable, Sendable {
    /// Normalized thickness for each source-mask row.
    public var rows: [Float]

    public init(rows: [Float]) { self.rows = rows }

    public func sample(v: Float) -> Float {
        guard !rows.isEmpty else { return 0 }
        let y = min(max(v, 0), 1) * Float(rows.count - 1)
        let y0 = Int(floor(y)), y1 = min(y0 + 1, rows.count - 1)
        return rows[y0] + (rows[y1] - rows[y0]) * (y - Float(y0))
    }

    public static func fromSideMask(_ mask: FloatPlane) -> ThicknessProfile {
        guard mask.width > 0, mask.height > 0 else { return ThicknessProfile(rows: []) }
        var result = [Float](repeating: 0, count: mask.height)
        for y in 0..<mask.height {
            var first: Int?
            var last: Int?
            for x in 0..<mask.width where mask[x, y] >= 0.5 {
                first = first ?? x
                last = x
            }
            if let first, let last {
                result[y] = Float(last - first + 1) / Float(mask.width)
            }
        }
        return ThicknessProfile(rows: result)
    }

    /// Re-samples a side-image profile into front-image vertical coordinates
    /// using the same neck registration and scale used by Quality rendering.
    public func alignedToFront(
        rowCount: Int,
        frontImageHeight: Int,
        sideImageHeight: Int,
        registration: QualityViewRegistration
    ) -> ThicknessProfile {
        guard rowCount > 0, frontImageHeight > 0, sideImageHeight > 0 else {
            return ThicknessProfile(rows: [])
        }
        let relativeScale = Float(frontImageHeight)
            / (Float(sideImageHeight) * max(registration.sideScale, 0.0001))
        let aligned = (0..<rowCount).map { row -> Float in
            let frontV = Float(row) / Float(max(1, rowCount - 1))
            let sideV = registration.sideNeck.y
                + (frontV - registration.frontNeck.y) * relativeScale
            return sample(v: sideV)
        }
        return ThicknessProfile(rows: aligned)
    }
}

public protocol DepthEstimating: Sendable {
    func estimate(frontMask: FloatPlane, sideThickness: ThicknessProfile?) -> DepthMap
}

/// Deterministic Stage-A baseline. The side view constrains thickness per row;
/// the front silhouette's distance from its boundary distributes that depth.
public struct SilhouetteDepthEstimator: DepthEstimating {
    public var defaultThickness: Float
    /// `.automatic` uses the shared Rust core (castor-rig) when it is linked.
    public var backend: CoreBackend

    public init(defaultThickness: Float = 0.28, backend: CoreBackend = .automatic) {
        self.defaultThickness = max(0, defaultThickness)
        self.backend = backend
    }

    public func estimate(frontMask: FloatPlane, sideThickness: ThicknessProfile?) -> DepthMap {
        var result = DepthMap(width: frontMask.width, height: frontMask.height)
        guard frontMask.width > 0, frontMask.height > 0 else { return result }
        #if CASTOR_RUST_CORE
        if backend.runsRust(.silhouetteDepth) {
            if let values = RustDepth.estimate(strategy: 0, mask: frontMask, thickness: sideThickness,
                                               defaultThickness: defaultThickness, ribbon: 0, plan: nil, source: nil) {
                RustCoreActivity.recordRust(.silhouetteDepth)
                return DepthMap(width: frontMask.width, height: frontMask.height, values: values)
            }
            RustCoreActivity.recordFallback(.silhouetteDepth)
        }
        #endif

        // Per-row inflation is intentionally conservative. It guarantees zero
        // depth at each silhouette edge and a monotonic rise toward its center,
        // while disconnected components remain independent.
        for y in 0..<frontMask.height {
            var runs: [ClosedRange<Int>] = []
            var start: Int?
            for x in 0...frontMask.width {
                let inside = x < frontMask.width && frontMask[x, y] >= 0.5
                if inside, start == nil { start = x }
                if !inside, let runStart = start {
                    runs.append(runStart...max(runStart, x - 1))
                    start = nil
                }
            }
            let v = Float(y) / Float(max(1, frontMask.height - 1))
            let thickness = max(0, sideThickness?.sample(v: v) ?? defaultThickness)
            for run in runs {
                let radius = Float(max(1, run.count - 1)) * 0.5
                let center = Float(run.lowerBound + run.upperBound) * 0.5
                for x in run {
                    let normalized = max(0, 1 - abs(Float(x) - center) / radius)
                    // Elliptic cross-section; half-thickness is the visible
                    // front surface's positive depth.
                    // An explicit square: optimized builds already turn pow(x, 2)
                    // into x * x, unoptimized ones called powf (which differs
                    // in the last bit for some inputs). Now both multiply.
                    let inverse = 1 - normalized
                    result[x, y] = 0.5 * thickness * sqrt(max(0, 1 - inverse * inverse))
                }
            }
        }
        return result
    }
}

#if CASTOR_RUST_CORE
/// Calls into castor-rig's depth estimators.
enum RustDepth {
    static func planRects(_ plan: PartPlan) -> [Double] {
        var rects: [Double] = []
        for rect in [plan.headRect, plan.eyeLeftRect, plan.eyeRightRect, plan.mouthRect] {
            rects.append(Double(rect.origin.x)); rects.append(Double(rect.origin.y))
            rects.append(Double(rect.size.width)); rects.append(Double(rect.size.height))
        }
        return rects
    }

    static func estimate(strategy: Int32, mask: FloatPlane, thickness: ThicknessProfile?, defaultThickness: Float,
                         ribbon: Float, plan: PartPlan?, source: Bitmap?) -> [Float]? {
        var out = [Float](repeating: 0, count: mask.values.count)
        let rects = plan.map(planRects) ?? [0]
        let pixels = source?.pixels ?? [0]
        // A present but empty profile must still reach Rust as non-null.
        let rows = thickness.map { $0.rows.isEmpty ? [0] : $0.rows } ?? [0]
        let rowCount = thickness?.rows.count ?? 0
        let hasRows = thickness != nil
        let module: CoreModule = strategy == 0 ? .silhouetteDepth : .ribbonDepth
        let status = rustRigStatus(module) {
            mask.values.withUnsafeBufferPointer { m in
                rects.withUnsafeBufferPointer { r in
                    pixels.withUnsafeBufferPointer { p in
                        rows.withUnsafeBufferPointer { t in
                            out.withUnsafeMutableBufferPointer { o in
                                castor_rig_estimate_depth(strategy, m.baseAddress, m.count, UInt32(mask.width), UInt32(mask.height),
                                                          hasRows ? t.baseAddress : nil, rowCount, defaultThickness, ribbon,
                                                          plan == nil ? nil : r.baseAddress, p.baseAddress,
                                                          source == nil ? 0 : p.count,
                                                          UInt32(source?.width ?? 0), UInt32(source?.height ?? 0),
                                                          o.baseAddress, o.count)
                            }
                        }
                    }
                }
            }
        }
        return status == 0 ? out : nil
    }
}
#endif
