import ArilsRigPortable
@testable import ArilsPartInference
import CoreGraphics
import Foundation
import simd
import Testing

/// A small character drawn from parts: back hair behind the head, a face whose
/// skin goes on under the fringe, a fringe, a neck and a shirt. The canvas is
/// the picture itself. `dressed` adds legs, a skirt wider than them and two arms.
struct Drawn {
    static let width = 96, height = 128
    let order: [String]
    let colours: [String: (UInt8, UInt8, UInt8)]
    let covers: (String, Int, Int) -> Bool

    static let plainOrder = ["back hair", "topwear", "neck", "face", "front hair"]
    static let plainColours: [String: (UInt8, UInt8, UInt8)] = [
        "back hair": (60, 40, 30), "topwear": (240, 240, 245), "neck": (230, 200, 190),
        "face": (240, 205, 190), "front hair": (90, 60, 40),
    ]
    static func plainCovers(_ tag: String, _ x: Int, _ y: Int) -> Bool {
        switch tag {
        case "back hair": (26..<70).contains(x) && (8..<72).contains(y)
        case "topwear": (30..<66).contains(x) && (60..<124).contains(y)
        case "neck": (42..<54).contains(x) && (50..<64).contains(y)
        case "face": (36..<60).contains(x) && (14..<56).contains(y)
        case "front hair": (32..<64).contains(x) && (12..<26).contains(y)
        default: false
        }
    }

    /// Shirt to the waist, shorts below it, legs under the shorts, an arm hanging on each side.
    static func dressed(sleeveOverShirt: Bool = false) -> Drawn {
        var colours = plainColours
        colours["legwear"] = (235, 195, 180); colours["bottomwear"] = (30, 30, 40); colours["handwear"] = (200, 30, 40)
        return Drawn(order: ["back hair", "legwear", "bottomwear", "topwear", "neck", "handwear", "face", "front hair"],
                     colours: colours) { tag, x, y in
            switch tag {
            case "topwear": (32..<64).contains(x) && (60..<92).contains(y)
            case "bottomwear": (28..<68).contains(x) && (88..<112).contains(y)
            case "legwear": (42..<54).contains(x) && (96..<128).contains(y)
            case "handwear":
                (sleeveOverShirt && (54..<64).contains(x) && (71..<88).contains(y))
                    || (((22..<32).contains(x) || (64..<74).contains(x)) && (62..<104).contains(y))
            default: plainCovers(tag, x, y)
            }
        }
    }

    let parts: PartLayers
    let source: Bitmap
    let build: RigLayerBuild

    init(order: [String] = Drawn.plainOrder, colours: [String: (UInt8, UInt8, UInt8)] = Drawn.plainColours,
         covers: @escaping (String, Int, Int) -> Bool = Drawn.plainCovers) {
        self.order = order
        self.colours = colours
        self.covers = covers
        let w = Self.width, h = Self.height
        let tags = order + ["head"]
        var layers: [[UInt8]] = []
        for tag in tags {
            var layer = [UInt8](repeating: 0, count: w * h * 4)
            if let c = colours[tag] {
                for y in 0..<h { for x in 0..<w where covers(tag, x, y) {
                    let i = (y * w + x) * 4
                    layer[i] = c.0; layer[i + 1] = c.1; layer[i + 2] = c.2; layer[i + 3] = 255
                }}
            }
            layers.append(layer)
        }
        var bitmap = Bitmap(width: w, height: h)
        for y in 0..<h { for x in 0..<w {
            guard let top = order.last(where: { covers($0, x, y) }), let c = colours[top] else { continue }
            bitmap.setRGBA(x: x, y: y, SIMD4(Float(c.0) / 255, Float(c.1) / 255, Float(c.2) / 255, 1))
        }}
        source = bitmap
        parts = PartLayers(tags: tags, width: w, height: h, layers: layers, canvas: [UInt8](repeating: 0, count: w * h * 4),
                           mapping: PartCanvasMapping(sourceWidth: w, sourceHeight: h, cropX: 0, cropY: 0, padX: 0, padY: 0,
                                                      paddedWidth: w, paddedHeight: h, canvasWidth: w, canvasHeight: h),
                           headBox: nil, timings: [:])
        let mask = FloatPlane(width: w, height: h, values: (0..<(w * h)).map { bitmap.alpha(x: $0 % w, y: $0 / w) })
        let layout = FaceLayout(
            headRect: CGRect(x: 28, y: 8, width: 40, height: 50),
            eyeLeftRect: CGRect(x: 39, y: 30, width: 8, height: 5), eyeRightRect: CGRect(x: 51, y: 30, width: 8, height: 5),
            mouthRect: CGRect(x: 44, y: 44, width: 8, height: 3), confidence: 1)
        build = RigLayerBuilder.build(source: bitmap, analysisMask: mask, extractionMask: mask, layout: layout,
                                      maskIsAuthoritative: true)
    }

