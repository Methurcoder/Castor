#if CASTOR_RUST_CORE
import ArilsCore
import ArilsPlayer
import ArilsRigPortable
import Foundation
import Testing

/// Deterministic generator for the fixed-seed phase-3 C parity tests.
private struct Phase3CRandom {
    var state: UInt64
    mutating func next() -> UInt64 {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return state >> 11
    }
    mutating func unit() -> Double { Double(next() % 1_000_000) / 1_000_000 }
    mutating func range(_ lo: Double, _ hi: Double) -> Double { lo + (hi - lo) * unit() }
    mutating func f(_ lo: Float, _ hi: Float) -> Float { Float(range(Double(lo), Double(hi))) }
}

private func phase3CMatteScene(trial: Int, _ random: inout Phase3CRandom) -> (Bitmap, FloatPlane, PartPlan) {
    let width = 72 + trial * 3, height = 64 + trial * 2
    let cx = Float(width) * random.f(0.44, 0.56)
    let cy = Float(height) * random.f(0.48, 0.58)
    let rx = Float(width) * random.f(0.24, 0.36)
    let ry = Float(height) * random.f(0.28, 0.4)
    let bg = SIMD3<Float>(random.f(0.55, 0.9), random.f(0.55, 0.9), random.f(0.55, 0.9))
    let hair = SIMD3<Float>(random.f(0.12, 0.35), random.f(0.1, 0.28), random.f(0.1, 0.3))
    let skin = SIMD3<Float>(random.f(0.78, 0.98), random.f(0.66, 0.86), random.f(0.58, 0.78))
    var source = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) + 0.5, fy = Float(y) + 0.5
            let dx = (fx - cx) / rx, dy = (fy - cy) / ry
            let d = dx * dx + dy * dy
            var color = bg + SIMD3<Float>(repeating: Float(y) / Float(height) * 0.05)
            var alpha: Float = 0
            if d < 1.12 {
                color = hair
                alpha = d < 0.98 ? 1 : max(0, (1.12 - d) / 0.14)
            }
            if d < 0.78 {
                color = skin
                alpha = 1
            }
            // A few background-coloured gaps near the outline and soft fringe.
            let gap = (x * 7 + y * 11 + trial * 5) % 53 == 0 && d > 0.8 && d < 1.1
            if gap { color = bg; alpha = 0 }
            let shadow = SIMD3<Float>(repeating: 0.01) * Float((x * 3 + y * 5 + trial) % 7)
            let c = SIMD3<Float>(min(1, max(0, color.x + shadow.x)), min(1, max(0, color.y + shadow.y)), min(1, max(0, color.z + shadow.z)))
            source.setRGBA(x: x, y: y, SIMD4(c.x, c.y, c.z, 1))
            mask[x, y] = alpha
        }
    }
    let head = CGRect(x: Double(cx - rx), y: Double(cy - ry), width: Double(rx * 2), height: Double(ry * 1.7))
    let eyeW = max(4, Double(rx) * 0.34), eyeH = max(3, Double(ry) * 0.24)
    let eyeL = CGRect(x: head.minX + head.width * 0.18, y: head.minY + head.height * 0.38, width: eyeW, height: eyeH)
    let eyeR = CGRect(x: head.maxX - head.width * 0.18 - eyeW, y: head.minY + head.height * 0.38, width: eyeW, height: eyeH)
    let mouth = CGRect(x: head.midX - head.width * 0.1, y: head.minY + head.height * 0.66,
                       width: head.width * 0.2, height: head.height * 0.1)
    let layout = FaceLayout(headRect: head, eyeLeftRect: eyeL, eyeRightRect: eyeR, mouthRect: mouth,
                            confidence: 0.8)
    let plan = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height,
                                backend: .swift)
    return (source, mask, plan)
}

private func phase3CBitmapEqual(_ a: Bitmap, _ b: Bitmap) -> Bool {
    a.width == b.width && a.height == b.height && a.pixels == b.pixels
}

private func phase3CPlaneEqual(_ a: FloatPlane, _ b: FloatPlane) -> Bool {
    a.width == b.width && a.height == b.height
        && a.values.map(\.bitPattern) == b.values.map(\.bitPattern)
}

