import Foundation

/// Separable resampling with Pillow's coefficients (`Resample.c`): the lab's
/// pipeline was measured with Pillow, so the canvas, the letterbox, the head
/// crop and the layer scaling use the same filters and the same support
/// widening when shrinking.
enum PartResampler {
    enum Filter {
        case box, bilinear, lanczos

        var support: Double {
            switch self {
            case .box: 0.5
            case .bilinear: 1
            case .lanczos: 3
            }
        }

        func weight(_ x: Double) -> Double {
            switch self {
            case .box:
                return x > -0.5 && x <= 0.5 ? 1 : 0
            case .bilinear:
                let x = abs(x)
                return x < 1 ? 1 - x : 0
            case .lanczos:
                guard x > -3, x < 3 else { return 0 }
                return Self.sinc(x) * Self.sinc(x / 3)
            }
        }

        private static func sinc(_ x: Double) -> Double {
            guard x != 0 else { return 1 }
            let p = x * Double.pi
            return sin(p) / p
        }
    }

    struct Coefficients {
        var starts: [Int]
        var counts: [Int]
        var weights: [Float]   // `kernel` floats per output sample
        var kernel: Int
    }

    static func coefficients(inSize: Int, outSize: Int, filter: Filter) -> Coefficients {
        let scale = Double(inSize) / Double(outSize)
        let filterScale = max(scale, 1)
        let support = filter.support * filterScale
        let kernel = Int(ceil(support)) * 2 + 1
        var starts = [Int](repeating: 0, count: outSize)
        var counts = [Int](repeating: 0, count: outSize)
        var weights = [Float](repeating: 0, count: outSize * kernel)
        let ss = 1 / filterScale
        for xx in 0..<outSize {
            let center = (Double(xx) + 0.5) * scale
            var xmin = Int(center - support + 0.5)   // C truncation, as in Pillow
            if xmin < 0 { xmin = 0 }
            var xmax = Int(center + support + 0.5)
            if xmax > inSize { xmax = inSize }
            xmax -= xmin
            var row = [Double](repeating: 0, count: max(xmax, 0))
            var total = 0.0
            for x in 0..<max(xmax, 0) {
                let w = filter.weight((Double(x + xmin) - center + 0.5) * ss)
                row[x] = w
                total += w
            }
            for x in 0..<row.count {
                weights[xx * kernel + x] = Float(total != 0 ? row[x] / total : row[x])
            }
            starts[xx] = xmin
            counts[xx] = min(max(xmax, 0), kernel)
        }
        return Coefficients(starts: starts, counts: counts, weights: weights, kernel: kernel)
    }

    /// Resamples `channels` planes of `inWidth`×`inHeight` (planar, row-major)
    /// to `outWidth`×`outHeight`. `eightBit` rounds and clamps each pass to
    /// 0...255 the way Pillow does for 8-bit images. The passes run in
    /// Pillow's order: vertical first when the height shrinks by more than
    /// twice as much as the width, horizontal first otherwise. With 8-bit
    /// clamping between passes the order changes the result.
    static func resample(_ planes: [Float], channels: Int, inWidth: Int, inHeight: Int,
                         outWidth: Int, outHeight: Int, filter: Filter, eightBit: Bool = false) -> [Float] {
        precondition(planes.count == channels * inWidth * inHeight)
        if inWidth == outWidth && inHeight == outHeight { return planes }
        let shrinkY = inHeight - outHeight, shrinkX = inWidth - outWidth
        if shrinkY > 0 && shrinkY > shrinkX * 2 {
            let tall = vertical(planes, channels: channels, width: inWidth, inHeight: inHeight, outHeight: outHeight,
                                filter: filter, eightBit: eightBit)
            return horizontal(tall, channels: channels, inWidth: inWidth, outWidth: outWidth, height: outHeight,
                              filter: filter, eightBit: eightBit)
        }
        let wide = horizontal(planes, channels: channels, inWidth: inWidth, outWidth: outWidth, height: inHeight,
                              filter: filter, eightBit: eightBit)
        return vertical(wide, channels: channels, width: outWidth, inHeight: inHeight, outHeight: outHeight,
                        filter: filter, eightBit: eightBit)
    }

    private static func horizontal(_ planes: [Float], channels: Int, inWidth: Int, outWidth: Int, height: Int,
                                   filter: Filter, eightBit: Bool) -> [Float] {
        if outWidth == inWidth { return planes }
        let c = coefficients(inSize: inWidth, outSize: outWidth, filter: filter)
        var out = [Float](repeating: 0, count: channels * outWidth * height)
        let rows = channels * height
        planes.withUnsafeBufferPointer { src in
            out.withUnsafeMutableBufferPointer { dst in
                c.weights.withUnsafeBufferPointer { w in
                    c.starts.withUnsafeBufferPointer { starts in
                        c.counts.withUnsafeBufferPointer { counts in
                            let src = src.baseAddress!, dst = dst.baseAddress!, w = w.baseAddress!
                            let starts = starts.baseAddress!, counts = counts.baseAddress!
                            let kernel = c.kernel
                            for row in 0..<rows {
                                let srcRow = row * inWidth
                                let dstRow = row * outWidth
                                for x in 0..<outWidth {
                                    let start = starts[x], count = counts[x], base = x * kernel
                                    var sum: Float = 0
                                    for k in 0..<count { sum += src[srcRow + start + k] * w[base + k] }
                                    dst[dstRow + x] = eightBit ? min(max(sum.rounded(), 0), 255) : sum
                                }
                            }
                        }
                    }
                }
            }
        }
        return out
    }

    private static func vertical(_ planes: [Float], channels: Int, width: Int, inHeight: Int, outHeight: Int,
                                 filter: Filter, eightBit: Bool) -> [Float] {
        if outHeight == inHeight { return planes }
        let c = coefficients(inSize: inHeight, outSize: outHeight, filter: filter)
        var out = [Float](repeating: 0, count: channels * width * outHeight)
        planes.withUnsafeBufferPointer { src in
            out.withUnsafeMutableBufferPointer { dst in
                c.weights.withUnsafeBufferPointer { w in
                    c.starts.withUnsafeBufferPointer { starts in
                        c.counts.withUnsafeBufferPointer { counts in
                            let src = src.baseAddress!, dst = dst.baseAddress!, w = w.baseAddress!
                            let starts = starts.baseAddress!, counts = counts.baseAddress!
                            let kernel = c.kernel
                            for plane in 0..<channels {
                                let srcPlane = plane * width * inHeight
                                let dstPlane = plane * width * outHeight
                                for y in 0..<outHeight {
                                    let start = starts[y], count = counts[y], base = y * kernel
                                    let dstRow = dstPlane + y * width
                                    for x in 0..<width { dst[dstRow + x] = 0 }
                                    for k in 0..<count {
                                        let weight = w[base + k]
                                        let srcRow = srcPlane + (start + k) * width
                                        for x in 0..<width { dst[dstRow + x] += src[srcRow + x] * weight }
                                    }
                                    if eightBit {
                                        for x in 0..<width { dst[dstRow + x] = min(max(dst[dstRow + x].rounded(), 0), 255) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        return out
    }
}
