import PetRuntime
import AppKit
import Arils
import SwiftUI
import UniformTypeIdentifiers
import CastorCore

struct ImageRiggingView: View {
    @AppStorage("Castor.SettingsDisplayLanguage") private var displayLanguage: SettingsDisplayLanguage = .systemDefault
    private func L(_ source: String) -> String { CastorAppStrings.label(source, language: displayLanguage) }

    private static let qualityReferenceHelp = "Recommended: use a second full-body reference showing the same character turned about 60° to the left or right (a three-quarter view). Keep the pose, expression, framing, and scale as close to the front image as possible."

    let core: HesitateCore
    let trilobite: TrilobiteEngine
    let palette: CastorPalette
    let animationsPaused: Bool
    let initialImage: NSImage?

    init(core: HesitateCore, trilobite: TrilobiteEngine, palette: CastorPalette,
         animationsPaused: Bool, initialImage: NSImage? = nil) {
        self.core=core;self.trilobite=trilobite;self.palette=palette
        self.animationsPaused=animationsPaused;self.initialImage=initialImage
    }

    @State private var image: NSImage?
    @State private var document: RigDocument?
    @State private var selectedPartID: RigPart.ID?
    @State private var isRigImporterPresented = false
    @State private var isVoiceSelectionPresented = false
    @State private var isImageDropTargeted = false
    @State private var isImageAreaActive = false
    @State private var isRigApplied = false
    @State private var statusText = "Import an illustration to create a starter rig."
    @State private var arilsEngine: CharacterEngine?
    @State private var qualityEngine: QualityCharacterEngine?
    @State private var arilsPreviewMode: ArilsPreviewMode = .standard
    @State private var isArilsPreviewOn = false
    @State private var isArilsRigging = false
    @State private var isQualityAutoTurnOn = true
    /// Decoded source + analysis/full-resolution masks reused across candidate
    /// selection, face review, and Build for the current front image.
    @State private var arilsPreparedInput: PreparedRiggingInput?
    /// Changes whenever the front image changes. Async rigging work captures
    /// this value so an older image can never publish into the new flow.
    @State private var arilsImageGeneration = UUID()
    @State private var arilsCandidates: [RiggingSubjectCandidate] = []
    @State private var isArilsCandidateSelectionPresented = false
    @State private var isFaceAlignmentPresented = false
    @State private var faceLayoutProposal: FaceLayoutProposal?
    @State private var pendingArilsCandidate: RiggingSubjectCandidate?
    @State private var arilsFaceLayout: FaceLayout?
    /// The candidate (if any) used to build the current Standard Arils rig
    /// from `image`, reused so the Quality front view separates the same
    /// character out of a multi-subject image.
    @State private var arilsSelectedCandidate: RiggingSubjectCandidate?
    @State private var isQualitySideImporterPresented = false
    @State private var isQualityAssessmentPresented = false
    @State private var qualityAssessment: QualityPairAssessment?
    @State private var qualitySideFileName = "side reference"
    @State private var qualitySideImage: NSImage?
    /// Prepared token for the current Quality side reference.
    @State private var qualitySidePreparedInput: PreparedRiggingInput?
    /// Changes whenever the Quality side reference changes (or is cleared by
    /// a new front image).
    @State private var qualitySideImageGeneration = UUID()
    @State private var qualitySideDirection: QualitySideDirection = .right
    /// The candidate (if any) the user picked to separate the character out
    /// of a multi-subject side reference image.
    @State private var qualitySideCandidate: RiggingSubjectCandidate?
    @State private var qualitySideCandidates: [RiggingSubjectCandidate] = []
    @State private var isQualitySideCandidateSelectionPresented = false
    @State private var qualitySideFaceLayoutProposal: FaceLayoutProposal?
    @State private var qualitySideFaceLayout: FaceLayout?
    @State private var isQualitySideFaceAlignmentPresented = false
    /// Candidates found in the multi-subject front image when Quality is
    /// started directly (no Standard build picked one yet). Selection lands
    /// in `arilsSelectedCandidate`, shared with the Standard flow because
    /// both describe the same front image.
    @State private var qualityFrontCandidates: [RiggingSubjectCandidate] = []
    @State private var isQualityFrontCandidateSelectionPresented = false
    @AppStorage(DragPinchSettingsStore.enabledKey)
    private var isDragPinchEnabled = DragPinchSettingsStore.defaultEnabled
    @AppStorage(ManualRiggingSettingsStore.enabledKey)
    private var isManualRiggingEnabled = ManualRiggingSettingsStore.defaultEnabled
    @State private var creationStep: CreationStep = .image
    @State private var hiddenRepair: HiddenRegionRepair = HiddenRegionRepairSettingsStore.current
    @State private var seeThroughStatus: SeeThroughHelperStatus = .unknown
    /// The 3D component (parts in process) is installed: See-through needs no helper.
    @State private var usesInstalledParts = false
    @State private var setup = SetupCenter.shared
    @State private var asksForSeeThrough = false
    @State private var seeThroughWatchTask: Task<Void, Never>?
    @State private var seeThroughLoadingSince = Date()
    /// Set while a See-through build waits for the helper to finish loading.
    @State private var heaterStartedAt: Date?
    @State private var heaterWaitTask: Task<Void, Never>?
    @State private var repairNote: String?
    @State private var buildStartedAt: Date?
    @State private var buildFinishedAt: Date?
    @State private var buildEstimate: TimeInterval = 20
    @State private var buildDetail = ""
    @State private var buildTask: Task<Void, Never>?
    @State private var isPostureSheetPresented = false

    var body: some View {
        VStack(spacing: 14) {
            CreationStepBar(
                palette: palette,
                japanese: isJapanese,
                current: creationStep,
                isDone: isStepDone,
                isReachable: isStepReachable
            ) { creationStep = $0 }
            HStack(alignment: .top, spacing: 16) {
                editorPanel
                stepPanel
                    .frame(width: 300)
                if isManualRiggingEnabled {
                    inspectorPanel
                }
            }
        }
        .frame(maxWidth: isManualRiggingEnabled ? 1260 : 980, maxHeight: 660)
        .onAppear {
            if image == nil, let initialImage { importImageData(initialImage,imageName:"AI setup reference") }
            refreshSeeThroughStatus()
        }
        .onChange(of: setup.revision) { seeThroughSetupEnded() }
        .onDisappear {
            seeThroughWatchTask?.cancel()
            heaterWaitTask?.cancel()
        }
        .sheet(isPresented: $isPostureSheetPresented) {
            ArilsAISetupView(palette: palette, postureImage: image) { corrected in
                isPostureSheetPresented = false
                if let corrected { importImageData(corrected, imageName: "Pose-corrected reference") }
            }
        }
        .fileImporter(isPresented: $isRigImporterPresented, allowedContentTypes: [.json]) { result in
            importRig(result)
        }
        .fileImporter(isPresented: $isQualitySideImporterPresented, allowedContentTypes: [.image]) { result in
            importQualitySide(result)
        }
        .sheet(isPresented: $isVoiceSelectionPresented) {
            VoiceSelectionView(
                characterName: document?.imageName ?? "Imported character",
                palette: palette,
                refreshPetOnApply: false,
                onDismiss: {
                    isVoiceSelectionPresented = false
                }
            )
        }
        .sheet(isPresented: $isArilsCandidateSelectionPresented) {
            ArilsCandidateSelectionSheet(image: image, candidates: arilsCandidates) { candidate in
                isArilsCandidateSelectionPresented = false
                buildArilsPreview(selecting: candidate)
            }
        }
        .sheet(isPresented: $isFaceAlignmentPresented) {
            if let image, let proposal = faceLayoutProposal {
                ArilsFaceAlignmentSheet(
                    image: image,
                    proposal: proposal,
                    initialLayout: arilsFaceLayout,
                    buildsImmediately: false,
                    build: { correctedLayout in
                        isFaceAlignmentPresented = false
                        if arilsEngine != nil || qualityEngine != nil
                            || buildTask != nil || heaterWaitTask != nil || buildStartedAt != nil {
                            invalidateBuiltArilsRigs()
                        }
                        arilsFaceLayout = correctedLayout
                        arilsSelectedCandidate = pendingArilsCandidate ?? arilsSelectedCandidate
                        statusText = "Face alignment confirmed."
                        creationStep = .build
                    },
                    cancel: {
                        isFaceAlignmentPresented = false
                        pendingArilsCandidate = nil
                        statusText = "Arils face alignment was cancelled."
                    }
                )
            }
        }
        .sheet(isPresented: $isQualityFrontCandidateSelectionPresented) {
            ArilsCandidateSelectionSheet(image: image, candidates: qualityFrontCandidates) { candidate in
                isQualityFrontCandidateSelectionPresented = false
                arilsSelectedCandidate = candidate
                continueQualityFlowAfterFrontCandidateSelection()
            }
        }
        .sheet(isPresented: $isQualitySideCandidateSelectionPresented) {
            ArilsCandidateSelectionSheet(image: qualitySideImage, candidates: qualitySideCandidates) { candidate in
                isQualitySideCandidateSelectionPresented = false
                qualitySideCandidate = candidate
                continueQualityAssessmentAfterSideCandidateSelection()
            }
        }
        .sheet(isPresented: $isQualitySideFaceAlignmentPresented) {
            if let sideImage = qualitySideImage,
               let proposal = qualitySideFaceLayoutProposal {
                ArilsFaceAlignmentSheet(
                    image: sideImage,
                    proposal: proposal,
                    initialLayout: qualitySideFaceLayout,
                    build: { correctedLayout in
                        isQualitySideFaceAlignmentPresented = false
                        qualitySideFaceLayout = correctedLayout
                        buildQualityPreview()
                    },
                    cancel: {
                        isQualitySideFaceAlignmentPresented = false
                        statusText = "Quality side alignment was cancelled."
                    }
                )
            }
        }
        .sheet(isPresented: $isQualityAssessmentPresented) {
            QualityPairAssessmentSheet(
                assessment: qualityAssessment,
                sideFileName: qualitySideFileName,
                sideDirection: $qualitySideDirection,
                useQuality: beginQualitySideAlignment
            ) {
                isQualityAssessmentPresented = false
            }
        }
    }