@Test func phase3CMatteCleanupParityTwentySeeds() {
    var random = Phase3CRandom(state: 0x51A7_C001)
    var changed = 0
    var bakedChanged = 0
    for trial in 0..<20 {
        let (source, mask, plan) = phase3CMatteScene(trial: trial, &random)
        let swift = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .swift)
        let rust = MatteCleanup.apply(source: source, mask: mask, plan: plan, backend: .rust)
        #expect(phase3CBitmapEqual(swift.source, rust.source), "trial \(trial) source")
        #expect(phase3CPlaneEqual(swift.mask, rust.mask), "trial \(trial) mask")
        if !phase3CBitmapEqual(swift.source, source) || !phase3CPlaneEqual(swift.mask, mask) { changed += 1 }

        // Also exercise a mismatched-resolution mask through the public apply.
        let smallMask = mask.resized(width: max(8, mask.width / 2), height: max(8, mask.height / 2))
        let smallSwift = MatteCleanup.apply(source: source, mask: smallMask, plan: plan, backend: .swift)
        let smallRust = MatteCleanup.apply(source: source, mask: smallMask, plan: plan, backend: .rust)
        #expect(phase3CBitmapEqual(smallSwift.source, smallRust.source), "trial \(trial) small source")
        #expect(phase3CPlaneEqual(smallSwift.mask, smallRust.mask), "trial \(trial) small mask")

        let shortSweep = PoseSweepPlan(yawDegrees: [0], pitchDegrees: [0], rasterResolution: 24)
        let buildSwift = RigLayerBuilder.build(source: source, extractionMask: mask, plan: plan,
                                               maskIsAuthoritative: false, poseSweep: shortSweep, backend: .swift)
        let buildRust = RigLayerBuilder.build(source: source, extractionMask: mask, plan: plan,
                                              maskIsAuthoritative: false, poseSweep: shortSweep, backend: .rust)
        let bakedSwift = try! #require(buildSwift.cleanedSource)
        let bakedRust = try! #require(buildRust.cleanedSource)
        #expect(phase3CBitmapEqual(bakedSwift, bakedRust), "trial \(trial) baked")
        if !phase3CBitmapEqual(bakedSwift, source) { bakedChanged += 1 }
        #expect(phase3CBitmapEqual(buildSwift.layers["body"] ?? source, buildRust.layers["body"] ?? source))
    }
    #expect(changed > 0)
    #expect(bakedChanged > 0)
}

private func phase3CMascotScene(trial: Int, _ random: inout Phase3CRandom) -> (Bitmap, FloatPlane, CGFloat, CGFloat?, Int, Int) {
    let width = 150 + trial * 2, height = 100 + trial
    let cx = Float(width) * random.f(0.46, 0.54)
    let cy = Float(height) * random.f(0.48, 0.58)
    let rx = Float(width) * random.f(0.32, 0.43)
    let ry = Float(height) * random.f(0.34, 0.46)
    let body = SIMD3<Float>(random.f(0.9, 1.0), random.f(0.86, 0.97), random.f(0.8, 0.95))
    let eyeSep = rx * random.f(0.32, 0.42)
    let eyeY = cy - ry * random.f(0.05, 0.22)
    let eyeRX = random.f(5, 8), eyeRY = random.f(5.5, 8.5)
    let mouthY = cy + ry * random.f(0.2, 0.35)
    let mouthRX = random.f(4.5, 7), mouthRY = random.f(3, 5)
    let drawEyes = trial % 5 != 4
    var bitmap = Bitmap(width: width, height: height)
    var mask = FloatPlane(width: width, height: height)
    func ellipse(_ x: Int, _ y: Int, _ ex: Float, _ ey: Float, _ erx: Float, _ ery: Float) -> Float {
        let dx = (Float(x) + 0.5 - ex) / erx, dy = (Float(y) + 0.5 - ey) / ery
        return dx * dx + dy * dy
    }
    for y in 0..<height {
        for x in 0..<width {
            let d = ellipse(x, y, cx, cy, rx, ry)
            guard d <= 1 else {
                bitmap.setRGBA(x: x, y: y, SIMD4(0.93, 0.9, 0.88, 1))
                continue
            }
            mask[x, y] = 1
            var c = d > 0.9 ? SIMD3<Float>(0.35, 0.22, 0.18) : body
            if drawEyes {
                for side: Float in [-1, 1] where ellipse(x, y, cx + side * eyeSep, eyeY, eyeRX, eyeRY) <= 1 {
                    c = SIMD3(0.25, 0.15, 0.12)
                }
            }
            if ellipse(x, y, cx, mouthY, mouthRX, mouthRY) <= 1 { c = SIMD3(0.9, 0.5, 0.5) }
            let shade = Float((x * 3 + y * 5 + trial) % 5) * 0.002
            bitmap.setRGBA(x: x, y: y, SIMD4(min(1, c.x + shade), c.y, c.z, 1))
        }
    }
    let scaleX = CGFloat(random.range(1.0, 2.5))
    let scaleY: CGFloat? = trial % 3 == 0 ? nil : CGFloat(scaleX * CGFloat(random.range(0.7, 1.3)))
    return (bitmap, mask, scaleX, scaleY, Int(Double(width) * Double(scaleX)), Int(Double(height) * Double(scaleY ?? scaleX)))
}