    func applied() throws -> (build: RigLayerBuild, summary: PartParallax.Summary) {
        let depth = try FixedPartDepth().estimate(parts)
        return try #require(PartParallax.apply(to: build, source: source, parts: parts, depth: depth,
                                               drawOrder: PartModelDescription.defaultDrawOrderForTests))
    }
}

extension PartModelDescription {
    /// The lab's draw order (`layers.DRAW_ORDER`).
    static let defaultDrawOrderForTests = [
        "wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck", "neckwear", "handwear",
        "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite", "irides", "eyelash", "eyebrow", "eyewear",
        "front hair", "headwear", "objects",
    ]
}

private func parallaxKeys(_ part: AvatarPart) -> [WarpKeyformKey]? {
    for case let .warpKeyform(x, y, keys) in part.deformations where x == .angleX && y == .angleY { return keys }
    return nil
}

private func key(_ keys: [WarpKeyformKey], _ x: Float, _ y: Float) -> WarpKeyformKey? {
    keys.first { $0.parameterXValue == x && $0.parameterYValue == y }
}

@Test func hairBecomesLayersOfItsOwnAroundTheStandardOnes() throws {
    let drawn = Drawn()
    let (build, summary) = try drawn.applied()
    #expect(summary.addedParts == [PartParallax.hairFrontID, PartParallax.hairBackID])
    let front = try #require(build.rig.part(withID: PartParallax.hairFrontID))
    let back = try #require(build.rig.part(withID: PartParallax.hairBackID))
    let head = try #require(build.rig.firstPart(ofKind: .head))
    #expect(front.kind == .hairFront && front.parentID == head.id && front.zOrder > 31)
    #expect(back.kind == .hairBack && back.parentID == head.parentID && back.zOrder < 0)
    // Every standard part is still there, blink and mouth included.
    for part in drawn.build.rig.parts { #expect(build.rig.part(withID: part.id) != nil) }
    // The back hair sways on its own layer now, not as strips of the body.
    let body = try #require(build.rig.part(withID: "body"))
    #expect(!body.deformations.contains { if case .regionSway(.hairBackSway, _, _, _, _) = $0 { true } else { false } })
    #expect(back.deformations.contains { if case .regionSway(.hairBackSway, _, _, _, _) = $0 { true } else { false } })
    #expect(build.layers[PartParallax.hairFrontID] != nil && build.layers[PartParallax.hairBackID] != nil)
}

@Test func theFringeLeavesTheFaceUnderItOnTheHeadLayer() throws {
    let drawn = Drawn()
    let (build, _) = try drawn.applied()
    let head = try #require(build.rig.firstPart(ofKind: .head))
    let before = try #require(drawn.build.layers[head.id]), after = try #require(build.layers[head.id])
    // (48, 25): under the fringe, just above the forehead that shows: skin.
    let x = 48 - Int(head.rect.minX)
    let hair = before.rgba(x: x, y: 25 - Int(head.rect.minY)), skin = after.rgba(x: x, y: 25 - Int(head.rect.minY))
    #expect(abs(hair.x - 90 / 255) < 0.02)
    #expect(skin.w > 0.9 && abs(skin.x / skin.w - 240 / 255) < 0.03 && abs(skin.y / skin.w - 205 / 255) < 0.03)
    // (48, 14): far from any skin that shows, the parts' guess is not used;
    // the hair is gone and the back hair layer behind shows through.
    #expect(after.rgba(x: x, y: 14 - Int(head.rect.minY)).w < 0.05)
    // The fringe layer has it instead.
    let fringe = try #require(build.rig.part(withID: PartParallax.hairFrontID))
    let fringeTexture = try #require(build.layers[PartParallax.hairFrontID])
    let f = fringeTexture.rgba(x: 48 - Int(fringe.rect.minX), y: 18 - Int(fringe.rect.minY))
    #expect(f.w > 0.98 && abs(f.x - 90 / 255) < 0.02)
}

@Test func nearPartsTurnWithTheHeadAndFarOnesAgainstIt() throws {
    let drawn = Drawn()
    let (build, summary) = try drawn.applied()
    #expect(summary.pivotDepth == FixedPartDepth.defaults["face"])
    let frontPart = try #require(build.rig.part(withID: PartParallax.hairFrontID))
    let backPart = try #require(build.rig.part(withID: PartParallax.hairBackID))
    let front = try #require(parallaxKeys(frontPart))
    let back = try #require(parallaxKeys(backPart))
    // At rest nothing moves.
    for keys in [front, back] {
        let rest = try #require(key(keys, 0, 0))
        #expect(rest.vertexOffsets.allSatisfy { $0 == .zero })
    }
    // Turned toward +x: the fringe (nearer than the face) goes with the turn,
    // the back hair against it; the clamp is ±0.3 of depth.
    let right = try #require(key(front, 30, 0)).vertexOffsets
    let backRight = try #require(key(back, 30, 0)).vertexOffsets
    #expect(right.allSatisfy { $0.x > 0 && abs($0.y) < 1e-4 })
    #expect(backRight.allSatisfy { $0.x <= 0 } && backRight.contains { $0.x < 0 })
    // Toward the shoulders the back hair stays with the body, and the body
    // keeps the standard motion (in the app it turns after the head).
    let lowest = try #require(backPart.mesh.vertices.indices.max { backPart.mesh.vertices[$0].y < backPart.mesh.vertices[$1].y })
    #expect(abs(backRight[lowest].x) < 0.5 * abs(backRight.map(\.x).min() ?? 0))
    for id in ["body", "neckSeam"] {
        if let part = build.rig.part(withID: id) { #expect(parallaxKeys(part) == nil, "\(id)") }
    }
    // Looking up (positive pitch), near parts rise: image y decreases.
    let up = try #require(key(front, 0, 30))
    #expect(up.vertexOffsets.allSatisfy { $0.y < 0 })
    // Shift = 0.07 × canvas width × clamp(face − depth) × weight(1).
    let expected = 0.07 * Float(Drawn.width) * min(0.3, FixedPartDepth.defaults["face"]! - FixedPartDepth.defaults["front hair"]!)
    #expect(abs(right[0].x - expected) < 0.01)
}

@Test func aHiddenAreaTakesTheColourOfThePartWhereItShows() {
    // Two parts on an 8×8 canvas: the back one shows red on the left half and
    // is guessed green under the front one on the right half.
    let w = 8, h = 8
    var back = [UInt8](repeating: 0, count: w * h * 4), front = back
    for y in 0..<h { for x in 0..<w {
        let i = (y * w + x) * 4
        back[i + 3] = 255
        if x < 4 { back[i] = 255 } else { back[i + 1] = 255; front[i + 2] = 255; front[i + 3] = 255 }
    }}
    let result = CanvasPlanes.hiddenColoursFromShown([back, front], width: w, height: h)
    let hidden = (2 * w + 6) * 4
    #expect(result[0][hidden] > 200 && result[0][hidden + 1] < 50)
    // What shows keeps its own colour, and the front part is untouched.
    #expect(result[0][(2 * w + 1) * 4] == 255)
    #expect(result[1] == front)
}

@Test func theHemAndArmsBecomeLayersThePointerCanPull() throws {
    let drawn = Drawn.dressed()
    let (build, summary) = try drawn.applied()
    for id in [PartParallax.hemID, PartParallax.armLeftID, PartParallax.armRightID] {
        #expect(summary.addedParts.contains(id))
        for descriptor in ClothPullParameters.descriptors(id) {
            #expect(build.rig.parameters.contains { $0.id == descriptor.id }, "\(descriptor.id)")
        }
    }
    // The arms sway on their own layers, not as strips of the body.
    let body = try #require(build.rig.part(withID: "body"))
    #expect(!body.deformations.contains {
        if case .regionSway(.armLeftSway, _, _, _, _) = $0 { true } else { false }
    })

    // A pull pinches the cloth and draws it toward the viewer: held low on
    // the skirt's left side, the cloth around the spot gathers toward it,
    // and the spot leans after the hand; the waist, the other side and the
    // cloth over the legs stay.
    let hem = try #require(build.rig.part(withID: PartParallax.hemID))
    let hemPinch = try #require(pinch(hem))
    #expect(hemPinch.heldX == ClothPullParameters.grab(PartParallax.hemID) && hemPinch.pull == ClothPullParameters.pull(PartParallax.hemID))
    let v = hem.mesh.vertices
    func nearest(_ x: Float, _ y: Float) -> Int { v.indices.min { simd_distance(v[$0], SIMD2(x, y)) < simd_distance(v[$1], SIMD2(x, y)) }! }
    let spot = SIMD2<Float>(32, 110)
    func moved(_ i: Int, pull: Float = 0, lean: SIMD2<Float> = .zero) -> SIMD2<Float> {
        hemPinch.displacement(at: v[i], index: i, held: spot, pull: pull, lean: lean)
    }
    let held = nearest(32, 110), beside = nearest(35, 110), above = nearest(32, 106)
    let waist = nearest(32, 88), far = nearest(64, 110), overLegs = nearest(48, 104)
    #expect(moved(beside, pull: 1).x < -0.5 && moved(above, pull: 1).y > 0.2, "\(moved(beside, pull: 1)) \(moved(above, pull: 1))")
    #expect(simd_length(moved(held, pull: 1)) < 0.5 * abs(moved(beside, pull: 1).x))
    #expect(moved(held, lean: SIMD2(1, 0)).x > 1 && moved(held, lean: SIMD2(0, 1)).y > 0.5)
    // Waist stays anchored, while opaque skirt over hidden See-through thighs
    // stays free so pulling it reveals the legs painted behind on `body`.
    #expect(hemPinch.freedom[waist] < 0.05 && hemPinch.freedom[overLegs] > 0.5 && hemPinch.freedom[held] > 0.8)
    #expect(simd_length(moved(far, pull: 1, lean: SIMD2(1, 1))) < 0.05)

    // A sleeve gathers toward the held spot across the sleeve and cuff; the
    // shoulder and fingertips stay firm, and the arm carries shoulder rotation.
    let arm = try #require(build.rig.part(withID: PartParallax.armRightID))
    #expect(arm.deformations.contains {
        if case .rotate(.armRightAngle, _, _) = $0 { return true }
        return false
    })
    let armPinch = try #require(pinch(arm))
    let a = arm.mesh.vertices
    func armVertex(_ x: Float, _ y: Float) -> Int { a.indices.min { simd_distance(a[$0], SIMD2(x, y)) < simd_distance(a[$1], SIMD2(x, y)) }! }
    let sleeve = armVertex(69, 88), shoulder = armVertex(69, 62), cuff = armVertex(69, 103)
    #expect(armPinch.freedom[sleeve] > 0.5 && armPinch.freedom[shoulder] < 0.2 && armPinch.freedom[cuff] < 0.2)
    let gathered = armPinch.displacement(at: a[sleeve], index: sleeve, held: SIMD2(69, 83), pull: 1, lean: .zero)
    #expect(gathered.y < -0.3, "\(gathered)")

    // Where the skirt showed over the legs, the body now shows the legs; the
    // hem layer has the skirt's own colour there.
    let bodyLayer = try #require(build.layers["body"])
    let o = (x: Int(body.rect.minX), y: Int(body.rect.minY))
    let leg = bodyLayer.rgba(x: 48 - o.x, y: 100 - o.y)
    #expect(leg.w > 0.9 && leg.x / leg.w > 0.85, "\(leg)")
    let hemLayer = try #require(build.layers[PartParallax.hemID])
    let skirt = hemLayer.rgba(x: 48 - Int(hem.rect.minX), y: 100 - Int(hem.rect.minY))
    #expect(skirt.w > 0.9 && skirt.x / skirt.w < 0.2, "\(skirt)")
    // Outside the shirt and skirt, where an arm was, nothing stays behind.
    let bare = bodyLayer.rgba(x: 24 - o.x, y: 96 - o.y)
    #expect(bare.w < 0.05, "\(bare)")
}