    private var editorPanel: some View {
        VStack(spacing: 12) {
            ZStack {
                if isArilsPreviewOn, arilsPreviewMode.isQuality, let qualityEngine {
                    VStack(spacing: 8) {
                        QualityAvatarView(engine: qualityEngine)
                            .id(ObjectIdentifier(qualityEngine))
                            .onChange(of: isDragPinchEnabled) {
                                qualityEngine.front.pinchesOnDrag = DragPinchSettingsStore.effective(isDragPinchEnabled)
                                qualityEngine.side.pinchesOnDrag = DragPinchSettingsStore.effective(isDragPinchEnabled)
                            }
                        HStack(spacing: 8) {
                            Toggle(L("Auto"), isOn: $isQualityAutoTurnOn)
                                .toggleStyle(.checkbox)
                                .font(.caption)
                                .help(
                                    arilsPreviewMode == .quality3D
                                        ? L("視線ターゲット(ホバー)に合わせて左右・上下を自動で向く")
                                        : L("視線ターゲット(ホバー)に合わせて左右を自動で向く")
                                )
                                .onChange(of: isQualityAutoTurnOn) { _, isOn in
                                    qualityEngine.automaticTurn = isOn
                                }
                            VStack(spacing: 3) {
                                HStack(spacing: 6) {
                                    Text(L("左右"))
                                        .frame(width: 28, alignment: .trailing)
                                    Slider(
                                        value: Binding(
                                            get: { Double(qualityEngine.viewTurn) },
                                            set: { qualityEngine.viewTurn = Float($0) }
                                        ),
                                        in: -1...1
                                    )
                                }
                                if arilsPreviewMode == .quality3D {
                                    HStack(spacing: 6) {
                                        Text(L("上下"))
                                            .frame(width: 28, alignment: .trailing)
                                        Slider(
                                            value: Binding(
                                                get: { Double(qualityEngine.viewPitch) },
                                                set: { qualityEngine.viewPitch = Float($0) }
                                            ),
                                            in: -1...1
                                        )
                                    }
                                }
                            }
                            .font(.caption)
                            .frame(maxWidth: 180)
                            .disabled(isQualityAutoTurnOn)
                        }
                        .padding(.bottom, 6)
                    }
                    .padding(16)
                } else if isArilsPreviewOn, let arilsEngine {
                    // Arils runs its own display loop; the classic preview
                    // stack (image + overlay + renderer) is fully replaced.
                    AvatarView(engine: arilsEngine)
                        .id(ObjectIdentifier(arilsEngine))
                        .padding(16)
                        .onChange(of: isDragPinchEnabled) { arilsEngine.pinchesOnDrag = DragPinchSettingsStore.effective(isDragPinchEnabled) }
                } else if let image, let document, isManualRiggingEnabled {
                    ZStack {
                        Image(nsImage: image)
                            .resizable()
                            .aspectRatio(contentMode: .fit)
                            .opacity(isRigApplied ? 0.38 : 0.82)
                        if isRigApplied {
                            MotionParameterTimeline(
                                core: core,
                                trilobite: trilobite,
                                isPaused: animationsPaused
                            ) { parameters, _ in
                                RiggedCharacterRenderer(
                                    image: image,
                                    document: document,
                                    parameters: isImageAreaActive ? .neutral : parameters
                                )
                                .opacity(isImageAreaActive ? 0.72 : 0.96)
                            }
                        }
                        if !isRigApplied {
                            PartSelectionOverlay(document: documentBinding, selectedPartID: $selectedPartID)
                        }
                    }
                    .padding(16)
                } else if let image {
                    Image(nsImage: image)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .opacity(isArilsRigging ? 0.5 : 0.82)
                        .overlay {
                            if isArilsRigging {
                                ProgressView()
                            }
                        }
                        .padding(16)
                } else {
                    VStack(spacing: 12) {
                        Image(systemName: "photo.badge.plus")
                            .font(.system(size: 42))
                        Text(T("イラストをここにドロップ", "Drop an illustration here"))
                            .font(.title2.weight(.semibold))
                        Text(T("正面を向いた1人の絵。背景は透過がおすすめです。", "One character facing forward. A transparent background works best."))
                            .font(.callout)
                            .foregroundStyle(palette.secondaryText)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .onTapGesture { openImagePanel() }
                }
            }
            .frame(minWidth: 520, minHeight: 520)
            .overlay {
                if let heaterStartedAt {
                    BoilingHeaterView(
                        palette: palette,
                        japanese: isJapanese,
                        startedAt: heaterStartedAt,
                        cancel: cancelHeaterWait
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(
                        (palette.background.first ?? .black).opacity(0.96),
                        in: RoundedRectangle(cornerRadius: 12, style: .continuous)
                    )
                    .transition(.opacity)
                } else if let buildStartedAt {
                    CupNoodleProgressView(
                        palette: palette,
                        japanese: isJapanese,
                        startedAt: buildStartedAt,
                        estimate: buildEstimate,
                        finishedAt: buildFinishedAt,
                        detail: buildDetail,
                        cancel: cancelBuild
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(
                        (palette.background.first ?? .black).opacity(0.96),
                        in: RoundedRectangle(cornerRadius: 12, style: .continuous)
                    )
                    .transition(.opacity)
                }
            }
            .castorGlassSurface(
                palette: palette,
                borderColor: isImageDropTargeted ? palette.meterFill : nil,
                borderWidth: isImageDropTargeted ? 2 : 1
            )
            .contentShape(Rectangle())
            .onHover { isHovering in
                isImageAreaActive = isHovering
            }
            .onDrop(
                of: [.fileURL, .image],
                isTargeted: $isImageDropTargeted,
                perform: handleImageDrop
            )

        }
    }

    private var inspectorPanel: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(L("Rig Parts"))
                .font(.headline)

            if let document {
                Picker(L("Part"), selection: selectedPartBinding(document: document)) {
                    ForEach(document.parts) { part in
                        Text(L(part.kind.label)).tag(Optional(part.id))
                    }
                }
                .labelsHidden()

                if let selectedPart {
                    partInspector(selectedPart)
                }

                Divider()

                Text(L("Layers are cut from the selected image at render time. JSON stores rectangles, shapes, anchors, and ordering."))
                    .font(.caption)
                    .foregroundStyle(palette.secondaryText)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text(L("No rig document yet."))
                    .foregroundStyle(palette.secondaryText)
            }

            Spacer()

            Text(L(statusText))
                .font(.caption.monospaced())
                .foregroundStyle(palette.secondaryText)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(16)
        .frame(width: 300)
        .castorGlassSurface(palette: palette)
    }

    private func partInspector(_ part: RigPart) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L(part.kind.label))
                .font(.title3.weight(.semibold))

            Picker(L("Shape"), selection: selectedShapeBinding(for: part.id)) {
                ForEach(RigPartShape.allCases) { shape in
                    Text(L(shape.rawValue)).tag(shape)
                }
            }
            .pickerStyle(.segmented)

            VStack(alignment: .leading) {
                Text(L("Anchor X"))
                Slider(value: selectedAnchorBinding(for: part.id, axis: .x), in: 0...1)
                Text(L("Anchor Y"))
                Slider(value: selectedAnchorBinding(for: part.id, axis: .y), in: 0...1)
            }

            VStack(alignment: .leading, spacing: 4) {
                Text(L("rect x \(Double(part.normalizedRect.minX).formatted(.number.precision(.fractionLength(2))))"))
                Text(L("rect y \(Double(part.normalizedRect.minY).formatted(.number.precision(.fractionLength(2))))"))
                Text(L("size \(Double(part.normalizedRect.width).formatted(.number.precision(.fractionLength(2)))) x \(Double(part.normalizedRect.height).formatted(.number.precision(.fractionLength(2))))"))
            }
            .font(.caption.monospaced())
            .foregroundStyle(palette.secondaryText)
        }
    }

    private var documentBinding: Binding<RigDocument> {
        Binding(
            get: { document ?? RigDocument.starter(imageName: nil, imageSize: CGSize(width: 1, height: 1)) },
            set: { document = $0 }
        )
    }

    private var selectedPart: RigPart? {
        guard let selectedPartID else {
            return document?.parts.first
        }
        return document?.parts.first(where: { $0.id == selectedPartID })
    }

    private func selectedPartBinding(document: RigDocument) -> Binding<RigPart.ID?> {
        Binding(
            get: { selectedPartID ?? document.parts.first?.id },
            set: { selectedPartID = $0 }
        )
    }

    private func selectedShapeBinding(for id: RigPart.ID) -> Binding<RigPartShape> {
        Binding(
            get: { selectedPart?.shape ?? .rectangle },
            set: { newShape in
                updatePart(id) { part in
                    part.shape = newShape
                }
            }
        )
    }

    private enum AnchorAxis {
        case x
        case y
    }

    private func selectedAnchorBinding(for id: RigPart.ID, axis: AnchorAxis) -> Binding<Double> {
        Binding(
            get: {
                guard let part = document?.parts.first(where: { $0.id == id }) else {
                    return 0.5
                }
                return axis == .x ? part.anchorPoint.x : part.anchorPoint.y
            },
            set: { value in
                updatePart(id) { part in
                    if axis == .x {
                        part.anchorPoint.x = value
                    } else {
                        part.anchorPoint.y = value
                    }
                }
            }
        )
    }

    private func updatePart(_ id: RigPart.ID, _ update: (inout RigPart) -> Void) {
        guard var current = document, let index = current.parts.firstIndex(where: { $0.id == id }) else {
            return
        }
        update(&current.parts[index])
        document = current
        isRigApplied = false
    }

    private func importSavedPet() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            try PetCharacterStore.importSavedPet(from: url)
            CastorPetController.shared.showPet()
            statusText = "保存キャラクターを読み込み、デスクトップへ表示しました。"
        } catch {
            statusText = "読み込みを完了できませんでした。現在のキャラクターは保持しています: \(error.localizedDescription)"
        }
    }

    private func openImagePanel() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.image]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.canChooseFiles = true

        guard panel.runModal() == .OK, let url = panel.url else {
            return
        }

        importImage(url)
    }

    private func handleImageDrop(_ providers: [NSItemProvider]) -> Bool {
        if let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }) {
            provider.loadDataRepresentation(forTypeIdentifier: UTType.fileURL.identifier) { data, error in
                guard let data,
                      let url = NSURL(absoluteURLWithDataRepresentation: data, relativeTo: nil) as URL? else {
                    Task { @MainActor in
                        statusText = "Image drop failed: \(error?.localizedDescription ?? "No file URL.")"
                    }
                    return
                }

                Task { @MainActor in
                    importImage(url)
                }
            }
            return true
        }

        if let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.image.identifier) }) {
            provider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, error in
                guard let data, let droppedImage = NSImage(data: data) else {
                    Task { @MainActor in
                        statusText = "Image drop failed: \(error?.localizedDescription ?? "No image data.")"
                    }
                    return
                }

                Task { @MainActor in
                    importImageData(droppedImage, imageName: nil)
                }
            }
            return true
        }

        statusText = "Drop a PNG, JPEG, or other image file."
        return false
    }

    private func importImage(_ url: URL) {
        do {
            let didStartAccessing = url.startAccessingSecurityScopedResource()
            defer {
                if didStartAccessing {
                    url.stopAccessingSecurityScopedResource()
                }
            }

            let data = try Data(contentsOf: url)
            guard let importedImage = NSImage(data: data) else {
                statusText = "Could not read that image."
                return
            }

            importImageData(importedImage, imageName: url.lastPathComponent)
        } catch {
            statusText = "Image import failed: \(error.localizedDescription)"
        }
    }

    private func importImageData(_ importedImage: NSImage, imageName: String?) {
        if isManualRiggingEnabled {
            guard let cg = importedImage.cgImage(forProposedRect: nil, context: nil, hints: nil),
                  ManualRiggingSettingsStore.fitsManualRig(width: cg.width, height: cg.height) else {
                statusText = "Manual rigging supports images up to 4096 x 4096 pixels."
                return
            }
        }
        arilsImageGeneration = UUID()
        qualitySideImageGeneration = UUID()
        image = importedImage
        document = RigDocument.starter(imageName: imageName, imageSize: importedImage.size)
        selectedPartID = document?.parts.first(where: { $0.kind == .head })?.id
        isRigApplied = false
        // A new image invalidates any previously built Arils rig.
        arilsEngine = nil
        qualityEngine = nil
        arilsPreviewMode = .standard
        isArilsPreviewOn = false
        isArilsRigging = false
        arilsPreparedInput = nil
        arilsCandidates = []
        arilsSelectedCandidate = nil
        arilsFaceLayout = nil
        faceLayoutProposal = nil
        pendingArilsCandidate = nil
        qualityAssessment = nil
        qualitySideImage = nil
        qualitySidePreparedInput = nil
        qualitySideCandidate = nil
        qualitySideCandidates = []
        qualityFrontCandidates = []
        isArilsCandidateSelectionPresented = false
        isFaceAlignmentPresented = false
        isQualityAssessmentPresented = false
        isQualityFrontCandidateSelectionPresented = false
        isQualitySideCandidateSelectionPresented = false
        isQualitySideFaceAlignmentPresented = false
        isQualityAutoTurnOn = true
        buildTask?.cancel()
        buildTask = nil
        heaterWaitTask?.cancel()
        heaterWaitTask = nil
        heaterStartedAt = nil
        endBuildProgress()
        repairNote = nil
        creationStep = .face
        if isManualRiggingEnabled {
            statusText = "Starter rig created."
        } else {
            // Without the manual editor, Arils is the only way to rig, so start it right away.
            toggleArilsPreview()
        }
    }

    private func toggleArilsPreview() {
        if isArilsPreviewOn {
            isArilsPreviewOn = false
            statusText = "Back to the classic rig preview."
            return
        }
        if arilsEngine != nil {
            isArilsPreviewOn = true
            statusText = "Arils preview. Save Character keeps this engine."
            return
        }
        guard let image,
              let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Import an image before building an Arils rig."
            return
        }
        let frontGeneration = arilsImageGeneration
        isArilsRigging = true
        statusText = "Looking for separate characters…"
        Task { @MainActor in
            do {
                let pipeline = ArilsRiggingPipelines.make()
                let prepared = try await preparedFrontInput(
                    for: cgImage,
                    generation: frontGeneration,
                    using: pipeline
                )
                guard frontGeneration == arilsImageGeneration else { return }
                let candidates = pipeline.subjectCandidates(from: prepared)
                if candidates.count > 1 {
                    arilsCandidates = candidates
                    statusText = "Choose the character to animate."
                    isArilsCandidateSelectionPresented = true
                    isArilsRigging = false
                } else {
                    isArilsRigging = false
                    buildArilsPreview()
                }
            } catch {
                guard frontGeneration == arilsImageGeneration else { return }
                isArilsRigging = false
                statusText = arilsFailureStatus(error)
            }
        }
    }

    private func buildArilsPreview(selecting candidate: RiggingSubjectCandidate? = nil) {
        guard let image,
              let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Import an image before building an Arils rig."
            return
        }
        let frontGeneration = arilsImageGeneration
        // Remembered so a later Quality build separates the same character
        // out of this (possibly multi-subject) front image.
        arilsSelectedCandidate = candidate
        pendingArilsCandidate = candidate
        isArilsRigging = true
        statusText = candidate == nil ? "Finding the face for review…" : "Finding the selected character's face…"
        Task { @MainActor in
            defer {
                if frontGeneration == arilsImageGeneration {
                    isArilsRigging = false
                }
            }
            do {
                let pipeline = ArilsRiggingPipelines.make()
                let prepared = try await preparedFrontInput(
                    for: cgImage,
                    generation: frontGeneration,
                    using: pipeline
                )
                guard frontGeneration == arilsImageGeneration else { return }
                let proposal = try await pipeline.faceLayoutProposal(
                    from: prepared,
                    selecting: candidate
                )
                guard frontGeneration == arilsImageGeneration else { return }
                faceLayoutProposal = proposal
                isFaceAlignmentPresented = true
                statusText = proposal.review.requiresReview
                    ? "Face detection is uncertain. Check and correct the markers."
                    : "Check the face markers before rigging."
            } catch {
                guard frontGeneration == arilsImageGeneration else { return }
                statusText = arilsFailureStatus(error)
            }
        }
    }

    private func arilsFailureStatus(_ error: Error) -> String {
        guard !isManualRiggingEnabled else {
            return "Arils rigging failed: \(error)"
        }
        return "Arils rigging failed: \(error). Try Adjust Face, or enable Manual rigging in Settings › General › Advanced."
    }

    private var canSavePet: Bool {
        guard ManualRiggingSettingsStore.canSavePet(
            hasImage: image != nil,
            hasDocument: document != nil,
            hasArilsRig: arilsEngine != nil || qualityEngine != nil,
            manualRiggingEnabled: isManualRiggingEnabled
        ) else { return false }
        if isManualRiggingEnabled, arilsEngine == nil, qualityEngine == nil {
            guard let cg = image?.cgImage(forProposedRect: nil, context: nil, hints: nil),
                  ManualRiggingSettingsStore.fitsManualRig(width: cg.width, height: cg.height) else { return false }
        }
        return true
    }

    private func buildConfirmedArilsPreview(
        selecting candidate: RiggingSubjectCandidate?,
        faceLayout: FaceLayout
    ) {
        guard let image,
              let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Import an image before building an Arils rig."
            return
        }
        let frontGeneration = arilsImageGeneration
        arilsSelectedCandidate = candidate
        isArilsRigging = true
        let usesSeeThrough = isSeeThroughSelected
        statusText = usesSeeThrough
            ? "Building Arils and filling hidden areas with See-through…"
            : "Building Arils from the confirmed face layout…"
        beginBuildProgress(
            estimate: CreationTimeEstimate.seconds(for: usesSeeThrough ? .seeThrough : .standard),
            detail: usesSeeThrough
                ? T("See-through で後ろ髪や首を描き足しています。", "See-through is filling in the hair and neck behind the face.")
                : T("パーツに分けて動きをつけています。", "Cutting the parts and adding motion.")
        )
        buildTask?.cancel()
        buildTask = Task { @MainActor in
            defer {
                if frontGeneration == arilsImageGeneration, !Task.isCancelled {
                    isArilsRigging = false
                }
            }
            do {
                let (pipeline, laMaClient) = makeArchiveRiggingPipeline()
                let prepared = try await preparedFrontInput(
                    for: cgImage,
                    generation: frontGeneration,
                    using: pipeline
                )
                guard frontGeneration == arilsImageGeneration else { return }
                let avatar = try await pipeline.makeAvatar(
                    from: prepared,
                    selecting: candidate,
                    faceLayout: faceLayout
                )
                guard frontGeneration == arilsImageGeneration, !Task.isCancelled else { return }
                finishBuildProgress(record: usesSeeThrough ? .seeThrough : .standard)
                // The preview shows the face motion setting; the saved pet
                // stays as built either way.
                let engine = CharacterEngine(
                    avatar: avatar,
                    configuration: .init(
                        extendedHeadRange: WideHeadRangeSettingsStore.isEnabled,
                        followingHair: NaturalFaceMotionSettingsStore.isEnabled
                    )
                )
                // The preview pinches the cloth only when the desktop pet would.
                engine.pinchesOnDrag = DragPinchSettingsStore.isEnabled
                arilsEngine = engine
                arilsPreviewMode = .standard
                isArilsPreviewOn = true
                pendingArilsCandidate = nil
                // Candidate discovery and face review are complete. The built
                // avatar owns its textures, so release the decoded source and
                // full-resolution masks rather than pinning them in the view.
                arilsPreparedInput = nil
                statusText = completedRiggingStatus(
                    base: "Arils preview. Save Character keeps the corrected face alignment.",
                    laMaClient: laMaClient
                )
            } catch {
                guard frontGeneration == arilsImageGeneration, !Task.isCancelled else { return }
                endBuildProgress()
                statusText = arilsFailureStatus(error)
            }
        }
    }

    private func importQualitySide(_ result: Result<URL, Error>) {
        do {
            let url = try result.get()
            let didStartAccessing = url.startAccessingSecurityScopedResource()
            defer {
                if didStartAccessing {
                    url.stopAccessingSecurityScopedResource()
                }
            }
            guard let sideImage = NSImage(contentsOf: url),
                  let frontImage = image,
                  let frontCG = frontImage.cgImage(forProposedRect: nil, context: nil, hints: nil),
                  let sideCG = sideImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
                statusText = "Could not read the front/profile image pair."
                return
            }
            qualitySideFileName = url.lastPathComponent
            qualitySideImageGeneration = UUID()
            qualitySideImage = sideImage
            qualitySidePreparedInput = nil
            // A freshly imported side image invalidates any candidate chosen
            // for the previous one. The front image is unchanged, so any
            // front candidate already picked (Standard build or an earlier
            // Quality run) stays valid.
            qualitySideCandidate = nil
            qualitySideCandidates = []
            qualitySideFaceLayoutProposal = nil
            qualitySideFaceLayout = nil
            qualityFrontCandidates = []
            isQualityAssessmentPresented = false
            isQualityFrontCandidateSelectionPresented = false
            isQualitySideCandidateSelectionPresented = false
            isQualitySideFaceAlignmentPresented = false
            let frontGeneration = arilsImageGeneration
            let sideGeneration = qualitySideImageGeneration
            isArilsRigging = true
            statusText = "Looking for separate characters in the reference pair…"
            Task { @MainActor in
                do {
                    // Quality can start without a Standard build, so the
                    // front image may not have a chosen candidate yet.
                    if arilsSelectedCandidate == nil {
                        let pipeline = ArilsRiggingPipelines.make()
                        let prepared = try await preparedFrontInput(
                            for: frontCG,
                            generation: frontGeneration,
                            using: pipeline
                        )
                        guard generationsAreCurrent(
                            front: frontGeneration,
                            side: sideGeneration
                        ) else { return }
                        let frontCandidates = pipeline.subjectCandidates(from: prepared)
                        if frontCandidates.count > 1 {
                            isArilsRigging = false
                            qualityFrontCandidates = frontCandidates
                            statusText = "Choose the character in the front image."
                            isQualityFrontCandidateSelectionPresented = true
                            return
                        }
                    }
                    await checkQualitySideCandidates(
                        sideCG: sideCG,
                        frontGeneration: frontGeneration,
                        sideGeneration: sideGeneration
                    )
                } catch {
                    guard generationsAreCurrent(
                        front: frontGeneration,
                        side: sideGeneration
                    ) else { return }
                    isArilsRigging = false
                    statusText = "2D Quality check failed: \(error)"
                }
            }
        } catch {
            statusText = "2D Quality image import failed: \(error.localizedDescription)"
        }
    }

    /// Continues the Quality flow (side-candidate check, then assessment)
    /// after the user picked the character in the multi-subject front image.
    private func continueQualityFlowAfterFrontCandidateSelection() {
        guard let sideImage = qualitySideImage,
              let sideCG = sideImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Could not read the front/profile image pair."
            return
        }
        let frontGeneration = arilsImageGeneration
        let sideGeneration = qualitySideImageGeneration
        isArilsRigging = true
        Task { @MainActor in
            await checkQualitySideCandidates(
                sideCG: sideCG,
                frontGeneration: frontGeneration,
                sideGeneration: sideGeneration
            )
        }
    }

    /// Enumerates separable characters in the side reference: presents the
    /// selection sheet when there are several, otherwise proceeds straight
    /// to the pair assessment. Assumes `isArilsRigging` is already `true`
    /// and clears it (directly or via `runQualityAssessment`) when done.
    private func checkQualitySideCandidates(
        sideCG: CGImage,
        frontGeneration: UUID,
        sideGeneration: UUID
    ) async {
        guard generationsAreCurrent(
            front: frontGeneration,
            side: sideGeneration
        ) else { return }
        do {
            let pipeline = ArilsRiggingPipelines.make()
            let prepared = try await preparedQualitySideInput(
                for: sideCG,
                generation: sideGeneration,
                using: pipeline
            )
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            let candidates = pipeline.subjectCandidates(from: prepared)
            if candidates.count > 1 {
                isArilsRigging = false
                qualitySideCandidates = candidates
                statusText = "Choose the character in the side reference."
                isQualitySideCandidateSelectionPresented = true
            } else {
                await runQualityAssessment(
                    frontGeneration: frontGeneration,
                    sideGeneration: sideGeneration
                )
            }
        } catch {
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            isArilsRigging = false
            statusText = "2D Quality check failed: \(error)"
        }
    }

    /// Re-enters the Quality assessment flow after the user picked a
    /// candidate from the side-reference multi-subject sheet.
    private func continueQualityAssessmentAfterSideCandidateSelection() {
        let frontGeneration = arilsImageGeneration
        let sideGeneration = qualitySideImageGeneration
        isArilsRigging = true
        Task { @MainActor in
            await runQualityAssessment(
                frontGeneration: frontGeneration,
                sideGeneration: sideGeneration
            )
        }
    }

    /// Runs `assessQualityPair` using the current `image`/`qualitySideImage`
    /// and the selected front/side candidates. Assumes `isArilsRigging` is
    /// already `true` and clears it when done.
    private func runQualityAssessment(
        frontGeneration: UUID,
        sideGeneration: UUID
    ) async {
        guard generationsAreCurrent(
            front: frontGeneration,
            side: sideGeneration
        ) else { return }
        defer {
            if generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) {
                isArilsRigging = false
            }
        }
        guard let frontImage = image,
              let sideImage = qualitySideImage,
              let frontCG = frontImage.cgImage(forProposedRect: nil, context: nil, hints: nil),
              let sideCG = sideImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Could not read the front/profile image pair."
            return
        }
        statusText = "Checking the 2D Quality reference pair…"
        do {
            let pipeline = ArilsRiggingPipelines.make()
            let preparedFront = try await preparedFrontInput(
                for: frontCG,
                generation: frontGeneration,
                using: pipeline
            )
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            let preparedSide = try await preparedQualitySideInput(
                for: sideCG,
                generation: sideGeneration,
                using: pipeline
            )
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            let assessment = try await pipeline.assessQualityPair(
                front: preparedFront,
                side: preparedSide,
                sideFileName: qualitySideFileName,
                frontCandidate: arilsSelectedCandidate,
                sideCandidate: qualitySideCandidate
            )
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            qualityAssessment = assessment
            isQualityAssessmentPresented = true
            statusText = assessment.warnings.isEmpty
                ? "2D Quality references look usable."
                : "2D Quality needs review before use."
        } catch {
            guard generationsAreCurrent(
                front: frontGeneration,
                side: sideGeneration
            ) else { return }
            statusText = "2D Quality check failed: \(error)"
        }
    }

    private func buildQualityPreview() {
        guard let frontImage = image,
              let sideImage = qualitySideImage,
              let frontCG = frontImage.cgImage(forProposedRect: nil, context: nil, hints: nil),
              let sideCG = sideImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Choose both front and side images before building 2D Quality."
            return
        }
        let frontGeneration = arilsImageGeneration
        let sideGeneration = qualitySideImageGeneration
        isQualityAssessmentPresented = false
        isArilsRigging = true
        let usesSeeThrough = isSeeThroughSelected
        statusText = usesSeeThrough
            ? "Building Arils-2D-Quality and filling hidden areas with See-through…"
            : "Building Arils-2D-Quality…"
        beginBuildProgress(
            estimate: CreationTimeEstimate.seconds(for: .quality)
                + (usesSeeThrough ? 2 * CreationTimeEstimate.seconds(for: .seeThrough) : 0),
            detail: T("正面と横向きの2枚をつなげています。", "Joining the front and side views.")
        )
        buildTask?.cancel()
        buildTask = Task { @MainActor in
            defer {
                if generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ), !Task.isCancelled {
                    isArilsRigging = false
                }
            }
            do {
                let (pipeline, laMaClient) = makeArchiveRiggingPipeline()
                let preparedFront = try await preparedFrontInput(
                    for: frontCG,
                    generation: frontGeneration,
                    using: pipeline
                )
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                let preparedSide = try await preparedQualitySideInput(
                    for: sideCG,
                    generation: sideGeneration,
                    using: pipeline
                )
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                let archive = try await pipeline.makeQualityArchive(
                    front: preparedFront,
                    side: preparedSide,
                    sideDirection: qualitySideDirection,
                    sideFileName: qualitySideFileName,
                    frontCandidate: arilsSelectedCandidate,
                    sideCandidate: qualitySideCandidate,
                    frontFaceLayout: arilsFaceLayout,
                    sideFaceLayout: qualitySideFaceLayout
                )
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ), !Task.isCancelled else { return }
                finishBuildProgress(record: usesSeeThrough ? nil : .quality)
                let engine = try QualityCharacterEngine(
                    archive: archive,
                    configuration: .init(
                        extendedHeadRange: WideHeadRangeSettingsStore.isEnabled,
                        followingHair: NaturalFaceMotionSettingsStore.isEnabled
                    )
                )
                engine.automaticTurn = isQualityAutoTurnOn
                engine.front.pinchesOnDrag = DragPinchSettingsStore.isEnabled
                engine.side.pinchesOnDrag = DragPinchSettingsStore.isEnabled
                qualityEngine = engine
                arilsPreviewMode = .quality3D
                qualityEngine?.hybrid3DEnabled = true
                isArilsPreviewOn = true
                // The archive/engine now owns all rendered textures. Release
                // both heavyweight preparation tokens after the successful
                // front+side Build.
                arilsPreparedInput = nil
                qualitySidePreparedInput = nil
                let baseStatus = archive.assessment.warnings.isEmpty
                    ? "Arils-2D-Quality preview is ready."
                    : "Arils-2D-Quality preview is ready with reference warnings."
                statusText = completedRiggingStatus(base: baseStatus, laMaClient: laMaClient)
            } catch {
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ), !Task.isCancelled else { return }
                endBuildProgress()
                statusText = "Arils-2D-Quality build failed: \(error)"
            }
        }
    }

    /// Quality used to expose manual correction only for the frontal image,
    /// even though the pipeline already accepted `sideFaceLayout`. A profile
    /// or three-quarter face is the more failure-prone estimate, so review it
    /// explicitly before the archive is built.
    private func beginQualitySideAlignment() {
        isQualityAssessmentPresented = false
        guard let sideImage = qualitySideImage,
              let sideCG = sideImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            statusText = "Choose a side reference before adjusting its face alignment."
            return
        }
        let frontGeneration = arilsImageGeneration
        let sideGeneration = qualitySideImageGeneration
        if qualitySideFaceLayoutProposal != nil {
            // When invoked from the assessment sheet, let that presentation
            // dismiss before opening the cached alignment sheet. Presenting
            // both in the same run-loop turn can make AppKit ignore the second.
            Task { @MainActor in
                await Task.yield()
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                isQualitySideFaceAlignmentPresented = true
            }
            return
        }
        isArilsRigging = true
        statusText = "Detecting face markers in the Quality side reference…"
        Task { @MainActor in
            defer {
                if generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) {
                    isArilsRigging = false
                }
            }
            do {
                let pipeline = ArilsRiggingPipelines.make()
                let prepared = try await preparedQualitySideInput(
                    for: sideCG,
                    generation: sideGeneration,
                    using: pipeline
                )
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                let proposal = try await pipeline.faceLayoutProposal(
                    from: prepared,
                    selecting: qualitySideCandidate
                )
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                qualitySideFaceLayoutProposal = proposal
                isQualitySideFaceAlignmentPresented = true
                statusText = proposal.review.requiresReview
                    ? "Side-face detection is uncertain. Correct the markers before Build."
                    : "Check the side-reference markers before Build."
            } catch {
                guard generationsAreCurrent(
                    front: frontGeneration,
                    side: sideGeneration
                ) else { return }
                // A true profile may be outside the front-biased estimator's
                // domain. Do not dead-end the Quality flow: present a clearly
                // uncertain template that the user must place manually.
                qualitySideFaceLayoutProposal = fallbackSideFaceProposal(
                    imageSize: CGSize(width: sideCG.width, height: sideCG.height)
                )
                isQualitySideFaceAlignmentPresented = true
                statusText = "Side-face detection failed. Place the template markers manually before Build."
            }
        }
    }

    private func fallbackSideFaceProposal(imageSize: CGSize) -> FaceLayoutProposal {
        let normalized = qualitySideCandidate?.normalizedBounds
            ?? CGRect(x: 0, y: 0, width: 1, height: 1)
        let subject = CGRect(
            x: normalized.minX * imageSize.width,
            y: normalized.minY * imageSize.height,
            width: normalized.width * imageSize.width,
            height: normalized.height * imageSize.height
        )
        let headWidth = subject.width * 0.72
        let headHeight = min(subject.height * 0.48, headWidth * 1.15)
        let head = CGRect(
            x: subject.midX - headWidth * 0.5,
            y: subject.minY,
            width: headWidth,
            height: headHeight
        )
        let layout = FaceLayout(
            headRect: head,
            eyeLeftRect: CGRect(
                x: head.minX + head.width * 0.23,
                y: head.minY + head.height * 0.48,
                width: head.width * 0.17,
                height: head.height * 0.10
            ),
            eyeRightRect: CGRect(
                x: head.minX + head.width * 0.60,
                y: head.minY + head.height * 0.48,
                width: head.width * 0.17,
                height: head.height * 0.10
            ),
            mouthRect: CGRect(
                x: head.minX + head.width * 0.42,
                y: head.minY + head.height * 0.76,
                width: head.width * 0.16,
                height: head.height * 0.08
            ),
            confidence: 0.05
        )
        return FaceLayoutProposal(
            layout: layout,
            review: FaceLayoutReview(
                confidence: 0.05,
                issues: [.lowEstimatorConfidence]
            )
        )
    }

    @MainActor
    private func preparedFrontInput(
        for image: CGImage,
        generation: UUID,
        using pipeline: AutoRigPipeline
    ) async throws -> PreparedRiggingInput {
        guard generation == arilsImageGeneration else {
            throw CancellationError()
        }
        if let arilsPreparedInput {
            return arilsPreparedInput
        }
        let prepared = try await pipeline.prepare(image: image)
        guard generation == arilsImageGeneration else {
            throw CancellationError()
        }
        arilsPreparedInput = prepared
        return prepared
    }

    @MainActor
    private func preparedQualitySideInput(
        for image: CGImage,
        generation: UUID,
        using pipeline: AutoRigPipeline
    ) async throws -> PreparedRiggingInput {
        guard generation == qualitySideImageGeneration else {
            throw CancellationError()
        }
        if let qualitySidePreparedInput {
            return qualitySidePreparedInput
        }
        let prepared = try await pipeline.prepare(image: image)
        guard generation == qualitySideImageGeneration else {
            throw CancellationError()
        }
        qualitySidePreparedInput = prepared
        return prepared
    }

    @MainActor
    private func generationsAreCurrent(front: UUID, side: UUID) -> Bool {
        front == arilsImageGeneration && side == qualitySideImageGeneration
    }

    /// See-through is archive-build-only and opt-in. Candidate discovery and
    /// face review stay deterministic and never wait for the optional helper.
    private func makeArchiveRiggingPipeline() -> (AutoRigPipeline, (any HiddenRepairReporting)?) {
        guard isSeeThroughSelected else {
            return (ArilsRiggingPipelines.make(), nil)
        }
        if usesInstalledParts {
            let parts = PartRepairInpainter()
            return (ArilsRiggingPipelines.make(occlusionInpainter: parts, layerRefiner: parts), parts)
        }
        let client = SeeThroughInpainting.makeClient()
        return (ArilsRiggingPipelines.make(occlusionInpainter: client), client)
    }

    private func completedRiggingStatus(
        base: String,
        laMaClient: (any HiddenRepairReporting)?
    ) -> String {
        guard let report = laMaClient?.report, report.attempts > 0 else {
            repairNote = nil
            return base
        }
        if report.usedFallback {
            repairNote = T(
                "See-through を使えなかったため、標準の補修で作りました。",
                "See-through was unavailable, so standard repair was used."
            ) + (report.lastFailure.map { "（\($0)）" } ?? "")
        } else if (laMaClient as? PartRepairInpainter)?.parallax != nil {
            repairNote = T("部位に分けて、首を回すと前髪・顔・後ろ髪が奥行きに合わせて別々に動くようにしました（ベータ）。",
                           "Split into parts: the fringe, face and back hair now move apart by depth as the head turns (beta).")
        } else {
            repairNote = T("隠れた部分を See-through で描き足しました。", "See-through filled in the hidden areas.")
        }
        return base
    }

    private func selectArilsPreviewMode(_ mode: ArilsPreviewMode) {
        switch mode {
        case .standard:
            guard arilsEngine != nil else {
                arilsPreviewMode = .standard
                isArilsPreviewOn = false
                statusText = "Build a Standard Arils rig first."
                return
            }
            arilsPreviewMode = .standard
            isArilsPreviewOn = true
        case .quality2D, .quality3D:
            guard qualityEngine != nil else {
                arilsPreviewMode = .standard
                statusText = "Build a 2D Quality pair first."
                return
            }
            ArilsPreviewMode.choose(mode, current: &arilsPreviewMode, engine: qualityEngine)
            isArilsPreviewOn = true
            statusText = mode == .quality3D
                ? "3D Quality: depth turn + profile crossfade."
                : "2D Quality: front/profile crossfade."
        }
    }

    private func importRig(_ result: Result<URL, Error>) {
        do {
            let url = try result.get()
            let didStartAccessing = url.startAccessingSecurityScopedResource()
            defer {
                if didStartAccessing {
                    url.stopAccessingSecurityScopedResource()
                }
            }

            let data = try Data(contentsOf: url)
            let decoded = try RigDocument.decodeJSON(data)
            try decoded.validate()
            document = decoded
            selectedPartID = document?.parts.first?.id
            isRigApplied = false
            statusText = "Loaded rig JSON. Re-import the matching image if needed."
        } catch {
            statusText = "JSON load failed: \(error.localizedDescription)"
        }
    }

    private func saveRig() {
        guard let document else {
            return
        }

        do {
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.json]
            panel.nameFieldStringValue = "CastorRig.json"
            guard panel.runModal() == .OK, let url = panel.url else {
                return
            }
            try document.encodedJSON().write(to: url)
            statusText = "Saved \(url.lastPathComponent)."
        } catch {
            statusText = "JSON save failed: \(error.localizedDescription)"
        }
    }

    /// The pet ships with whatever Arils rigs were built for this image, but
    /// "Front only" in the side step means the pet should not turn to the side
    /// view, so the Quality archive is left out for both saving and GIF export.
    private func selectedPetArchives() throws -> (arils: Data?, quality: Data?) {
        let arilsArchiveData = try arilsEngine?.archiveData()
        let qualityArchiveData = arilsPreviewMode == .standard && arilsEngine != nil
            ? nil
            : try qualityEngine?.archive.data()
        return (arilsArchiveData, qualityArchiveData)
    }

    private func sharePetGIF() {
        guard canSavePet, let image, let document else { return }
        do {
            let archives = try selectedPetArchives()
            let asset = SavedPetCharacter(
                document: document,
                imageData: image.tiffRepresentation,
                arilsArchiveData: archives.arils,
                qualityArchiveData: archives.quality
            )
            PetGIFShareWindow.shared.show(asset: asset)
        } catch {
            statusText = "GIF用のキャラクターを読み込めませんでした: \(error.localizedDescription)"
        }
    }

    private func savePet() {
        guard canSavePet, let image, let document else {
            return
        }

        do {
            // The pet ships with whatever Arils rigs were built for this image:
            // the two-view Quality archive when available (the pet prefers it),
            // the standard archive as fallback, and always the classic
            // RiggedCharacterRenderer document for old-path compatibility.
            let archives = try selectedPetArchives()
            let arilsArchiveData = archives.arils
            let qualityArchiveData = archives.quality
            try PetCharacterStore.save(
                image: image,
                document: document,
                arilsArchiveData: arilsArchiveData,
                qualityArchiveData: qualityArchiveData
            )
            isRigApplied = true
            if qualityArchiveData != nil {
                statusText = "Character saved with the Arils Quality engine (front + side). Double-click a screen edge to call it."
            } else if arilsArchiveData != nil {
                statusText = "Character saved with the Arils engine. Double-click a screen edge to call it."
            } else {
                statusText = "Character saved. Double-click a screen edge to call it."
            }
            CastorPetController.shared.showPet()
        } catch {
            statusText = "Character save failed: \(error.localizedDescription)"
        }
    }
}