@Test func phase3CMascotFaceParityTwentySeeds() {
    var random = Phase3CRandom(state: 0x51A7_C002)
    var found = 0, missing = 0
    for trial in 0..<20 {
        let (bitmap, mask, scaleX, scaleY, imageWidth, imageHeight) = phase3CMascotScene(trial: trial, &random)
        let swift = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: scaleX,
                                               scaleYToOriginal: scaleY, imageWidth: imageWidth, imageHeight: imageHeight,
                                               backend: .swift)
        let rust = MascotFaceEstimator.layout(bitmap: bitmap, subjectMask: mask, scaleToOriginal: scaleX,
                                              scaleYToOriginal: scaleY, imageWidth: imageWidth, imageHeight: imageHeight,
                                              backend: .rust)
        switch (swift, rust) {
        case (nil, nil):
            missing += 1
        case let (a?, b?):
            #expect(a == b, "trial \(trial)")
            #expect(a.confidence.bitPattern == b.confidence.bitPattern, "trial \(trial) confidence")
            func rectBits(_ r: CGRect) -> [UInt64] {
                [UInt64(r.origin.x.bitPattern), UInt64(r.origin.y.bitPattern), UInt64(r.size.width.bitPattern), UInt64(r.size.height.bitPattern)]
            }
            #expect(rectBits(a.headRect) == rectBits(b.headRect), "trial \(trial) head")
            #expect(rectBits(a.eyeLeftRect) == rectBits(b.eyeLeftRect), "trial \(trial) eyeLeft")
            #expect(rectBits(a.eyeRightRect) == rectBits(b.eyeRightRect), "trial \(trial) eyeRight")
            #expect(rectBits(a.mouthRect) == rectBits(b.mouthRect), "trial \(trial) mouth")
            let la = (a.eyeLeftLandmarks + a.eyeRightLandmarks).flatMap { [$0.x.bitPattern, $0.y.bitPattern] }
            let lb = (b.eyeLeftLandmarks + b.eyeRightLandmarks).flatMap { [$0.x.bitPattern, $0.y.bitPattern] }
            #expect(la == lb, "trial \(trial) landmarks")
            found += 1
        default:
            Issue.record("trial \(trial) found mismatch")
        }
    }
    #expect(found >= 10 && missing > 0)
}

private struct Phase3CHairScene {
    let rig: AvatarRig
    let layers: [String: Bitmap]
}

