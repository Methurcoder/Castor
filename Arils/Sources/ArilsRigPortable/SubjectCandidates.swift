#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
#if CASTOR_RUST_CORE
import CCastorCore
#endif
import ArilsCore

/// One disconnected foreground region that can be independently auto-rigged.
/// Bounds are normalized to the original image, so hosts can draw a selection
/// affordance without knowing the pipeline's analysis resolution.
public struct RiggingSubjectCandidate: Identifiable, Equatable, Sendable {
    public let id: Int
    public let normalizedBounds: CGRect

    public init(id: Int, normalizedBounds: CGRect) {
        self.id = id
        self.normalizedBounds = normalizedBounds
    }
}

/// Connected-component analysis for masks. This deliberately separates only
/// regions that are already disconnected in the foreground mask; overlapping
/// or touching people remain one candidate rather than being guessed apart.
public enum SubjectCandidates {
    private struct Component {
        var id: Int
        var pixelCount: Int
        var minX: Int
        var minY: Int
        var maxX: Int
        var maxY: Int
    }

    private static let threshold: Float = 0.25

    private static func detect(in mask: FloatPlane, backend: CoreBackend) -> [Component] {
        guard mask.width > 0, mask.height > 0 else { return [] }
        #if CASTOR_RUST_CORE
        if backend.runsRust(.subjectCandidates) {
            var count = 0
            let probe = rustRigStatus(.subjectCandidates) {
                mask.values.withUnsafeBufferPointer {
                    castor_rig_subject_components($0.baseAddress, $0.count, UInt32(mask.width), UInt32(mask.height), nil, 0, &count)
                }
            }
            if probe == 0 {
                var raw = [UInt64](repeating: 0, count: max(1, count) * 6)
                let status = rustRigStatus(.subjectCandidates) {
                    mask.values.withUnsafeBufferPointer { m in
                        raw.withUnsafeMutableBufferPointer { r in
                            castor_rig_subject_components(m.baseAddress, m.count, UInt32(mask.width), UInt32(mask.height),
                                                          r.baseAddress, count, &count)
                        }
                    }
                }
                if status == 0 {
                    RustCoreActivity.recordRust(.subjectCandidates)
                    var components: [Component] = []
                    components.reserveCapacity(count)
                    for k in 0..<count {
                        let base: Int = k * 6
                        let id = Int(raw[base]), pixels = Int(raw[base + 1])
                        let minX = Int(raw[base + 2]), minY = Int(raw[base + 3])
                        let maxX = Int(raw[base + 4]), maxY = Int(raw[base + 5])
                        components.append(Component(id: id, pixelCount: pixels, minX: minX, minY: minY, maxX: maxX, maxY: maxY))
                    }
                    return components
                }
                RustCoreActivity.recordFallback(.subjectCandidates)
            } else {
                RustCoreActivity.recordFallback(.subjectCandidates)
            }
        }
        #endif
        let count = mask.width * mask.height
        var labels = [Int](repeating: -1, count: count)
        var components: [Component] = []

        for start in 0..<count where labels[start] == -1 && mask.values[start] >= threshold {
            let id = components.count
            var queue = [start]
            labels[start] = id
            var cursor = 0
            var component = Component(
                id: id,
                pixelCount: 0,
                minX: start % mask.width,
                minY: start / mask.width,
                maxX: start % mask.width,
                maxY: start / mask.width
            )

            while cursor < queue.count {
                let index = queue[cursor]
                cursor += 1
                let x = index % mask.width
                let y = index / mask.width
                component.pixelCount += 1
                component.minX = min(component.minX, x)
                component.minY = min(component.minY, y)
                component.maxX = max(component.maxX, x)
                component.maxY = max(component.maxY, y)

                for offsetY in -1...1 {
                    for offsetX in -1...1 where offsetX != 0 || offsetY != 0 {
                        let nx = x + offsetX
                        let ny = y + offsetY
                        guard nx >= 0, nx < mask.width, ny >= 0, ny < mask.height else { continue }
                        let neighbor = ny * mask.width + nx
                        guard labels[neighbor] == -1, mask.values[neighbor] >= threshold else { continue }
                        labels[neighbor] = id
                        queue.append(neighbor)
                    }
                }
            }
            components.append(component)
        }
        return components
    }

    public static func candidates(in mask: FloatPlane, backend: CoreBackend = .automatic) -> [RiggingSubjectCandidate] {
        let components = detect(in: mask, backend: backend)
        let minimumArea = max(16, mask.width * mask.height / 250)
        let retained = components.filter { $0.pixelCount >= minimumArea }
        let visible = retained.isEmpty ? components : retained
        return visible.map { component in
            let width = max(1, mask.width)
            let height = max(1, mask.height)
            return RiggingSubjectCandidate(
                id: component.id,
                normalizedBounds: CGRect(
                    x: CGFloat(component.minX) / CGFloat(width),
                    y: CGFloat(component.minY) / CGFloat(height),
                    width: CGFloat(component.maxX - component.minX + 1) / CGFloat(width),
                    height: CGFloat(component.maxY - component.minY + 1) / CGFloat(height)
                )
            )
        }.sorted {
            $0.normalizedBounds.minY == $1.normalizedBounds.minY
                ? $0.normalizedBounds.minX < $1.normalizedBounds.minX
                : $0.normalizedBounds.minY < $1.normalizedBounds.minY
        }
    }