// MARK: - Creation steps

extension ImageRiggingView {
    fileprivate var isJapanese: Bool { displayLanguage == .japanese }
    fileprivate func T(_ japanese: String, _ english: String) -> String { isJapanese ? japanese : english }

    fileprivate func isStepDone(_ step: CreationStep) -> Bool {
        switch step {
        case .image: image != nil
        case .face: arilsFaceLayout != nil || arilsEngine != nil
        case .build: arilsEngine != nil
        case .side: qualityEngine != nil
        }
    }

    fileprivate func isStepReachable(_ step: CreationStep) -> Bool {
        switch step {
        case .image: true
        case .face: image != nil
        case .build: arilsFaceLayout != nil || arilsEngine != nil
        case .side: arilsEngine != nil || qualityEngine != nil
        }
    }

    /// See-through is used only when it was chosen and is ready: the 3D
    /// component is installed (any Mac), or this Mac can run the helper and it
    /// answered. Otherwise the standard repair is used.
    fileprivate var isSeeThroughSelected: Bool {
        hiddenRepair == .seeThrough && isSeeThroughReady
    }

    fileprivate var isSeeThroughReady: Bool {
        seeThroughStatus == .ready && (usesInstalledParts || SeeThroughRequirements.meetsRequirements)
    }

    /// See-through can be chosen while its helper is still loading; the build
    /// then waits behind the boiling pot.
    fileprivate var isSeeThroughChoosable: Bool {
        if usesInstalledParts { return seeThroughStatus == .ready }
        return SeeThroughRequirements.meetsRequirements && (seeThroughStatus == .ready || seeThroughStatus == .loading)
    }