/// A piece's pinch.
private func pinch(_ part: AvatarPart) -> ClothPinch? {
    for case let .clothPinch(pinch) in part.deformations { return pinch }
    return nil
}

@Test func aDressSkirtThePartsCallTheTopIsPulledWithTheHem() throws {
    // The top goes on below the waist (a dress): there it hangs with the
    // skirt, on the hem's layer; the bodice stays with the body.
    let base = Drawn.dressed()
    let dress = Drawn(order: base.order, colours: base.colours) { tag, x, y in
        tag == "topwear" ? (32..<64).contains(x) && (60..<120).contains(y) : base.covers(tag, x, y)
    }
    let (build, _) = try dress.applied()
    let hem = try #require(build.rig.part(withID: PartParallax.hemID))
    let layer = try #require(build.layers[PartParallax.hemID])
    func shows(_ x: Int, _ y: Int) -> Bool {
        let lx = x - Int(hem.rect.minX), ly = y - Int(hem.rect.minY)
        return lx >= 0 && ly >= 0 && lx < layer.width && ly < layer.height && layer.alpha(x: lx, y: ly) > 0.5
    }
    #expect(shows(36, 116))
    #expect(!shows(36, 70))
}

@Test func withoutClothesThereIsNothingToPull() throws {
    let (build, summary) = try Drawn().applied()
    #expect(!summary.addedParts.contains(PartParallax.hemID))
    #expect(!build.rig.parameters.contains { $0.id == ClothPullParameters.grab(PartParallax.hemID) })
}

