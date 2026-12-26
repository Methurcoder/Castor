import ArilsCore
import ArilsPartInference
import ArilsPlayer
import ArilsRigPortable
import Foundation

public struct PreparedPortableRig: Sendable {
    public let source: PortableRigImage
    public let bitmap: Bitmap
    public let analysisContext: AnalysisContext
    public let faceContext: AnalysisContext
    public let masks: SubjectMaskSet
    public let maskIsAuthoritative: Bool
    public let face: FaceLayoutProposal
    public let warnings: [String]

    public var preview: PortableRigImage {
        var image = source
        for index in masks.extraction.values.indices {
            let alpha = UInt8(min(max(masks.extraction.values[index], 0), 1) * 255)
            image.rgba[index * 4 + 3] = min(image.rgba[index * 4 + 3], alpha)
        }
        return image
    }
}

public enum LayeredRigging {
    public enum RigError: LocalizedError {
        case subjectNotFound, faceNotFound, selectSubject([RiggingSubjectCandidate])
        public var errorDescription: String? {
            switch self {
            case .subjectNotFound: "キャラクターを切り抜けませんでした。透過PNGまたは背景が単色の画像を選んでください。"
            case .faceNotFound: "顔を推定できませんでした。頭・目・口を補正してください。"
            case .selectSubject: "複数の被写体があります。作成するキャラクターを選んでください。"
            }
        }
    }

    public static func bitmap(from image: PortableRigImage) -> Bitmap {
        var pixels = image.rgba
        for i in stride(from: 0, to: pixels.count, by: 4) {
            let alpha = UInt32(pixels[i + 3])
            for c in 0..<3 { pixels[i + c] = UInt8((UInt32(pixels[i + c]) * alpha + 127) / 255) }
        }
        return Bitmap(width: image.width, height: image.height, pixels: pixels)
    }

    /// A bounded PNG for the WebView preview: the review page only displays
    /// a few hundred CSS pixels, while a full-resolution stored PNG can be
    /// tens of megabytes of base64 in one WebView message.
    public static func previewPNG(_ prepared: PreparedPortableRig, maxDimension: Int = 768) -> Data {
        let image = prepared.preview
        let longest = max(image.width, image.height)
        guard longest > maxDimension, maxDimension > 0 else { return image.pngData() }
        let scale = Double(maxDimension) / Double(longest)
        let width = max(1, Int((Double(image.width) * scale).rounded()))
        let height = max(1, Int((Double(image.height) * scale).rounded()))
        var out = [UInt8](repeating: 0, count: width * height * 4)
        for y in 0..<height {
            let sy0 = y * image.height / height
            let sy1 = max(sy0 + 1, (y + 1) * image.height / height)
            for x in 0..<width {
                let sx0 = x * image.width / width
                let sx1 = max(sx0 + 1, (x + 1) * image.width / width)
                var r = 0.0, g = 0.0, b = 0.0, a = 0.0
                var count = 0.0
                for sy in sy0..<sy1 {
                    for sx in sx0..<sx1 {
                        let i = (sy * image.width + sx) * 4
                        let alpha = Double(image.rgba[i + 3]) / 255
                        r += Double(image.rgba[i]) * alpha
                        g += Double(image.rgba[i + 1]) * alpha
                        b += Double(image.rgba[i + 2]) * alpha
                        a += alpha
                        count += 1
                    }
                }
                guard count > 0, a > 0 else { continue }
                let o = (y * width + x) * 4
                out[o] = UInt8(min(255, max(0, (r / a).rounded())))
                out[o + 1] = UInt8(min(255, max(0, (g / a).rounded())))
                out[o + 2] = UInt8(min(255, max(0, (b / a).rounded())))
                out[o + 3] = UInt8(min(255, max(0, (a / count * 255).rounded())))
            }
        }
        return (try? PortableRigImage(width: width, height: height, rgba: out).pngData()) ?? image.pngData()
    }

    public static func png(from bitmap: Bitmap) throws -> Data {
        var pixels = bitmap.pixels
        for i in stride(from: 0, to: pixels.count, by: 4) {
            let alpha = UInt32(pixels[i + 3])
            for c in 0..<3 {
                pixels[i + c] = alpha == 0 ? 0 : UInt8(min(255, (UInt32(pixels[i + c]) * 255 + alpha / 2) / alpha))
            }
        }
        return try PortableRigImage(width: bitmap.width, height: bitmap.height, rgba: pixels).pngData()
    }