    fileprivate var setupTexts: SetupTexts { SetupTexts(displayLanguage) }

    /// Nothing is installed and no helper answered: choosing See-through asks
    /// whether to download it.
    fileprivate var offersSeeThroughDownload: Bool {
        !usesInstalledParts && seeThroughStatus == .unavailable
    }

    /// The download that was asked for here ended: See-through is what the
    /// user wanted, so choose it once it is there.
    fileprivate func seeThroughSetupEnded() {
        refreshSeeThroughStatus()
        guard let outcome = setup.outcome, outcome.component == .seeThrough, outcome.action != .remove,
              outcome.status.phase == .finished, usesInstalledParts else { return }
        hiddenRepair = .seeThrough
        HiddenRegionRepairSettingsStore.current = .seeThrough
    }

    fileprivate func refreshSeeThroughStatus() {
        usesInstalledParts = PartRepairModel.isInstalled
        if usesInstalledParts {
            seeThroughStatus = .ready
            return
        }
        guard SeeThroughRequirements.meetsRequirements else {
            seeThroughStatus = .unavailable
            return
        }
        seeThroughStatus = .checking
        seeThroughWatchTask?.cancel()
        seeThroughWatchTask = Task { @MainActor in
            // Follow a loading helper until it is ready or gone.
            while !Task.isCancelled {
                let status = await SeeThroughInpainting.status()
                guard !Task.isCancelled else { return }
                if status != seeThroughStatus {
                    if status == .loading { seeThroughLoadingSince = Date() }
                    seeThroughStatus = status
                }
                guard status == .loading else { return }
                try? await Task.sleep(for: .seconds(1.5))
            }
        }
    }