@Test func aPressOnTheSkirtTakesHoldOfTheClothThereAndADragPullsIt() throws {
    let (build, _) = try Drawn.dressed().applied()
    func covers(_ part: AvatarPart, _ point: SIMD2<Float>) -> Bool {
        guard let layer = build.layers[part.id] else { return false }
        let x = Int(point.x - Float(part.rect.minX)), y = Int(point.y - Float(part.rect.minY))
        return x >= 0 && y >= 0 && x < layer.width && y < layer.height && layer.alpha(x: x, y: y) > 0.5
    }
    let grip = try #require(ClothGrip.grab(rig: build.rig, at: SIMD2(34, 108), covers: covers))
    #expect(grip.partID == PartParallax.hemID && grip.pullX == ClothPullParameters.pullX(PartParallax.hemID))
    #expect(grip.grabValue.x < 0.35 && grip.grabValue.y > 0.6, "\(grip.grabValue)")
    // The held point stays under the hand: a drag of one reach is a full pull.
    let pulled = grip.offset(at: SIMD2(34 + grip.reach.x, 108 + grip.reach.y))
    #expect(abs(pulled.x - 1) < 0.01 && abs(pulled.y - 1) < 0.01)
    // An arm is held by its sleeve; its fingertips stay firm, opaque skirt over
    // hidden See-through legs is grabbable, and bare legs below the skirt are not clothing.
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(68, 83), covers: covers)?.partID == PartParallax.armRightID)
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(70, 102), covers: covers) == nil)
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(48, 104), covers: covers)?.partID == PartParallax.hemID)
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(48, 120), covers: covers) == nil)
}