private func phase3CHairScene(trial: Int, _ random: inout Phase3CRandom) -> Phase3CHairScene {
    let width = 150 + trial * 2, height = 176 + trial
    let blobW = Float(width) * random.f(0.74, 0.84)
    let blobH = Float(height) * random.f(0.8, 0.88)
    let cx = Float(width) * 0.5
    let top = Float(height) * random.f(0.04, 0.07)
    let cy = top + blobH * 0.5
    var mask = FloatPlane(width: width, height: height)
    for y in 0..<height {
        for x in 0..<width {
            let dx = (Float(x) + 0.5 - cx) / (blobW * 0.5)
            let dy = (Float(y) + 0.5 - cy) / (blobH * 0.5)
            if dx * dx + dy * dy <= 1 { mask[x, y] = 1 }
        }
    }
    let headRect = CGRect(x: Double(cx - blobW * 0.24), y: Double(top + blobH * 0.09),
                          width: Double(blobW * 0.48), height: Double(blobH * 0.45))
    let eyeY = headRect.minY + headRect.height * 0.48
    let eyeW = headRect.width * 0.16, eyeH = headRect.height * 0.11
    let eyeLeft = CGRect(x: headRect.midX - headRect.width * 0.25, y: eyeY, width: eyeW, height: eyeH)
    let eyeRight = CGRect(x: headRect.midX + headRect.width * 0.25 - eyeW, y: eyeY + 1, width: eyeW, height: eyeH)
    let mouth = CGRect(x: headRect.midX - headRect.width * 0.1, y: headRect.minY + headRect.height * 0.7,
                       width: headRect.width * 0.2, height: headRect.height * 0.09)
    let layout = FaceLayout(headRect: headRect, eyeLeftRect: eyeLeft, eyeRightRect: eyeRight,
                            mouthRect: mouth, confidence: 0.8)
    let plan = PartPlanner.plan(layout: layout, subjectMask: mask, imageWidth: width, imageHeight: height,
                                backend: .swift)
    let rig = BindingSynthesizer.makeRig(plan: plan)
    let bodyPart = rig.parts.first { $0.id == "body" }!
    let headPart = rig.parts.first { $0.id == "head" }!
    let hair = SIMD3<Float>(random.f(0.18, 0.36), random.f(0.12, 0.26), random.f(0.15, 0.3))
    let skin = SIMD3<Float>(random.f(0.84, 0.98), random.f(0.72, 0.86), random.f(0.62, 0.78))
    let cloth = SIMD3<Float>(random.f(0.25, 0.55), random.f(0.3, 0.55), random.f(0.45, 0.75))
    let subject = bodyPart.rect
    let head = headPart.rect
    var picture = Bitmap(width: width, height: height)
    let hairCenter = CGPoint(x: head.midX, y: head.minY + head.height * 0.55)
    let hairRX = head.width * 0.66, hairRY = head.height * 0.86
    let faceRX = head.width * 0.34, faceRY = head.height * 0.34
    let faceCenter = CGPoint(x: head.midX, y: head.minY + head.height * 0.56)
    let clothCenter = CGPoint(x: subject.midX, y: subject.maxY - subject.height * 0.22)
    let clothRX = subject.width * 0.4, clothRY = subject.height * 0.34
    for y in 0..<height {
        for x in 0..<width {
            let fx = Float(x) + 0.5, fy = Float(y) + 0.5
            let hx = (fx - Float(hairCenter.x)) / Float(hairRX)
            let hy = (fy - Float(hairCenter.y)) / Float(hairRY)
            let gx = (fx - Float(faceCenter.x)) / Float(faceRX)
            let gy = (fy - Float(faceCenter.y)) / Float(faceRY)
            let bx = (fx - Float(clothCenter.x)) / Float(clothRX)
            let by = (fy - Float(clothCenter.y)) / Float(clothRY)
            var color = SIMD3<Float>(0, 0, 0)
            var alpha: Float = 0
            if bx * bx + by * by <= 1 { color = cloth; alpha = 1 }
            if hx * hx + hy * hy <= 1 {
                color = hair
                alpha = 1
            }
            if gx * gx + gy * gy <= 1 && fy < Float(head.maxY) {
                color = skin
                alpha = 1
            }
            if fx >= Float(eyeLeft.minX), fx < Float(eyeLeft.maxX), fy >= Float(eyeLeft.minY), fy < Float(eyeLeft.maxY) {
                color = SIMD3(0.16, 0.12, 0.14)
                alpha = 1
            }
            if fx >= Float(eyeRight.minX), fx < Float(eyeRight.maxX), fy >= Float(eyeRight.minY), fy < Float(eyeRight.maxY) {
                color = SIMD3(0.16, 0.12, 0.14)
                alpha = 1
            }
            if fx >= Float(mouth.minX), fx < Float(mouth.maxX), fy >= Float(mouth.minY), fy < Float(mouth.maxY) {
                color = SIMD3(0.78, 0.34, 0.36)
                alpha = 1
            }
            let shade = Float((x * 3 + y * 5 + trial * 7) % 11) * 0.003
            picture.setRGBA(x: x, y: y, SIMD4((color.x + shade) * alpha, color.y * alpha, color.z * alpha, alpha))
        }
    }
    let headLayer = picture.cropped(to: head)
    let bodyLayer = picture.cropped(to: subject)
    return Phase3CHairScene(rig: rig, layers: ["head": headLayer, "body": bodyLayer])
}