    public static func prepare(_ source: PortableRigImage, selecting candidateID: Int? = nil) async throws -> PreparedPortableRig {
        try Task.checkCancellation()
        let bitmap = bitmap(from: source)
        guard let context = AnalysisContext(bitmap: bitmap),
              let faceContext = AnalysisContext(bitmap: bitmap, analysisMaxDimension: 768) else { throw RigError.subjectNotFound }
        var chosen: SubjectMaskSet?
        var authoritative = true
        // A real alpha channel is exact; the model beats the flat-background guess.
        for provider: any SubjectMaskProviding in [AlphaSubjectMaskProvider(), OnnxSubjectMaskProvider(), BorderBackgroundSubjectMaskProvider()] {
            if let masks = await provider.masks(for: context) {
                chosen = masks; authoritative = provider.isAuthoritativeAlpha; break
            }
        }
        guard var masks = chosen else { throw RigError.subjectNotFound }
        let candidates = SubjectCandidates.candidates(in: masks.analysis)
        if candidates.count > 1, candidateID == nil { throw RigError.selectSubject(candidates) }
        if let candidateID {
            guard let selected = SubjectCandidates.mask(in: masks.analysis, selecting: candidateID) else { throw RigError.subjectNotFound }
            masks = SubjectMaskSet(analysis: selected, extraction: SubjectCandidates.extractionMask(masks.extraction, supportedBy: selected))
        }
        let faceMask = masks.analysis.resized(width: faceContext.analysis.width, height: faceContext.analysis.height)
        var warnings = ["顔の推定結果は自動承認しません。頭・目・口の範囲を確認してください。"]
        // The Mac's anime landmark model (ONNX) first, then dot-eye mascots,
        // then the shared heuristic.
        var estimate: FaceLayout?
        var label = "Illustration heuristic"
        if let model = await OnnxAnimeFaceEstimator().estimateLayout(context: faceContext, subjectMask: faceMask) {
            estimate = model; label = OnnxAnimeFaceEstimator.sourceLabel
        } else if let mascot = await MascotFaceEstimator().estimateLayout(context: faceContext, subjectMask: faceMask) {
            estimate = mascot; label = MascotFaceEstimator.sourceLabel
        } else {
            if PortableML.face == nil {
                warnings.append("顔推定モデルが未導入のため、共有のイラスト推定器を使用します。")
            }
            estimate = await AnimeFaceEstimator().estimateLayout(context: faceContext, subjectMask: faceMask)
        }
        let layout: FaceLayout
        if let estimate {
            layout = estimate
        } else {
            // An explicit editable template fallback, never a confirmed AI result.
            let draft = try PortableRigBuilder.prepare(source)
            layout = faceLayout(draft.layout, confidence: 0)
            label = "Template (manual review)"
            warnings.append("顔推定に失敗したためテンプレートを表示しています。補正が必要です。")
        }
        let review = FaceLayoutReviewer.review(layout: layout, subjectMask: masks.analysis,
            imageWidth: source.width, imageHeight: source.height, approvalPolicy: .manualOnly)
        try Task.checkCancellation()
        return PreparedPortableRig(source: source, bitmap: bitmap, analysisContext: context, faceContext: faceContext,
            masks: masks, maskIsAuthoritative: authoritative,
            face: FaceLayoutProposal(layout: layout, review: review, sourceLabel: label), warnings: warnings)
    }

    public static func markers(_ layout: FaceLayout) -> PortableFaceLayout {
        PortableFaceLayout(head: layout.headRect, eyeLeft: layout.eyeLeftRect, eyeRight: layout.eyeRightRect, mouth: layout.mouthRect)
    }
    public static func faceLayout(_ layout: PortableFaceLayout, confidence: Float = 0) -> FaceLayout {
        FaceLayout(headRect: layout.head, eyeLeftRect: layout.eyeLeft, eyeRightRect: layout.eyeRight,
                   mouthRect: layout.mouth, confidence: confidence)
    }