@Test func specksFarFromAPiecesMainRegionsAreDropped() {
    // A 100×100 plane: a large region, a speck hanging just below it (kept,
    // like a jewel on a chain) and a speck far away (dropped).
    let w = 100, h = 100
    var plane = [Float](repeating: 0, count: w * h)
    for y in 10..<50 { for x in 20..<60 { plane[y * w + x] = 1 } }
    for y in 52..<54 { for x in 30..<32 { plane[y * w + x] = 0.6 } }
    for y in 90..<92 { for x in 90..<92 { plane[y * w + x] = 0.6 } }
    let kept = CanvasPlanes.keepingMainRegions(plane, width: w, height: h)
    #expect(kept[30 * w + 30] == 1)
    #expect(kept[52 * w + 30] == 0.6)
    #expect(kept[90 * w + 90] == 0)
    // Two large regions (two arms) both stay.
    var arms = [Float](repeating: 0, count: w * h)
    for y in 10..<60 { for x in 5..<15 { arms[y * w + x] = 1 }; for x in 85..<95 { arms[y * w + x] = 1 } }
    #expect(CanvasPlanes.keepingMainRegions(arms, width: w, height: h) == arms)
}

@Test func surfacePressIncludesSeamsCuffsLegsAndWaistOnSplitClothing() throws {
    // The model can label part of a shirt as the arm in front of it.
    let (build, _) = try Drawn.dressed(sleeveOverShirt: true).applied()
    let vertices = DeformationEvaluator3D(rig: build.rig).evaluate(parameters: [:])
    func press(_ x: Float, _ y: Float) -> SurfaceGrip? {
        SurfaceGrip.hit(rig: build.rig, vertices: vertices, parameters: [:], pose: nil, at: SIMD2(x, y)) { id, uv in
            guard let layer = build.layers[id] else { return 0 }
            let i = min(layer.width - 1, max(0, Int(uv.x * Float(layer.width))))
            let j = min(layer.height - 1, max(0, Int(uv.y * Float(layer.height))))
            return layer.alpha(x: i, y: j)
        }
    }
    #expect(press(4, 5) == nil)
    #expect(press(34, 108)?.partID == PartParallax.hemID)
    #expect(press(68, 83)?.partID == PartParallax.armRightID)
    #expect(press(57, 79)?.partID == PartParallax.armRightID)
    for point in [SIMD2<Float>(70, 102), SIMD2(48, 104), SIMD2(48, 120), SIMD2(48, 88), SIMD2(48, 76),
                  SIMD2(57, 79), SIMD2(68, 83), SIMD2(34, 108)] {
        let contact = try #require(press(point.x, point.y))
        var motion = SurfaceInteraction()
        motion.begin(contact)
        motion.move(to: point + SIMD2(18, 1))
        motion.update(at: 0)
        let pose = try #require(motion.pose)
        var values: [ParameterID: Float] = [:]
        pose.applyPosture(to: &values)
        #expect((values[.bodyAngleZ] ?? 0) > 0)
        if point.x == 68 || point.x == 34 || (point.x == 48 && point.y == 104) {
            #expect(pose.depth > 0, "expected pullable cloth at \(point)")
        } else {
            #expect(pose.depth == 0, "expected non-cloth at \(point)")
            #expect(pose.drape == .zero, "expected zero drape at \(point)")
        }
        // Dragging the firm right-hand tip pivots the arm outward via shoulder
        // rotation (negative angle swings viewer's-right arm to the right).
        if point.x == 70 && point.y == 102 {
            #expect((values[.armRightAngle] ?? 0) < -1)
        }
    }
}