private func phase3CKeyBits(_ ops: [DeformationOp]) -> [UInt64] {
    var out: [UInt64] = []
    for op in ops {
        guard case let .warpKeyform(px, py, keys) = op else { continue }
        out.append(UInt64(px.rawValue.utf8.count))
        for b in px.rawValue.utf8 { out.append(UInt64(b)) }
        for b in py.rawValue.utf8 { out.append(UInt64(b)) }
        out.append(UInt64(keys.count))
        for key in keys {
            out.append(UInt64(key.parameterXValue.bitPattern))
            out.append(UInt64(key.parameterYValue.bitPattern))
            out.append(UInt64(key.vertexOffsets.count))
            for o in key.vertexOffsets {
                out.append(UInt64(o.x.bitPattern))
                out.append(UInt64(o.y.bitPattern))
            }
        }
    }
    return out
}

@Test func phase3CFollowingHairParityTwentySeeds() {
    var random = Phase3CRandom(state: 0x51A7_C003)
    var changed = 0, side = 0
    for trial in 0..<20 {
        let scene = phase3CHairScene(trial: trial, &random)
        let swift = FollowingHair.apply(rig: scene.rig, layers: scene.layers, backend: .swift)
        let rust = FollowingHair.apply(rig: scene.rig, layers: scene.layers, backend: .rust)
        switch (swift, rust) {
        case (nil, nil):
            break
        case let (a?, b?):
            changed += 1
            #expect(a.rig.parts.count == b.rig.parts.count, "trial \(trial)")
            #expect(a.rig.parts.map(\.id) == b.rig.parts.map(\.id), "trial \(trial)")
            #expect(a.rig.parts.map(\.mesh.vertices) == b.rig.parts.map(\.mesh.vertices), "trial \(trial)")
            #expect(a.rig.parts.map(\.mesh.depths) == b.rig.parts.map(\.mesh.depths), "trial \(trial)")
            #expect(a.layers.keys.sorted() == b.layers.keys.sorted(), "trial \(trial)")
            for id in a.layers.keys {
                #expect(a.layers[id]?.width == b.layers[id]?.width, "trial \(trial) \(id)")
                #expect(a.layers[id]?.height == b.layers[id]?.height, "trial \(trial) \(id)")
                #expect(a.layers[id]?.pixels == b.layers[id]?.pixels, "trial \(trial) \(id)")
            }
            for (pa, pb) in zip(a.rig.parts, b.rig.parts) {
                #expect(pa.rect == pb.rect, "trial \(trial) rect \(pa.id)")
                #expect(phase3CKeyBits(pa.deformations) == phase3CKeyBits(pb.deformations),
                        "trial \(trial) keyforms \(pa.id)")
            }
            if let sidePart = a.rig.parts.first(where: { $0.id == "hairSide" }) {
                side += 1
                #expect(b.rig.parts.first(where: { $0.id == "hairSide" }) != nil)
                #expect(sidePart.deformations.count == 2)
                #expect(sidePart.mesh.vertexCount == 17 * 13)
            }
            // Reapplying to the changed rig is the already-applied nil path.
            let againSwift = FollowingHair.apply(rig: a.rig, layers: a.layers, backend: .swift)
            let againRust = FollowingHair.apply(rig: a.rig, layers: a.layers, backend: .rust)
            #expect(againSwift == nil && againRust == nil, "trial \(trial) reapply")
        default:
            Issue.record("trial \(trial) nil mismatch")
        }
    }
    #expect(changed > 0)
    #expect(side > 0)
}