    /// The reviewed markers carry only rectangles. An eye whose marker the
    /// person left where the estimator put it keeps what the estimator knew
    /// about it — its lid points (eye-shaped cut, moving iris) and whether it
    /// is hidden. A moved marker means the person placed that eye themselves,
    /// so it is built from the rectangle alone.
    public static func faceLayout(_ markers: PortableFaceLayout, estimated: FaceLayout) -> FaceLayout {
        var layout = faceLayout(markers, confidence: estimated.confidence)
        func unchanged(_ a: CGRect, _ b: CGRect) -> Bool {
            abs(a.minX - b.minX) < 0.5 && abs(a.minY - b.minY) < 0.5
                && abs(a.width - b.width) < 0.5 && abs(a.height - b.height) < 0.5
        }
        if unchanged(markers.eyeLeft, estimated.eyeLeftRect) {
            layout.eyeLeftLandmarks = estimated.eyeLeftLandmarks
            layout.eyeLeftHidden = estimated.eyeLeftHidden
        }
        if unchanged(markers.eyeRight, estimated.eyeRightRect) {
            layout.eyeRightLandmarks = estimated.eyeRightLandmarks
            layout.eyeRightHidden = estimated.eyeRightHidden
        }
        return layout
    }

    /// How the area a turning head reveals is filled.
    public enum HiddenRepair: String, Sendable {
        /// Arils' own repair from the nearby colours.
        case standard
        /// The optional 3D component's parts (See-through): they fill the
        /// hidden areas, put the front and back hair on layers of their own
        /// and move every layer by its depth as the head turns. Falls back to
        /// `standard` when the component is missing or fails.
        case seeThrough
    }

    private static func layers(_ prepared: PreparedPortableRig, markers: PortableFaceLayout,
                               repair: HiddenRepair = .standard) throws -> RigLayerBuild {
        try markers.validate(width: prepared.source.width, height: prepared.source.height)
        let plan = PartPlanner.plan(layout: faceLayout(markers, estimated: prepared.face.layout),
                                    subjectMask: prepared.masks.analysis,
                                    imageWidth: prepared.bitmap.width, imageHeight: prepared.bitmap.height)
        var repaired: (image: Bitmap, parts: PartLayers)?
        if repair == .seeThrough {
            repaired = try? PortablePartRepair.repairedSource(prepared, plan: plan)
            try Task.checkCancellation()
        }
        let build = RigLayerBuilder.build(source: prepared.bitmap, extractionMask: prepared.masks.extraction, plan: plan,
            maskIsAuthoritative: prepared.maskIsAuthoritative, inpaintedSource: repaired?.image)
        guard repair == .seeThrough, PortablePartRepair.isAvailable else { return build }
        let layered = PortablePartRepair.parallax(build, prepared, parts: repaired?.parts)
        try Task.checkCancellation()
        return layered
    }

    public static func build(_ prepared: PreparedPortableRig, markers: PortableFaceLayout,
                             repair: HiddenRepair = .standard) throws -> AvatarArchive {
        try Task.checkCancellation()
        let archive = try layers(prepared, markers: markers, repair: repair).archive(encoding: png)
        try Task.checkCancellation()
        return archive
    }

    public static func buildQuality(front: PreparedPortableRig, side: PreparedPortableRig,
                                    frontMarkers: PortableFaceLayout, sideMarkers: PortableFaceLayout,
                                    direction: QualitySideDirection, sideFileName: String) async throws -> QualityAvatarArchive {
        try Task.checkCancellation()
        let assessment = await QualityPairInspector.assess(front: (front.analysisContext, front.masks.analysis),
            side: (side.analysisContext, side.masks.analysis), faceEstimator: AnimeFaceEstimator(), sideFileName: sideFileName)
        let frontBuild = try layers(front, markers: frontMarkers)
        let sideBuild = try layers(side, markers: sideMarkers)
        let depth = RigLayerBuilder.addQualityDepth(front: frontBuild, side: sideBuild,
            frontSource: front.bitmap, sideSource: side.bitmap, frontMask: front.masks.analysis, sideMask: side.masks.analysis)
        try Task.checkCancellation()
        return try QualityAvatarArchive(front: depth.front.archive(encoding: png), side: sideBuild.archive(encoding: png),
                                        sideDirection: direction, registration: depth.registration, assessment: assessment)
    }

    public static func savedPetData(source: PortableRigImage, asset: PetAsset) throws -> Data {
        struct Saved: Encodable { let imageData: Data; let arilsArchiveData: Data?; let qualityArchiveData: Data? }
        switch asset {
        case let .manual(pet): return try pet.data()
        case let .standard(archive):
            return try JSONEncoder().encode(Saved(imageData: source.pngData(), arilsArchiveData: archive.data(), qualityArchiveData: nil))
        case let .quality(archive):
            return try JSONEncoder().encode(Saved(imageData: source.pngData(), arilsArchiveData: nil, qualityArchiveData: archive.data()))
        }
    }
}