@Test func seeThroughAccessoriesAndEyebrowsBecomeMovableLayersWithBacking() throws {
    var colours = Drawn.plainColours
    colours["legwear"] = (235, 195, 180)
    colours["bottomwear"] = (30, 30, 40)
    colours["neckwear"] = (210, 40, 80)
    colours["wings"] = (240, 240, 255)
    colours["tail"] = (80, 60, 90)
    colours["objects"] = (230, 190, 40)
    colours["eyebrow"] = (55, 35, 25)
    let order = ["wings", "back hair", "tail", "legwear", "bottomwear", "topwear", "neck", "neckwear",
                 "face", "eyebrow", "front hair", "objects"]
    let rich = Drawn(order: order, colours: colours) { tag, x, y in
        switch tag {
        case "wings": ((10..<28).contains(x) || (68..<86).contains(x)) && (58..<92).contains(y)
        case "tail": (66..<86).contains(x) && (94..<116).contains(y)
        case "legwear": (42..<54).contains(x) && (96..<128).contains(y)
        case "bottomwear": (28..<68).contains(x) && (88..<112).contains(y)
        case "topwear": (32..<64).contains(x) && (60..<92).contains(y)
        case "neckwear": (42..<54).contains(x) && (60..<76).contains(y)
        case "eyebrow": ((39..<46).contains(x) || (50..<57).contains(x)) && (25..<28).contains(y)
        case "objects": (30..<38).contains(x) && (90..<112).contains(y)
        default: Drawn.plainCovers(tag, x, y)
        }
    }
    let (build, summary) = try rich.applied()
    for id in [PartParallax.eyebrowID, PartParallax.neckwearID, PartParallax.wingsID,
               PartParallax.tailID, PartParallax.objectsID] {
        #expect(summary.addedParts.contains(id), "expected layer \(id)")
        #expect(build.rig.part(withID: id) != nil)
        #expect(build.layers[id] != nil)
    }
    // Eyebrow sits between eyes and front hair on the head, and leaves clean skin on `head`.
    let brow = try #require(build.rig.part(withID: PartParallax.eyebrowID))
    #expect(brow.parentID == "head" && brow.zOrder == 35)
    let head = try #require(build.rig.firstPart(ofKind: .head))
    let headLayer = try #require(build.layers[head.id])
    let underBrow = headLayer.rgba(x: 42 - Int(head.rect.minX), y: 26 - Int(head.rect.minY))
    #expect(underBrow.w > 0.9 && underBrow.x / underBrow.w > 0.85, "expected face skin under eyebrow: \(underBrow)")

    // Pulling neckwear and hanging objects in front of torso/skirt works without torso blocking.
    let vertices = DeformationEvaluator3D(rig: build.rig).evaluate(parameters: [:])
    func hit(_ x: Float, _ y: Float) -> SurfaceGrip? {
        SurfaceGrip.hit(rig: build.rig, vertices: vertices, parameters: [:], pose: nil, at: SIMD2(x, y)) { id, uv in
            guard let layer = build.layers[id] else { return 0 }
            let i = min(layer.width - 1, max(0, Int(uv.x * Float(layer.width))))
            let j = min(layer.height - 1, max(0, Int(uv.y * Float(layer.height))))
            return layer.alpha(x: i, y: j)
        }
    }
    for (pt, expectedID) in [(SIMD2<Float>(48, 72), PartParallax.neckwearID),
                             (SIMD2<Float>(16, 75), PartParallax.wingsID),
                             (SIMD2<Float>(78, 106), PartParallax.tailID),
                             (SIMD2<Float>(34, 104), PartParallax.objectsID)] {
        let grip = try #require(hit(pt.x, pt.y), "expected hit at \(pt)")
        #expect(grip.partID == expectedID, "expected \(expectedID) at \(pt), got \(grip.partID)")
        var interaction = SurfaceInteraction()
        interaction.begin(grip)
        interaction.move(to: pt + SIMD2(16, 4))
        for f in 0...30 { interaction.update(at: Double(f) / 60) }
        let pose = try #require(interaction.pose)
        #expect(pose.depth > 0, "expected fabric pinch for \(expectedID)")
    }
}

@Test func boxBlurMatchesTheNaiveWindowMeanForOneAndFourChannels() {
    let width = 19, height = 13, radius = 2
    var state: UInt32 = 1
    func next() -> Float {
        state = state &* 1664525 &+ 1013904223
        return Float((state >> 8) % 1000) / 1000
    }
    func naive(_ plane: [Float], _ w: Int, _ h: Int, _ channels: Int, _ r: Int) -> [Float] {
        var out = [Float](repeating: 0, count: w * h * channels)
        for y in 0..<h {
            for x in 0..<w {
                let y0 = max(0, y - r), y1 = min(h, y + r + 1)
                let x0 = max(0, x - r), x1 = min(w, x + r + 1)
                for c in 0..<channels {
                    var sum: Float = 0
                    for yy in y0..<y1 {
                        for xx in x0..<x1 { sum += plane[(yy * w + xx) * channels + c] }
                    }
                    out[(y * w + x) * channels + c] = sum / Float((y1 - y0) * (x1 - x0))
                }
            }
        }
        return out
    }
    for channels in [1, 4] {
        let plane = (0..<(width * height * channels)).map { _ in next() }
        let fast = CanvasPlanes.boxBlur(plane, width: width, height: height, channels: channels, radius: radius)
        let slow = naive(plane, width, height, channels, radius)
        #expect(zip(fast, slow).allSatisfy { abs($0 - $1) < 1e-4 })
    }
}