    fileprivate func cancelHeaterWait() {
        heaterWaitTask?.cancel()
        heaterWaitTask = nil
        withAnimation(.easeOut(duration: 0.2)) { heaterStartedAt = nil }
        statusText = "Build was cancelled."
    }

    fileprivate func beginBuildProgress(estimate: TimeInterval, detail: String) {
        buildEstimate = estimate
        buildDetail = detail
        buildFinishedAt = nil
        withAnimation(.easeOut(duration: 0.2)) { buildStartedAt = Date() }
    }

    /// Shows the slurp for a moment, then reveals the finished character.
    fileprivate func finishBuildProgress(record kind: CreationTimeEstimate.Kind?) {
        guard let startedAt = buildStartedAt else { return }
        if let kind { CreationTimeEstimate.record(Date().timeIntervalSince(startedAt), for: kind) }
        let finished = Date()
        buildFinishedAt = finished
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(CupNoodleProgressView.slurpDuration))
            guard buildFinishedAt == finished else { return }
            endBuildProgress()
        }
    }

    fileprivate func endBuildProgress() {
        withAnimation(.easeIn(duration: 0.25)) {
            buildStartedAt = nil
            buildFinishedAt = nil
        }
    }

    fileprivate func cancelBuild() {
        buildTask?.cancel()
        buildTask = nil
        heaterWaitTask?.cancel()
        heaterWaitTask = nil
        heaterStartedAt = nil
        isArilsRigging = false
        endBuildProgress()
        statusText = "Build was cancelled."
    }

    /// Drops any built rig and in-flight build so a corrected face layout is
    /// rebuilt before it can be shown or saved.
    fileprivate func invalidateBuiltArilsRigs() {
        buildTask?.cancel()
        buildTask = nil
        heaterWaitTask?.cancel()
        heaterWaitTask = nil
        heaterStartedAt = nil
        endBuildProgress()
        arilsEngine = nil
        qualityEngine = nil
        arilsPreviewMode = .standard
        isArilsPreviewOn = false
        isArilsRigging = false
        arilsPreparedInput = nil
        repairNote = nil
    }

    fileprivate func startBuild() {
        guard let faceLayout = arilsFaceLayout else { return }
        if hiddenRepair == .seeThrough, SeeThroughRequirements.meetsRequirements, seeThroughStatus == .loading {
            // Boil first, then build with See-through once the helper is ready.
            let frontGeneration = arilsImageGeneration
            withAnimation(.easeOut(duration: 0.2)) { heaterStartedAt = Date() }
            heaterWaitTask?.cancel()
            heaterWaitTask = Task { @MainActor in
                while !Task.isCancelled {
                    let status = await SeeThroughInpainting.status()
                    guard !Task.isCancelled,
                          frontGeneration == arilsImageGeneration else { return }
                    if status != seeThroughStatus { seeThroughStatus = status }
                    if status != .loading { break }
                    try? await Task.sleep(for: .seconds(1.5))
                }
                guard !Task.isCancelled,
                      frontGeneration == arilsImageGeneration else { return }
                heaterWaitTask = nil
                withAnimation(.easeOut(duration: 0.2)) { heaterStartedAt = nil }
                guard let currentFaceLayout = arilsFaceLayout else { return }
                // Ready → See-through; anything else → the standard repair,
                // which `isSeeThroughSelected` picks on its own.
                buildConfirmedArilsPreview(selecting: arilsSelectedCandidate, faceLayout: currentFaceLayout)
            }
            return
        }
        buildConfirmedArilsPreview(selecting: arilsSelectedCandidate, faceLayout: faceLayout)
    }

    fileprivate func resetCreation() {
        buildTask?.cancel()
        buildTask = nil
        heaterWaitTask?.cancel()
        heaterWaitTask = nil
        heaterStartedAt = nil
        endBuildProgress()
        arilsImageGeneration = UUID()
        qualitySideImageGeneration = UUID()
        image = nil
        document = nil
        arilsEngine = nil
        qualityEngine = nil
        arilsPreviewMode = .standard
        isArilsPreviewOn = false
        isArilsRigging = false
        arilsPreparedInput = nil
        arilsCandidates = []
        arilsSelectedCandidate = nil
        arilsFaceLayout = nil
        faceLayoutProposal = nil
        pendingArilsCandidate = nil
        qualitySideImage = nil
        qualitySidePreparedInput = nil
        qualitySideFaceLayoutProposal = nil
        qualitySideFaceLayout = nil
        repairNote = nil
        creationStep = .image
        statusText = "Import an illustration to create a starter rig."
    }

    fileprivate var stepTitle: String {
        switch creationStep {
        case .image: T("1. 画像を選ぶ", "1. Choose an image")
        case .face: T("2. 顔の位置を確認", "2. Check the face")
        case .build: arilsEngine == nil ? T("3. キャラクターを作成", "3. Create the character") : T("キャラクターができました", "Your character is ready")
        case .side: T("4. 横向きの画像（任意）", "4. Side view (optional)")
        }
    }

    fileprivate var stepPanel: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline) {
                Text(stepTitle)
                    .font(.title3.weight(.semibold))
                Spacer(minLength: 8)
                moreMenu
            }
            stepContent
            Spacer(minLength: 0)
            if image != nil {
                Text(L(statusText))
                    .font(.caption)
                    .foregroundStyle(palette.secondaryText)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(18)
        .frame(maxHeight: .infinity, alignment: .top)
        .castorGlassSurface(palette: palette)
    }

    @ViewBuilder
    fileprivate var stepContent: some View {
        switch creationStep {
        case .image: imageStep
        case .face: faceStep
        case .build: buildStep
        case .side: sideStep
        }
    }

    @ViewBuilder
    private var imageStep: some View {
        note(T("キャラクターにしたいイラストを1枚選びます。左の枠へドラッグ＆ドロップしても読み込めます。",
               "Choose one illustration to bring to life. You can also drop it on the left."))
        if image == nil {
            primaryButton(T("画像を選ぶ…", "Choose image…"), systemImage: "photo") { openImagePanel() }
        } else {
            doneRow(T("画像を読み込みました", "Image loaded"))
            primaryButton(T("次へ", "Next"), systemImage: "chevron.right") { creationStep = .face }
            secondaryButton(T("別の画像を選ぶ…", "Choose another image…"), systemImage: "photo") { openImagePanel() }
            Button(T("寝た姿勢や大きな傾きを直す（任意）…", "Straighten a lying or tilted pose (optional)…")) {
                isPostureSheetPresented = true
            }
            .buttonStyle(.link)
            .font(.caption)
        }
    }

    @ViewBuilder
    private var faceStep: some View {
        if let proposal = faceLayoutProposal {
            note(T("目・口・頭の位置を自動で見つけました。ずれていたら、確認画面で点を動かして直します。",
                   "The eyes, mouth and head were found automatically. If they are off, drag the markers in the review."))
            if proposal.review.requiresReview, arilsFaceLayout == nil {
                warningRow(T("自動で見つけた位置に自信がありません。確認してください。", "The automatic result is uncertain. Please check it."))
            }
            if arilsFaceLayout == nil {
                primaryButton(T("顔の位置を確認する…", "Review face markers…"), systemImage: "face.dashed") { openFrontFaceReview() }
            } else {
                doneRow(T("この位置で作成します", "This alignment will be used"))
                primaryButton(T("次へ", "Next"), systemImage: "chevron.right") { creationStep = .build }
                secondaryButton(T("もう一度確認する…", "Review again…"), systemImage: "face.dashed") { openFrontFaceReview() }
            }
            Picker(T("AIの提案に使う接続", "AI for suggestions"), selection: aiProviderBinding) {
                ForEach(ArilsAIProvider.allCases) { provider in
                    Text(provider == .ollama ? T("端末内（LM Studio / Ollama）", "On this Mac (LM Studio / Ollama)") : provider.label)
                        .tag(provider)
                }
            }
            .font(.caption)
            .help(T("確認画面の「AIで提案」で使います。Codex / Claude Code は送信前に確認します。",
                    "Used by “Suggest with AI” in the review. Codex and Claude Code ask before sending the image."))
        } else if isArilsRigging {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(T("顔を探しています…", "Finding the face…"))
            }
            // The models are prepared for this Mac the first time they load,
            // and again after an update; that run can take much longer.
            note(T("初回やアップデートの直後は、準備のため時間がかかることがあります。",
                   "The first run, and the first after an update, can take longer while it gets ready."))
        } else if image != nil {
            note(T("まだ顔の位置を探していません。", "The face has not been located yet."))
            primaryButton(T("顔を探す", "Find the face"), systemImage: "face.dashed") { toggleArilsPreview() }
        }
    }

    @ViewBuilder
    private var buildStep: some View {
        if buildStartedAt != nil, buildFinishedAt == nil {
            note(T("作成しています。左に残り時間の目安が出ます。", "Creating. The remaining time is shown on the left."))
        } else if arilsEngine != nil {
            doneRow(T("作成しました", "Created"))
            if let repairNote { note(repairNote) }
            note(T("マウスを近づけると視線が動きます。下の idle / thinking などで表情を試せます。",
                   "Hover to move the gaze. Try expressions with idle / thinking below."))
            primaryButton(T("デスクトップに出す", "Show on desktop"), systemImage: "sparkles") { savePet() }
                .disabled(!canSavePet)
            secondaryButton(T("声と性格を選ぶ…", "Voice and personality…"), systemImage: "person.wave.2") { isVoiceSelectionPresented = true }
                .disabled(document == nil)
            secondaryButton(T("GIFを作ってXで共有…", "Make a GIF for X…"), systemImage: "square.and.arrow.up") { sharePetGIF() }
                .disabled(!canSavePet)
            Divider()
            note(T("首をもっと立体的に回したいときは、横向きの画像を追加できます。", "To turn the head further, you can add a side view."))
            secondaryButton(T("横向きの画像も使う", "Add a side view"), systemImage: "chevron.right") { creationStep = .side }
        } else {
            note(T("首を動かすと見える、絵に描かれていない部分（後ろ髪・首など）をどう埋めるか選びます。",
                   "Choose how to fill the parts the drawing does not show, such as the hair and neck behind the face."))
            repairOption(.standard,
                         title: T("標準", "Standard"),
                         detail: T("追加の準備はいりません。すぐに終わります。", "No setup needed. Finishes quickly."),
                         enabled: true)
            repairOption(.seeThrough,
                         title: usesInstalledParts || offersSeeThroughDownload
                            ? T("See-through で部位に分ける", "Split into parts with See-through")
                            : T("See-through で描き足す", "Fill in with See-through"),
                         detail: seeThroughDetail,
                         enabled: isSeeThroughChoosable || offersSeeThroughDownload && setup.work == nil,
                         beta: true)
                .confirmationDialog(setupTexts.installTitle(.seeThrough), isPresented: $asksForSeeThrough) {
                    Button(T("ダウンロード", "Download")) { setup.start(.install, .seeThrough) }
                    Button(T("キャンセル", "Cancel"), role: .cancel) {}
                } message: { Text(setupTexts.installDetail(.seeThrough)) }
            if let work = setup.work, work.component == .seeThrough { SetupProgressRow(texts: setupTexts, work: work) }
            if let outcome = setup.outcome, outcome.component == .seeThrough { SetupOutcomeRow(texts: setupTexts, outcome: outcome) }
            if hiddenRepair == .seeThrough, seeThroughStatus == .loading, heaterStartedAt == nil {
                BoilingHeaterView(palette: palette, japanese: isJapanese,
                                  startedAt: seeThroughLoadingSince, compact: true)
            }
            primaryButton(T("キャラクターを作成", "Create character"), systemImage: "wand.and.stars") { startBuild() }
                .disabled(arilsFaceLayout == nil || isArilsRigging)
        }
    }

    private var seeThroughDetail: String {
        if usesInstalledParts, seeThroughStatus == .ready {
            return T("絵を部位に分け、首を回すと前髪・顔・後ろ髪が奥行きに合わせて別々に動きます。隠れた後ろ髪や首も描き足します。このMacの中で数秒で終わります。",
                     "Splits the drawing into parts so the fringe, face and back hair move apart by depth as the head turns, and fills in the hidden hair and neck. Takes a few seconds on this Mac.")
        }
        if seeThroughStatus == .unavailable {
            return T("絵を部位に分け、首を回すと前髪・顔・後ろ髪が別々に動くようにします。押すとダウンロードするか確認します（約110MB）。",
                     "Splits the drawing into parts, so the fringe, face and back hair move apart as the head turns. Press to download it (about 110 MB); Castor asks first.")
        }
        if !SeeThroughRequirements.meetsRequirements {
            return T("Apple Silicon・メモリ\(SeeThroughRequirements.minimumMemoryGB)GB以上のMacで使えます（このMacは\(SeeThroughRequirements.memoryGB)GB）。",
                     "Needs Apple Silicon with \(SeeThroughRequirements.minimumMemoryGB) GB of memory or more (this Mac: \(SeeThroughRequirements.memoryGB) GB).")
        }
        switch seeThroughStatus {
        case .unknown, .checking:
            return T("補助ツールを確認しています…", "Checking the helper…")
        case .unavailable:
            return T("See-through の補助ツールが起動していません。", "The See-through helper is not running.")
        case .loading:
            return T("補助ツールが読み込み中です。選んでおくと、読み込みが終わってから作成します。",
                     "The helper is loading. If you choose it, creation starts when loading finishes.")
        case .ready:
            let minutes = max(1, Int((CreationTimeEstimate.seconds(for: .seeThrough) / 60).rounded()))
            return T("後ろ髪や首を描き足します。約\(minutes)分かかります。", "Draws the hidden hair and neck. Takes about \(minutes) min.")
        }
    }

    @ViewBuilder
    private var sideStep: some View {
        if qualityEngine != nil {
            doneRow(T("横向きの画像を使えるようになりました", "The side view is ready"))
            Text(T("首の回し方", "How the head turns"))
                .font(.callout.weight(.semibold))
            turnOption(.standard, title: T("正面だけ", "Front only"),
                       detail: T("横向きの画像を使いません。", "Does not use the side view."))
                .disabled(arilsEngine == nil)
            turnOption(.quality2D, title: T("横顔に切り替え", "Switch to the side face"),
                       detail: T("正面と横顔をなめらかに入れ替えます。", "Blends smoothly between front and side."))
            turnOption(.quality3D, title: T("奥行きで回す", "Turn with depth"),
                       detail: T("奥行きをつけて回します。回しきったところで止まり、横顔には切り替えません。",
                                 "Turns with depth and stops at its limit, without switching to the side face."))
            primaryButton(T("デスクトップに出す", "Show on desktop"), systemImage: "sparkles") { savePet() }
                .disabled(!canSavePet)
            HStack {
                secondaryButton(T("位置を直す…", "Fix markers…"), systemImage: "face.dashed") { beginQualitySideAlignment() }
                secondaryButton(T("別の画像…", "Other image…"), systemImage: "photo") { isQualitySideImporterPresented = true }
            }
        } else if isArilsRigging, buildStartedAt == nil {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(T("横向きの画像を確認しています…", "Checking the side view…"))
            }
        } else if qualitySideImage != nil, buildStartedAt == nil {
            note(T("横向きの画像を読み込みました。顔の位置を確認すると作成が始まります。",
                   "Side view loaded. Building starts after you confirm its face markers."))
            primaryButton(T("横向きの顔の位置を確認する…", "Review side face markers…"), systemImage: "face.dashed") { beginQualitySideAlignment() }
            secondaryButton(T("別の画像を選ぶ…", "Choose another image…"), systemImage: "photo") { isQualitySideImporterPresented = true }
        } else if buildStartedAt == nil {
            note(T("同じキャラクターが左右どちらかに約60°向いた絵があると、首を回したときに横顔へ自然につながります。ポーズ・表情・大きさは正面の絵とできるだけ揃えてください。",
                   "A drawing of the same character turned about 60° left or right lets the head turn naturally into a side view. Keep the pose, expression and size close to the front image."))
            primaryButton(T("横向きの画像を選ぶ…", "Choose side image…"), systemImage: "person.crop.rectangle.badge.plus") { isQualitySideImporterPresented = true }
            Button(T("使わずに戻る", "Skip")) { creationStep = .build }
                .buttonStyle(.link)
        } else {
            note(T("作成しています。左に残り時間の目安が出ます。", "Creating. The remaining time is shown on the left."))
        }
    }

    private var moreMenu: some View {
        Menu {
            Button(L("保存キャラクターを読み込む")) { importSavedPet() }
            if image != nil {
                Button(T("最初からやり直す", "Start over"), role: .destructive) { resetCreation() }
            }
            if isManualRiggingEnabled {
                Divider()
                Button(L("Load JSON")) { isRigImporterPresented = true }
                Button(L("Save JSON")) { saveRig() }
                    .disabled(document == nil)
                Button(L(isRigApplied ? "Edit Ranges" : "Apply Rig")) {
                    isRigApplied.toggle()
                    statusText = isRigApplied ? "Rig applied." : "Editing ranges."
                }
                .disabled(document == nil)
                Button(L(isArilsPreviewOn ? "Back to the classic rig preview" : "Arils")) { toggleArilsPreview() }
                    .disabled(image == nil || isArilsRigging)
            }
        } label: {
            Image(systemName: "ellipsis.circle")
                .font(.title3)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(T("そのほかの操作", "More"))
    }

    private var aiProviderBinding: Binding<ArilsAIProvider> {
        Binding(
            get: { ArilsAISettingsStore.current.provider },
            set: { provider in
                var settings = ArilsAISettingsStore.current
                settings.provider = provider
                ArilsAISettingsStore.current = settings
            }
        )
    }

    private func openFrontFaceReview() {
        pendingArilsCandidate = arilsSelectedCandidate
        isFaceAlignmentPresented = true
    }

    // MARK: Panel building blocks

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.callout)
            .foregroundStyle(palette.secondaryText)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func doneRow(_ text: String) -> some View {
        Label(text, systemImage: "checkmark.circle.fill")
            .font(.callout.weight(.medium))
    }

    private func warningRow(_ text: String) -> some View {
        Label(text, systemImage: "exclamationmark.triangle")
            .font(.callout)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func primaryButton(_ title: String, systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: systemImage)
                .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .tint(palette.accent)
        .controlSize(.large)
    }

    private func secondaryButton(_ title: String, systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: systemImage)
                .frame(maxWidth: .infinity)
        }
        .buttonStyle(.bordered)
    }

    private func choiceRow(title: String, detail: String, selected: Bool, beta: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                    .foregroundStyle(selected ? palette.accent : palette.secondaryText)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(title).fontWeight(.semibold)
                        if beta {
                            Text(T("ベータ", "Beta"))
                                .font(.caption2.weight(.bold))
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1)
                                .overlay(Capsule().strokeBorder(palette.secondaryText.opacity(0.6)))
                        }
                    }
                    Text(detail)
                        .font(.caption)
                        .foregroundStyle(palette.secondaryText)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(10)
            .background(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(selected ? palette.accent : palette.readoutBorder, lineWidth: selected ? 1.5 : 1)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func repairOption(_ value: HiddenRegionRepair, title: String, detail: String, enabled: Bool, beta: Bool = false) -> some View {
        let effective: HiddenRegionRepair = hiddenRepair == .seeThrough && isSeeThroughChoosable ? .seeThrough : .standard
        return choiceRow(title: title, detail: detail, selected: effective == value, beta: beta) {
            if value == .seeThrough, offersSeeThroughDownload {
                asksForSeeThrough = true
                return
            }
            hiddenRepair = value
            HiddenRegionRepairSettingsStore.current = value
        }
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.55)
    }

    private func turnOption(_ mode: ArilsPreviewMode, title: String, detail: String) -> some View {
        choiceRow(title: title, detail: detail, selected: arilsPreviewMode == mode) {
            ArilsPreviewMode.choose(mode, current: &arilsPreviewMode, engine: qualityEngine)
        }
    }
}