@Test func phase3CFollowingHairRejectsOutOfRangeImageDimensionsWithoutTrapping() {
    var random = Phase3CRandom(state: 0x51A7_C005)
    let base = phase3CHairScene(trial: 0, &random)
    let huge = 1 << 33
    let cases: [(String, Int, Int)] = [
        ("width", huge, max(1, base.rig.imageHeight)),
        ("height", max(1, base.rig.imageWidth), huge),
        ("both", huge, huge),
    ]
    for (name, width, height) in cases {
        var rig = base.rig
        rig.imageWidth = width
        rig.imageHeight = height
        // Empty layers keeps the Swift fallback from allocating a huge picture.
        let swift = FollowingHair.apply(rig: rig, layers: [:], backend: .swift)
        let rust = FollowingHair.apply(rig: rig, layers: [:], backend: .rust)
        switch (swift, rust) {
        case (nil, nil):
            break
        default:
            Issue.record("\(name): Swift and Rust results differ")
        }
    }
}

@Test func phase3CPoseSweepParityTwentySeeds() {
    var random = Phase3CRandom(state: 0x51A7_C004)
    var rejected = 0, review = 0, accepted = 0
    for trial in 0..<20 {
        let (source, mask, plan) = phase3CMatteScene(trial: trial, &random)
        _ = source
        let rig = BindingSynthesizer.makeRig(plan: plan)
        var coverage: [String: FloatPlane] = [:]
        var unknown: [String: FloatPlane] = [:]
        for (i, part) in rig.parts.enumerated() {
            let w = max(4, Int(part.rect.width.rounded()) / 8)
            let h = max(4, Int(part.rect.height.rounded()) / 8)
            var plane = FloatPlane(width: w, height: h, fill: 1)
            var u = plane
            for y in 0..<h {
                for x in 0..<w {
                    let value = Float(((x * 3 + y * 5 + i * 7 + trial) % 11)) / 10
                    if value < 0.2 { plane[x, y] = 0.35 }
                    if (x + y + i) % 6 == 0 { u[x, y] = 0.5 }
                }
            }
            coverage[part.id] = plane
            if trial % 2 == 0 { unknown[part.id] = u }
        }
        let thresholds = trial % 3 == 0
            ? RigIntegrityThresholds(maximumHoleArea: 0, maximumGhostArea: 0, maximumUnknownExposure: 0)
            : (trial % 3 == 1
                ? RigIntegrityThresholds(maximumHoleArea: 0.002, maximumGhostArea: 0.01)
                : RigIntegrityThresholds(maximumHoleArea: 1, maximumGhostArea: 1, maximumUnknownExposure: 1))
        let yaws: [Float] = trial % 2 == 0 ? [-20, -10, 0, 10, 20] : [-15, 0, 15]
        let pitches: [Float] = [-6, 0, 4]
        let sweep = PoseSweepPlan(yawDegrees: yaws, pitchDegrees: pitches, thresholds: thresholds,
                                  rasterResolution: 32)
        let swift = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                                unknownCoverageByPartID: unknown, backend: .swift)
        let rust = PoseSweepValidator.validate(rig: rig, plan: sweep, alphaCoverageByPartID: coverage,
                                               unknownCoverageByPartID: unknown, backend: .rust)
        #expect(swift.metricsByPose.count == rust.metricsByPose.count, "trial \(trial)")
        #expect(swift.dispositionsByPose == rust.dispositionsByPose, "trial \(trial)")
        #expect(swift.validatedPoseLimits == rust.validatedPoseLimits, "trial \(trial)")
        #expect(swift.safetyPoseLimits == rust.safetyPoseLimits, "trial \(trial)")
        for (sample, sm) in swift.metricsByPose {
            guard let rm = rust.metricsByPose[sample] else { Issue.record("missing sample"); continue }
            #expect(sm.meshInversionCount == rm.meshInversionCount, "trial \(trial)")
            #expect(sm.nonFiniteVertexCount == rm.nonFiniteVertexCount, "trial \(trial)")
            #expect(sm.holeArea.bitPattern == rm.holeArea.bitPattern, "trial \(trial) hole")
            #expect(sm.ghostArea.bitPattern == rm.ghostArea.bitPattern, "trial \(trial) ghost")
            #expect(sm.unknownExposure.bitPattern == rm.unknownExposure.bitPattern, "trial \(trial) unknown")
        }
        for d in swift.dispositionsByPose.values {
            switch d {
            case .rejected: rejected += 1
            case .requiresReview: review += 1
            case .accepted: accepted += 1
            }
        }
    }
    #expect(rejected + review + accepted > 0)
}
#endif