@Test func tinyHairStaysOnTheHeadWhenItCannotBecomeALayer() throws {
    // A 6x2 fringe (12 alpha mass, below the 64 threshold) must not be erased
    // from the head layer without a hairFrontParts layer to replace it.
    let tiny = Drawn(order: Drawn.plainOrder, colours: Drawn.plainColours) { tag, x, y in
        if tag == "front hair" { return (50..<56).contains(x) && (14..<16).contains(y) }
        return Drawn.plainCovers(tag, x, y)
    }
    let (build, summary) = try tiny.applied()
    #expect(!summary.addedParts.contains(PartParallax.hairFrontID))
    let head = try #require(build.rig.firstPart(ofKind: .head))
    let before = try #require(tiny.build.layers[head.id])
    let after = try #require(build.layers[head.id])
    let x = 52 - Int(head.rect.minX), y = 15 - Int(head.rect.minY)
    let original = before.rgba(x: x, y: y), kept = after.rgba(x: x, y: y)
    #expect(original.w > 0.9 && abs(original.x / original.w - 90 / 255) < 0.04)
    #expect(kept.w > 0.9 && abs(kept.x / kept.w - 90 / 255) < 0.04 && abs(kept.y / kept.w - 60 / 255) < 0.04)
}

@Test func anArmBelowTheExtractionThresholdStaysOnTheBody() throws {
    // Only the viewer-left hand is large enough to become an arm layer. The
    // right one must be at least a fifth of it: anything smaller counts as a
    // speck and was never cut from the body, so it could not disappear.
    let base = Drawn.dressed()
    let asymmetric = Drawn(order: base.order, colours: base.colours) { tag, x, y in
        if tag == "bottomwear" { return false }
        if tag == "handwear" {
            if (22..<25).contains(x) && (96..<99).contains(y) { return true }
            return (67..<69).contains(x) && y == 97
        }
        return base.covers(tag, x, y)
    }
    let (build, summary) = try asymmetric.applied()
    #expect(summary.addedParts.contains(PartParallax.armLeftID))
    #expect(!summary.addedParts.contains(PartParallax.armRightID))
    let body = try #require(build.rig.part(withID: "body"))
    let bodyLayer = try #require(build.layers["body"])
    for x in 67..<69 {
        let kept = bodyLayer.rgba(x: x - Int(body.rect.minX), y: 97 - Int(body.rect.minY))
        #expect(kept.w > 0.9 && kept.x / kept.w > 0.7, "right hand should remain on the body: \(kept)")
    }
    // The left hand did move to its own layer.
    let moved = bodyLayer.rgba(x: 23 - Int(body.rect.minX), y: 97 - Int(body.rect.minY))
    #expect(moved.w < 0.1, "left hand should have left the body: \(moved)")
}

/// The plain character painted on an opaque green wall at four times its size,
/// with an estimated cut-out: softer at the outline, and too generous over a
/// narrow gap in the back hair where the wall shows through.
private func onAGreenWall() -> (picture: Bitmap, mask: FloatPlane, layout: FaceLayout, parts: PartLayers) {
    let drawn = Drawn(), k = 4
    let w = Drawn.width * k, h = Drawn.height * k
    var picture = Bitmap(width: w, height: h)
    var mask = FloatPlane(width: w, height: h)
    let wall = SIMD4<Float>(0.1, 0.9, 0.2, 1)
    func inside(_ x: Int, _ y: Int) -> Bool {
        x >= 0 && y >= 0 && x < w && y < h && drawn.source.alpha(x: x / k, y: y / k) > 0.5
    }
    for y in 0..<h { for x in 0..<w {
        guard inside(x, y) else { picture.setRGBA(x: x, y: y, wall); continue }
        let isOutline = !inside(x - 1, y) || !inside(x + 1, y) || !inside(x, y - 1) || !inside(x, y + 1)
        let cover: Float = isOutline ? 0.7 : 1
        var colour = drawn.source.rgba(x: x / k, y: y / k) * cover + wall * (1 - cover)
        var coverage = cover
        if x / k == 29 && (30..<50).contains(y / k) { colour = wall; coverage = 0.85 }
        colour.w = 1
        picture.setRGBA(x: x, y: y, colour)
        mask[x, y] = coverage
    }}
    let f = CGFloat(k)
    func scaled(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) -> CGRect {
        CGRect(x: x * f, y: y * f, width: width * f, height: height * f)
    }
    let layout = FaceLayout(headRect: scaled(28, 8, 40, 50), eyeLeftRect: scaled(39, 30, 8, 5),
                            eyeRightRect: scaled(51, 30, 8, 5), mouthRect: scaled(44, 44, 8, 3), confidence: 1)
    let parts = PartLayers(tags: drawn.parts.tags, width: Drawn.width, height: Drawn.height,
                           layers: drawn.parts.layers, canvas: drawn.parts.canvas,
                           mapping: PartCanvasMapping(sourceWidth: w, sourceHeight: h, cropX: 0, cropY: 0, padX: 0, padY: 0,
                                                      paddedWidth: w, paddedHeight: h,
                                                      canvasWidth: Drawn.width, canvasHeight: Drawn.height),
                           headBox: nil, timings: [:])
    return (picture, mask, layout, parts)
}