private struct ArilsFaceAlignmentSheet: View {
    @AppStorage("Castor.SettingsDisplayLanguage") private var displayLanguage: SettingsDisplayLanguage = .systemDefault
    private func L(_ source: String) -> String { CastorAppStrings.label(source, language: displayLanguage) }

    private enum Feature: String, CaseIterable, Identifiable {
        case head = "Head / neck"
        case leftEye = "Left eye"
        case rightEye = "Right eye"
        case mouth = "Mouth"

        var id: Self { self }
        var color: Color {
            switch self {
            case .head: .cyan
            case .leftEye: .green
            case .rightEye: .blue
            case .mouth: .pink
            }
        }
    }

    let image: NSImage
    let proposal: FaceLayoutProposal
    /// false: the confirm button only accepts the layout (the build happens
    /// in a later creation step), so it must not promise to build.
    let buildsImmediately: Bool
    let build: (FaceLayout) -> Void
    let cancel: () -> Void

    private let pixelSize: CGSize
    @State private var layout: FaceLayout
    @State private var automaticSourceID: String
    @State private var selectedFeature: Feature = .head
    @State private var aiCoordinator = ArilsAIAdjustmentCoordinator()
    @State private var aiTask: Task<Void, Never>?
    @State private var aiProposal: ArilsAIAdjustmentProposal?
    @State private var layoutBeforeAI: FaceLayout?
    @State private var aiError: String?
    @State private var isExternalSendConfirmationPresented = false