    public static func mask(in source: FloatPlane, selecting candidateID: Int,
                            backend: CoreBackend = .automatic) -> FloatPlane? {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.subjectCandidates), candidateID >= 0 {
            var out = [Float](repeating: 0, count: source.values.count)
            var found: UInt8 = 0
            let status = rustRigStatus(.subjectCandidates) {
                source.values.withUnsafeBufferPointer { m in
                    out.withUnsafeMutableBufferPointer { r in
                        castor_rig_select_subject(m.baseAddress, m.count, UInt32(source.width), UInt32(source.height),
                                                  UInt64(candidateID), r.baseAddress, r.count, &found)
                    }
                }
            }
            if status == 0 { RustCoreActivity.recordRust(.subjectCandidates); return found != 0 ? FloatPlane(width: source.width, height: source.height, values: out) : nil }
            RustCoreActivity.recordFallback(.subjectCandidates)
        }
        #endif
        let components = detect(in: source, backend: .swift)
        guard components.contains(where: { $0.id == candidateID }) else { return nil }
        let width = source.width
        var labels = [Int](repeating: -1, count: source.values.count)

        // Repeat the small flood fill so the public candidate stays a compact
        // value type rather than exposing a resolution-dependent label map.
        for component in components {
            var queue: [Int] = []
            for index in labels.indices where labels[index] == -1 && source.values[index] >= threshold {
                queue.append(index)
                labels[index] = component.id
                var cursor = 0
                while cursor < queue.count {
                    let current = queue[cursor]
                    cursor += 1
                    let x = current % width
                    let y = current / width
                    for offsetY in -1...1 {
                        for offsetX in -1...1 where offsetX != 0 || offsetY != 0 {
                            let nx = x + offsetX
                            let ny = y + offsetY
                            guard nx >= 0, nx < source.width, ny >= 0, ny < source.height else { continue }
                            let neighbor = ny * width + nx
                            guard labels[neighbor] == -1, source.values[neighbor] >= threshold else { continue }
                            labels[neighbor] = component.id
                            queue.append(neighbor)
                        }
                    }
                }
                break
            }
        }

        var result = FloatPlane(width: source.width, height: source.height)
        for index in source.values.indices where labels[index] == candidateID {
            result.values[index] = source.values[index]
        }
        return result
    }
}

public extension SubjectCandidates {
    static func extractionMask(
        _ extraction: FloatPlane,
        supportedBy selectedAnalysis: FloatPlane,
        backend: CoreBackend = .automatic
    ) -> FloatPlane {
        #if CASTOR_RUST_CORE
        if backend.runsRust(.subjectCandidates) {
            var out = [Float](repeating: 0, count: extraction.values.count)
            let status = rustRigStatus(.subjectCandidates) {
                extraction.values.withUnsafeBufferPointer { e in
                    selectedAnalysis.values.withUnsafeBufferPointer { s in
                        out.withUnsafeMutableBufferPointer { r in
                            castor_rig_supported_extraction_mask(e.baseAddress, e.count, UInt32(extraction.width), UInt32(extraction.height),
                                                                 s.baseAddress, s.count, UInt32(selectedAnalysis.width),
                                                                 UInt32(selectedAnalysis.height), r.baseAddress, r.count)
                        }
                    }
                }
            }
            if status == 0 { RustCoreActivity.recordRust(.subjectCandidates); return FloatPlane(width: extraction.width, height: extraction.height, values: out) }
            RustCoreActivity.recordFallback(.subjectCandidates)
        }
        #endif
        guard extraction.width > 0, extraction.height > 0,
              selectedAnalysis.width > 0, selectedAnalysis.height > 0 else {
            return FloatPlane(width: extraction.width, height: extraction.height)
        }

        var support = FloatPlane(
            width: selectedAnalysis.width,
            height: selectedAnalysis.height
        )
        for y in 0..<selectedAnalysis.height {
            for x in 0..<selectedAnalysis.width where selectedAnalysis[x, y] > 0.001 {
                for offsetY in -1...1 {
                    for offsetX in -1...1 {
                        support[x + offsetX, y + offsetY] = 1
                    }
                }
            }
        }

        var result = FloatPlane(width: extraction.width, height: extraction.height)
        for y in 0..<extraction.height {
            let v = extraction.height > 1 ? Float(y) / Float(extraction.height - 1) : 0
            let supportY = Int(
                (v * Float(selectedAnalysis.height - 1)).rounded()
            )
            for x in 0..<extraction.width {
                let u = extraction.width > 1 ? Float(x) / Float(extraction.width - 1) : 0
                let supportX = Int(
                    (u * Float(selectedAnalysis.width - 1)).rounded()
                )
                if support[supportX, supportY] > 0 {
                    result[x, y] = extraction[x, y]
                }
            }
        }
        return result
    }
}