@Test func theDepthLayersDoNotBringTheWallBackIntoTheHair() throws {
    let (picture, mask, layout, parts) = onAGreenWall()
    let build = RigLayerBuilder.build(source: picture, analysisMask: mask, extractionMask: mask,
                                      layout: layout, maskIsAuthoritative: false)
    let cleaned = try #require(build.cleanedSource)
    let depth = try FixedPartDepth().estimate(parts)
    func wallInBackHair(_ source: Bitmap) throws -> Float {
        let result = try #require(PartParallax.apply(to: build, source: source, parts: parts, depth: depth,
                                                     drawOrder: PartModelDescription.defaultDrawOrderForTests))
        let layer = try #require(result.build.layers[PartParallax.hairBackID])
        var total: Float = 0
        for y in 0..<layer.height { for x in 0..<layer.width {
            let p = layer.rgba(x: x, y: y)
            total += max(0, p.y - max(p.x, p.z) * 1.15)
        }}
        return total
    }
    // The gap is wall in the picture itself, and gone from the cleaned one.
    #expect(picture.alpha(x: 29 * 4 + 2, y: 40 * 4) == 1 && cleaned.alpha(x: 29 * 4 + 2, y: 40 * 4) < 0.1)
    let before = try wallInBackHair(picture), after = try wallInBackHair(cleaned)
    #expect(before > 100, "the fixture shows no wall to remove: \(before)")
    #expect(after < before * 0.1, "wall left in the back hair: \(after) of \(before)")
}

@Test func theCleanedPictureCarriesTheCutOutOnce() throws {
    let (picture, mask, layout, _) = onAGreenWall()
    let build = RigLayerBuilder.build(source: picture, analysisMask: mask, extractionMask: mask,
                                      layout: layout, maskIsAuthoritative: false)
    let cleaned = try #require(build.cleanedSource)
    // On the shirt's outline the cut-out is 0.7 and nothing is cleaned: the
    // edge keeps the standard layers' sharpened coverage, not its square.
    let x = 30 * 4, y = 100 * 4
    let body = try #require(build.rig.part(withID: "body"))
    let layer = try #require(build.layers["body"])
    let standard = layer.rgba(x: x - Int(body.rect.minX), y: y - Int(body.rect.minY)).w
    #expect(abs(standard - 0.394) < 0.02)
    #expect(abs(cleaned.alpha(x: x, y: y) - standard) < 0.02)
    // A picture with real transparency is used as it is.
    #expect(RigLayerBuilder.build(source: picture, analysisMask: mask, extractionMask: mask,
                                  layout: layout, maskIsAuthoritative: true).cleanedSource == nil)
}

@Test func hiddenColoursSkipBoundaryAt095IsExact() {
    // Two 8x8 layers: back is red on the left, green on the right; the front
    // is blue over the right half with alpha 12 or 13. The hidden fraction of
    // the back layer is 1 - alpha/255: 0.95294 (> 0.95: hidden pass skipped)
    // or 0.94902 (< 0.95: hidden colours spread from the shown half).
    func boundary(alpha: UInt8) -> (back: [UInt8], front: [UInt8]) {
        let w = 8, h = 8
        var back = [UInt8](repeating: 0, count: w * h * 4)
        var front = back
        for y in 0..<h {
            for x in 0..<w {
                let i = (y * w + x) * 4
                back[i + 3] = 255
                if x < 4 {
                    back[i] = 255
                } else {
                    back[i + 1] = 255
                    front[i + 2] = 255
                    front[i + 3] = alpha
                }
            }
        }
        return (back, front)
    }
    let aboveLayers = boundary(alpha: 12)
    let above = CanvasPlanes.hiddenColoursFromShown([aboveLayers.back, aboveLayers.front], width: 8, height: 8)
    #expect(above[0] == aboveLayers.back, "through 0.95294 must skip the hidden pass")
    #expect(above[1] == aboveLayers.front)
    let belowLayers = boundary(alpha: 13)
    let below = CanvasPlanes.hiddenColoursFromShown([belowLayers.back, belowLayers.front], width: 8, height: 8)
    // At x=4,y=0 the hidden green (0,255,0) becomes (5,250,0) from the shown red.
    let hidden = 4 * 4
    #expect(Array(below[0][hidden..<(hidden + 4)]) == [5, 250, 0, 255])
    #expect(below[0] != belowLayers.back, "through 0.94902 must run the hidden pass")
    #expect(below[0][0] == 255, "shown pixels keep their colour")
    #expect(below[1] == belowLayers.front, "the front layer is untouched")
}