    init(
        image: NSImage,
        proposal: FaceLayoutProposal,
        initialLayout: FaceLayout?,
        buildsImmediately: Bool = true,
        build: @escaping (FaceLayout) -> Void,
        cancel: @escaping () -> Void
    ) {
        self.image = image
        self.proposal = proposal
        self.buildsImmediately = buildsImmediately
        self.build = build
        self.cancel = cancel
        if let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) {
            pixelSize = CGSize(width: cgImage.width, height: cgImage.height)
        } else {
            pixelSize = image.size
        }
        _layout = State(initialValue: initialLayout ?? proposal.layout)
        _automaticSourceID = State(initialValue: proposal.sourceID)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(L("Check face alignment"))
                .font(.title2.weight(.semibold))
            Text(L("Drag each marker on the image. Use the sliders to correct its size. The cyan bottom edge is the neck cut used to move the head."))
                .font(.callout)
                .foregroundStyle(.secondary)

            HStack(alignment: .top, spacing: 18) {
                GeometryReader { geometry in
                    let transform = FaceAspectFitTransform(imageSize: pixelSize, canvasSize: geometry.size)
                    ZStack(alignment: .topLeading) {
                        Image(nsImage: image)
                            .resizable()
                            .frame(width: transform.contentRect.width, height: transform.contentRect.height)
                            .position(x: transform.contentRect.midX, y: transform.contentRect.midY)

                        ForEach(Feature.allCases) { feature in
                            FaceAlignmentMarker(
                                rect: rectBinding(for: feature),
                                imageBounds: CGRect(origin: .zero, size: pixelSize),
                                transform: transform,
                                color: feature.color,
                                isSelected: selectedFeature == feature,
                                label: feature.rawValue,
                                select: { selectedFeature = feature }
                            )
                        }
                    }
                    .clipped()
                }
                .frame(minWidth: 500, minHeight: 500)
                .background(.black.opacity(0.16), in: RoundedRectangle(cornerRadius: 12))

                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        Picker(L("Marker"), selection: $selectedFeature) {
                            ForEach(Feature.allCases) { feature in
                                Text(L(feature.rawValue)).tag(feature)
                            }
                        }

                        if automaticChoices.count > 1 {
                            Picker(L("Detection candidate"), selection: $automaticSourceID) {
                                ForEach(automaticChoices) { candidate in
                                    Text(L(candidate.sourceLabel)).tag(candidate.id)
                                }
                            }
                            .onChange(of: automaticSourceID) {
                                selectAutomaticCandidate()
                            }

                            Text(L("Candidates are reviewed independently. Switching does not build or save anything."))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }

                        coordinateSlider("X", component: .x)
                        coordinateSlider("Y", component: .y)
                        coordinateSlider(L("Width"), component: .width)
                        coordinateSlider(L("Height"), component: .height)

                        if let hidden = hiddenEyeBinding(for: selectedFeature) {
                            Toggle(L("This eye is hidden (keep it still)"), isOn: hidden)
                            Text(L("Use this when hair or the turn of the face covers the eye. It will not blink or follow the gaze, and the picture there stays as drawn."))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }

                        Divider()
                        Label(L("Automatic confidence: \(Int((selectedAutomaticChoice.review.confidence * 100).rounded()))%"),
                            systemImage: selectedAutomaticChoice.review.requiresReview
                                ? "exclamationmark.triangle.fill"
                                : "checkmark.circle.fill"
                        )
                        .foregroundStyle(selectedAutomaticChoice.review.requiresReview ? .orange : .green)

                        Text(L("Estimated by: \(selectedAutomaticChoice.sourceLabel)"))
                            .font(.caption)
                            .foregroundStyle(.secondary)

                        if AnimeFaceLandmarksSettingsStore.isEnabled,
                           AnimeFaceLandmarksSettingsStore.visionPlacedMarkers(preferredSource: proposal.sourceLabel) {
                            Label {
                                Text(AnimeFaceLandmarksSettingsStore.landmarkModelWasMissing(
                                    enabled: true, candidateSources: automaticChoices.map(\.sourceLabel)
                                )
                                     ? L("The anime landmark model found no face in this image, so Apple Vision placed the markers.")
                                     : L("The anime landmark model could not read this face well (photos and unusual proportions are hard for it), so Apple Vision placed the markers. You can switch back under Detection candidate."))
                            } icon: {
                                Image(systemName: "info.circle")
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        } else if AnimeFaceLandmarksSettingsStore.landmarkModelWasMissing(
                            enabled: AnimeFaceLandmarksSettingsStore.isEnabled,
                            candidateSources: automaticChoices.map(\.sourceLabel)
                        ) {
                            Label {
                                Text(AnimeFaceLandmarksSettingsStore.modelsAreInstalled
                                     ? L("The anime landmark model found no face in this image, so the built-in estimator placed the markers.")
                                     : L("The anime landmark model is not included in this build, so the built-in estimator placed the markers."))
                            } icon: {
                                Image(systemName: "info.circle")
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        }

                        if selectedAutomaticChoice.review.issues.isEmpty {
                            Text(L("No geometric warning was found. Visual confirmation is still recommended."))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        } else {
                            ForEach(selectedAutomaticChoice.review.issues, id: \.self) { issue in
                                Text("• \(L(message(for: issue)))")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }

                        Text(L("The head box is a search area. Arils follows the nearby subject silhouette and facial markers to build a soft curved head/neck mask."))
                            .font(.caption)
                            .foregroundStyle(.secondary)

                        Divider()
                        aiAdjustmentControls

                        Button(L("Reset to automatic")) {
                            resetToAutomatic()
                        }
                    }
                }
                .frame(width: 300)
            }

            HStack {
                if !layoutIsValid {
                    Label(L("Keep every marker inside the image, with width and height of at least one pixel."), systemImage: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(.orange)
                } else if !layout.hasConventionalFeaturePlacement {
                    Label(L("Unusual face alignment. If these positions match your drawing, you can build with them."), systemImage: "info.circle")
                        .font(.caption)
                        .foregroundStyle(.orange)
                }
                Spacer()
                Button(L("Cancel")) {
                    stopAIWork()
                    cancel()
                }
                Button(L(buildsImmediately
                    ? (aiProposal == nil ? "Build with this alignment" : "Approve AI alignment and build")
                    : (aiProposal == nil ? "Use this alignment" : "Approve AI alignment"))) {
                    stopAIWork()
                    build(layout)
                }
                    .buttonStyle(.borderedProminent)
                    .disabled(!layoutIsValid)
            }
        }
        .padding(24)
        .frame(width: 900, height: 700)
        .alert(L("Send image to \(aiSettings.provider.label)?"),
            isPresented: $isExternalSendConfirmationPresented
        ) {
            Button(L("Cancel"), role: .cancel) {}
            Button(L("Send image")) { startAISuggestion() }
        } message: {
            Text(L("A temporary copy of this image and its current marker coordinates will be sent through the configured localhost \(aiSettings.provider.label) connection. The returned proposal will still require your approval."))
        }
        .onDisappear { stopAIWork() }
    }

    @ViewBuilder
    private var aiAdjustmentControls: some View {
        let settings = aiSettings

        Label(L("AI alignment suggestion"), systemImage: "wand.and.stars")
            .font(.callout.weight(.semibold))

        Text(L("Reviewer: \(settings.provider.label). The suggestion only moves the markers in this preview; it cannot build or save the rig."))
            .font(.caption)
            .foregroundStyle(.secondary)

        if aiCoordinator.isWorking {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(L(aiCoordinator.status.isEmpty ? "Reviewing alignment..." : aiCoordinator.status))
                    .font(.caption)
            }
        }

