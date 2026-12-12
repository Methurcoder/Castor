import ArilsRigPortable
@testable import ArilsPartInference
import CoreGraphics
import Foundation
import Testing

/// A small character drawn from parts: back hair behind the head, a face whose
/// skin goes on under the fringe, a fringe, a neck and a shirt. The canvas is
/// the picture itself. `dressed` adds legs, shorts and two arms.
private struct Drawn {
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
    static func dressed() -> Drawn {
        var colours = plainColours
        colours["legwear"] = (235, 195, 180); colours["bottomwear"] = (30, 30, 40); colours["handwear"] = (200, 30, 40)
        return Drawn(order: ["back hair", "legwear", "bottomwear", "topwear", "neck", "handwear", "face", "front hair"],
                     colours: colours) { tag, x, y in
            switch tag {
            case "topwear": (32..<64).contains(x) && (60..<92).contains(y)
            case "bottomwear": (32..<64).contains(x) && (88..<108).contains(y)
            case "legwear": (34..<62).contains(x) && (92..<128).contains(y)
            case "handwear": ((22..<32).contains(x) || (64..<74).contains(x)) && (62..<104).contains(y)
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

private extension PartModelDescription {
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
    #expect(summary.addedParts.contains(PartParallax.hemID))
    #expect(summary.addedParts.contains(PartParallax.armLeftID))
    #expect(summary.addedParts.contains(PartParallax.armRightID))
    for pair in ClothPullParameters.pairs {
        #expect(build.rig.parameters.contains { $0.id == pair.x } && build.rig.parameters.contains { $0.id == pair.y })
    }
    // The arms sway on their own layers, not as strips of the body.
    let body = try #require(build.rig.part(withID: "body"))
    #expect(!body.deformations.contains {
        if case .regionSway(.armLeftSway, _, _, _, _) = $0 { true } else { false }
    })

    // The hem's waist stays and its lower edge moves at a full pull.
    let hem = try #require(build.rig.part(withID: PartParallax.hemID))
    guard case let .warpKeyform(px, py, keys) = try #require(hem.deformations.first) else {
        Issue.record("no pull keyform"); return
    }
    #expect(px == .hemPullX && py == .hemPullY)
    let right = try #require(keys.first { $0.parameterXValue == 1 && $0.parameterYValue == 0 })
    let top = hem.mesh.vertices.indices.min { hem.mesh.vertices[$0].y < hem.mesh.vertices[$1].y }!
    let bottom = hem.mesh.vertices.indices.max { hem.mesh.vertices[$0].y < hem.mesh.vertices[$1].y }!
    #expect(abs(right.vertexOffsets[top].x) < 0.01 && right.vertexOffsets[bottom].x > 1)

    // Where the shorts showed, the body now shows the legs behind them; the
    // hem layer has the shorts' own colour there.
    let bodyLayer = try #require(build.layers["body"])
    let o = (x: Int(body.rect.minX), y: Int(body.rect.minY))
    let leg = bodyLayer.rgba(x: 48 - o.x, y: 100 - o.y)
    #expect(leg.w > 0.9 && leg.x / leg.w > 0.85, "\(leg)")
    let hemLayer = try #require(build.layers[PartParallax.hemID])
    let shorts = hemLayer.rgba(x: 48 - Int(hem.rect.minX), y: 100 - Int(hem.rect.minY))
    #expect(shorts.w > 0.9 && shorts.x / shorts.w < 0.2, "\(shorts)")
    // Outside the shirt, where an arm was, nothing stays behind.
    let bare = bodyLayer.rgba(x: 26 - o.x, y: 96 - o.y)
    #expect(bare.w < 0.05, "\(bare)")
}

@Test func withoutClothesThereIsNothingToPull() throws {
    let (build, summary) = try Drawn().applied()
    #expect(!summary.addedParts.contains(PartParallax.hemID))
    #expect(!build.rig.parameters.contains { $0.id == .hemPullX })
}

@Test func aPressOnTheShortsTakesHoldOfTheHemAndADragPullsIt() throws {
    let (build, _) = try Drawn.dressed().applied()
    func covers(_ part: AvatarPart, _ point: SIMD2<Float>) -> Bool {
        guard let layer = build.layers[part.id] else { return false }
        let x = Int(point.x - Float(part.rect.minX)), y = Int(point.y - Float(part.rect.minY))
        return x >= 0 && y >= 0 && x < layer.width && y < layer.height && layer.alpha(x: x, y: y) > 0.5
    }
    let grip = try #require(ClothGrip.grab(rig: build.rig, at: SIMD2(48, 104), covers: covers))
    #expect(grip.partID == PartParallax.hemID && grip.parameterX == .hemPullX)
    // The held point stays under the hand: a drag of one reach is a full pull.
    let pulled = grip.offset(at: SIMD2(48 + grip.reach.x, 104 + grip.reach.y))
    #expect(abs(pulled.x - 1) < 0.01 && abs(pulled.y - 1) < 0.01)
    // An arm is nearer the viewer than the shorts; bare legs are not clothing.
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(68, 100), covers: covers)?.partID == PartParallax.armRightID)
    #expect(ClothGrip.grab(rig: build.rig, at: SIMD2(48, 120), covers: covers) == nil)
}