        if let approval = aiCoordinator.pendingApproval {
            VStack(alignment: .leading, spacing: 8) {
                Label(L(approval.title), systemImage: "checkmark.shield")
                    .font(.caption.weight(.semibold))
                Text(approval.detail)
                    .font(.caption2.monospaced())
                    .textSelection(.enabled)
                HStack {
                    Button(L("Decline")) { aiCoordinator.resolvePendingApproval(approved: false) }
                    Button(L("Allow once")) { aiCoordinator.resolvePendingApproval(approved: true) }
                        .buttonStyle(.borderedProminent)
                }
            }
            .padding(10)
            .background(.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
        }

        if let aiProposal {
            VStack(alignment: .leading, spacing: 5) {
                Label(L("\(aiProposal.provider.label) confidence: \(Int((aiProposal.confidence * 100).rounded()))%"),
                    systemImage: "eye.circle.fill"
                )
                .font(.caption.weight(.semibold))
                if !aiProposal.explanation.isEmpty {
                    Text(aiProposal.explanation)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Text(L("Review the overlaid markers, adjust them if needed, then use the approval-and-build button below."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(10)
            .background(.green.opacity(0.10), in: RoundedRectangle(cornerRadius: 10))
        }

        if let aiError {
            Label(aiError, systemImage: "exclamationmark.triangle.fill")
                .font(.caption)
                .foregroundStyle(.orange)
        }

        HStack {
            Button(L(aiProposal == nil ? "Suggest with AI" : "Ask AI again")) {
                requestAISuggestion()
            }
            .disabled(aiCoordinator.isWorking)

            if aiProposal != nil {
                Button(L("Revert AI suggestion")) { revertAISuggestion() }
                    .buttonStyle(.plain)
            }
        }
    }

    private var aiSettings: ArilsAISettings {
        ArilsAISettingsStore.current
    }

    private var automaticChoices: [FaceLayoutAlternative] {
        [
            FaceLayoutAlternative(
                id: proposal.sourceID,
                sourceLabel: proposal.sourceLabel,
                layout: proposal.layout,
                review: proposal.review
            )
        ] + proposal.alternatives
    }

    private var selectedAutomaticChoice: FaceLayoutAlternative {
        automaticChoices.first { $0.id == automaticSourceID } ?? automaticChoices[0]
    }

    private func requestAISuggestion() {
        if aiSettings.provider.isExternal {
            isExternalSendConfirmationPresented = true
        } else {
            startAISuggestion()
        }
    }

    private func startAISuggestion() {
        stopAIWork()
        let currentLayout = layout
        let provider = aiSettings.provider
        layoutBeforeAI = currentLayout
        aiProposal = nil
        aiError = nil
        aiTask = Task { @MainActor in
            do {
                let suggestion = try await aiCoordinator.suggest(
                    image: image,
                    currentLayout: currentLayout,
                    review: selectedAutomaticChoice.review,
                    provider: provider
                )
                try Task.checkCancellation()
                // The reviewer only places boxes; whether an eye is hidden
                // stays as the person (or the landmark model) set it.
                var suggested = suggestion.layout
                suggested.eyeLeftHidden = layout.eyeLeftHidden
                suggested.eyeRightHidden = layout.eyeRightHidden
                layout = suggested
                aiProposal = suggestion
            } catch is CancellationError {
                // Closing the sheet or starting another request intentionally cancels this review.
            } catch {
                aiError = error.localizedDescription
            }
        }
    }

    private func revertAISuggestion() {
        if let layoutBeforeAI {
            layout = layoutBeforeAI
        }
        layoutBeforeAI = nil
        aiProposal = nil
        aiError = nil
    }

    private func resetToAutomatic() {
        stopAIWork()
        layout = selectedAutomaticChoice.layout
        layoutBeforeAI = nil
        aiProposal = nil
        aiError = nil
    }

    private func selectAutomaticCandidate() {
        stopAIWork()
        layout = selectedAutomaticChoice.layout
        layoutBeforeAI = nil
        aiProposal = nil
        aiError = nil
    }

    private func stopAIWork() {
        aiTask?.cancel()
        aiTask = nil
        aiCoordinator.cancel()
    }

    private enum RectComponent { case x, y, width, height }

    private func coordinateSlider(_ label: String, component: RectComponent) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(L(label))
                .font(.caption)
            Slider(value: normalizedBinding(component), in: 0...1)
        }
    }

    private func normalizedBinding(_ component: RectComponent) -> Binding<Double> {
        Binding(
            get: {
                let rect = rect(for: selectedFeature)
                return switch component {
                case .x: Double(rect.minX / max(1, pixelSize.width))
                case .y: Double(rect.minY / max(1, pixelSize.height))
                case .width: Double(rect.width / max(1, pixelSize.width))
                case .height: Double(rect.height / max(1, pixelSize.height))
                }
            },
            set: { value in
                var rect = rect(for: selectedFeature)
                switch component {
                case .x: rect.origin.x = value * pixelSize.width
                case .y: rect.origin.y = value * pixelSize.height
                case .width: rect.size.width = max(2, value * pixelSize.width)
                case .height: rect.size.height = max(2, value * pixelSize.height)
                }
                setRect(rect.clamped(to: CGRect(origin: .zero, size: pixelSize)), for: selectedFeature)
            }
        )
    }

    private func hiddenEyeBinding(for feature: Feature) -> Binding<Bool>? {
        switch feature {
        case .leftEye: $layout.eyeLeftHidden
        case .rightEye: $layout.eyeRightHidden
        case .head, .mouth: nil
        }
    }

    private func rectBinding(for feature: Feature) -> Binding<CGRect> {
        Binding(
            get: { rect(for: feature) },
            set: { setRect($0, for: feature) }
        )
    }

    private func rect(for feature: Feature) -> CGRect {
        switch feature {
        case .head: layout.headRect
        case .leftEye: layout.eyeLeftRect
        case .rightEye: layout.eyeRightRect
        case .mouth: layout.mouthRect
        }
    }

    private func setRect(_ rect: CGRect, for feature: Feature) {
        switch feature {
        case .head: layout.headRect = rect
        case .leftEye: layout.eyeLeftRect = rect
        case .rightEye: layout.eyeRightRect = rect
        case .mouth: layout.mouthRect = rect
        }
    }

    private var layoutIsValid: Bool {
        layout.hasUsableMarkerBounds(imageWidth: Int(pixelSize.width), imageHeight: Int(pixelSize.height))
    }

    private func message(for issue: FaceLayoutReviewIssue) -> String {
        switch issue {
        case .lowEstimatorConfidence: "Facial features were weak in the source image."
        case .headExtendsTooLow: "The detected head may extend into the torso."
        case .headIsTooLarge: "Hair or clothing may have been included in the head."
        case .eyesOutsideHead: "One or both eyes are outside the detected head."
        case .eyesMisaligned: "The eyes have an unusual vertical offset."
        case .eyesTooCloseOrFar: "The eye spacing looks unusual for this head."
        case .mouthOutsideHead: "The mouth is outside the detected head."
        case .mouthNotBelowEyes: "The mouth was not found below the eyes."
        case .mouthFarFromFaceAxis: "The mouth is far from the center between the eyes."
        }
    }
}

private struct FaceAspectFitTransform {
    let imageSize: CGSize
    let canvasSize: CGSize

    var contentRect: CGRect {
        let scale = min(
            canvasSize.width / max(1, imageSize.width),
            canvasSize.height / max(1, imageSize.height)
        )
        let size = CGSize(width: imageSize.width * scale, height: imageSize.height * scale)
        return CGRect(
            x: (canvasSize.width - size.width) / 2,
            y: (canvasSize.height - size.height) / 2,
            width: size.width,
            height: size.height
        )
    }

    func displayRect(for imageRect: CGRect) -> CGRect {
        let content = contentRect
        return CGRect(
            x: content.minX + imageRect.minX / max(1, imageSize.width) * content.width,
            y: content.minY + imageRect.minY / max(1, imageSize.height) * content.height,
            width: imageRect.width / max(1, imageSize.width) * content.width,
            height: imageRect.height / max(1, imageSize.height) * content.height
        )
    }
}

private struct FaceAlignmentMarker: View {
    @AppStorage("Castor.SettingsDisplayLanguage") private var displayLanguage: SettingsDisplayLanguage = .systemDefault
    private func L(_ source: String) -> String { CastorAppStrings.label(source, language: displayLanguage) }

    @Binding var rect: CGRect
    let imageBounds: CGRect
    let transform: FaceAspectFitTransform
    let color: Color
    let isSelected: Bool
    let label: String
    let select: () -> Void

    @State private var dragStart: CGRect?

    var body: some View {
        let displayRect = transform.displayRect(for: rect)
        RoundedRectangle(cornerRadius: 5)
            .fill(color.opacity(isSelected ? 0.20 : 0.09))
            .overlay(RoundedRectangle(cornerRadius: 5).stroke(color, lineWidth: isSelected ? 3 : 2))
            .overlay(alignment: .topLeading) {
                Text(L(label))
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 4)
                    .background(color.opacity(0.85), in: Capsule())
                    .offset(y: -16)
            }
            .frame(width: max(12, displayRect.width), height: max(12, displayRect.height))
            .position(x: displayRect.midX, y: displayRect.midY)
            .contentShape(Rectangle())
            .onTapGesture(perform: select)
            .gesture(
                DragGesture(minimumDistance: 1)
                    .onChanged { value in
                        select()
                        let start = dragStart ?? rect
                        if dragStart == nil { dragStart = rect }
                        let content = transform.contentRect
                        var moved = start
                        moved.origin.x += value.translation.width / max(1, content.width) * imageBounds.width
                        moved.origin.y += value.translation.height / max(1, content.height) * imageBounds.height
                        rect = moved.clamped(to: imageBounds)
                    }
                    .onEnded { _ in dragStart = nil }
            )
            .accessibilityLabel(L(label))
    }
}

private extension CGRect {
    var isFinitePositive: Bool {
        minX.isFinite && minY.isFinite && width.isFinite && height.isFinite && width >= 2 && height >= 2
    }

    func clamped(to bounds: CGRect) -> CGRect {
        var result = standardized
        result.size.width = min(max(2, result.width), bounds.width)
        result.size.height = min(max(2, result.height), bounds.height)
        result.origin.x = min(max(bounds.minX, result.minX), bounds.maxX - result.width)
        result.origin.y = min(max(bounds.minY, result.minY), bounds.maxY - result.height)
        return result
    }
}

private struct ArilsCandidateSelectionSheet: View {
    @AppStorage("Castor.SettingsDisplayLanguage") private var displayLanguage: SettingsDisplayLanguage = .systemDefault
    private func L(_ source: String) -> String { CastorAppStrings.label(source, language: displayLanguage) }

    let image: NSImage?
    let candidates: [RiggingSubjectCandidate]
    let select: (RiggingSubjectCandidate) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(L("Choose the character to animate"))
                .font(.title3.weight(.semibold))
            Text(L("Only disconnected foreground regions can be separated. The characters you do not choose will become transparent."))
                .font(.callout)
                .foregroundStyle(.secondary)

            if let image {
                GeometryReader { geometry in
                    let imageSize = image.size
                    let scale = min(geometry.size.width / max(1, imageSize.width), geometry.size.height / max(1, imageSize.height))
                    let contentSize = CGSize(width: imageSize.width * scale, height: imageSize.height * scale)
                    let origin = CGPoint(
                        x: (geometry.size.width - contentSize.width) / 2,
                        y: (geometry.size.height - contentSize.height) / 2
                    )
                    ZStack(alignment: .topLeading) {
                        Image(nsImage: image)
                            .resizable()
                            .frame(width: contentSize.width, height: contentSize.height)
                            .position(x: origin.x + contentSize.width / 2, y: origin.y + contentSize.height / 2)
                        ForEach(Array(candidates.enumerated()), id: \.element.id) { index, candidate in
                            let bounds = candidate.normalizedBounds
                            Button { select(candidate) } label: {
                                Text("\(index + 1)")
                                    .font(.headline.monospacedDigit())
                                    .foregroundStyle(.white)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                                    .padding(6)
                                    .background(Color.accentColor.opacity(0.18))
                                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.accentColor, lineWidth: 3))
                            }
                            .buttonStyle(.plain)
                            .frame(width: max(28, bounds.width * contentSize.width), height: max(28, bounds.height * contentSize.height))
                            .position(
                                x: origin.x + (bounds.minX + bounds.width / 2) * contentSize.width,
                                y: origin.y + (bounds.minY + bounds.height / 2) * contentSize.height
                            )
                        }
                    }
                }
                .frame(height: 420)
            }
        }
        .padding(24)
        .frame(width: 620)
    }
}

private struct QualityPairAssessmentSheet: View {
    @AppStorage("Castor.SettingsDisplayLanguage") private var displayLanguage: SettingsDisplayLanguage = .systemDefault
    private func L(_ source: String) -> String { CastorAppStrings.label(source, language: displayLanguage) }

    let assessment: QualityPairAssessment?
    let sideFileName: String
    @Binding var sideDirection: QualitySideDirection
    let useQuality: () -> Void
    let dismiss: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(L("Arils-2D-Quality reference check"))
                .font(.title3.weight(.semibold))
            Text(L("正面画像と横向き画像を比較した事前確認です。確率は画像の色・シルエット・顔推定に基づく目安で、人物の同一性を断定するものではありません。"))
                .font(.callout)
                .foregroundStyle(.secondary)

            if let assessment {
                Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 8) {
                    GridRow {
                        Text(L("同一人物らしさ"))
                        Text(percent(assessment.sameCharacterConfidence))
                    }
                    GridRow {
                        Text(L("顔の読み取り信頼度"))
                        Text(percent(assessment.faceReadabilityConfidence))
                    }
                }
                .font(.callout)

                if assessment.warnings.isEmpty {
                    Label(L("現時点で大きな警告はありません。"), systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(assessment.warnings.enumerated()), id: \.offset) { _, warning in
                            Label(L(warning.message), systemImage: "exclamationmark.triangle.fill")
                                .foregroundStyle(.orange)
                        }
                    }
                }
            } else {
                Text(L("評価結果を取得できませんでした。"))
                    .foregroundStyle(.secondary)
            }

            Text(L("横向き参照: \(sideFileName)"))
                .font(.caption)
                .foregroundStyle(.secondary)
            Picker(L("横向きの方向"), selection: $sideDirection) {
                Text(L("Right")).tag(QualitySideDirection.right)
                Text(L("Left")).tag(QualitySideDirection.left)
            }
            HStack {
                Spacer()
                Button(L("Review side alignment"), action: useQuality)
                    .buttonStyle(.borderedProminent)
                Button(L("Close"), action: dismiss)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
        .frame(width: 500)
    }

    private func percent(_ value: Float) -> String {
        "\(Int((min(max(value, 0), 1) * 100).rounded()))%"
    }
}

enum ArilsPreviewMode: Hashable {
    case standard
    case quality2D
    case quality3D

    var isQuality: Bool {
        self == .quality2D || self == .quality3D
    }

    /// Selects how the head turns. The built Quality pair is told as well: its
    /// setting drives the preview and is what gets saved with the character.
    static func choose(_ mode: ArilsPreviewMode, current: inout ArilsPreviewMode, engine: QualityCharacterEngine?) {
        current = mode
        if mode.isQuality {
            engine?.hybrid3DEnabled = mode == .quality3D
        }
    }
}
