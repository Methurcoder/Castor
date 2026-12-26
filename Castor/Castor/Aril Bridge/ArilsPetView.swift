import Arils
import Combine
import SwiftUI
import CastorCore

/// Renders a saved Arils avatar as the floating pet and keeps the engine fed
/// with the conversation state.
///
/// The Arils engine runs its own display loop (Metal view), so this sits
/// *outside* `PetFloatingView`'s `TimelineView` — the `CherryConnection`
/// motion path is not involved. The engine's built-in behaviors (idle motion,
/// hover gaze, head-pat strokes) work as-is; this view only bridges what the
/// engine cannot know:
/// - `voice.isSpeaking` / `speechPlaybackEnergy` → lip sync (30 Hz is plenty;
///   the engine's analyzer treats levels older than 0.3 s as silence);
/// - taps (the Metal view consumes mouse events, so tap-to-talk is forwarded
///   through `CharacterEngine.onTap`).
struct ArilsPetView: View {
    let archiveData: Data
    let voice: PetVoiceConversation
    let trilobite: TrilobiteEngine?
    let isWindowVisible: Bool
    let expression: CharacterEngine.Expression
    let onTap: () -> Void

    @State private var engine: CharacterEngine?
    @State private var loadFailed = false
    @AppStorage(WideHeadRangeSettingsStore.enabledKey)
    private var isWideHeadRangeEnabled = WideHeadRangeSettingsStore.defaultEnabled
    @AppStorage(NaturalFaceMotionSettingsStore.enabledKey)
    private var isNaturalFaceMotionEnabled = NaturalFaceMotionSettingsStore.defaultEnabled
    @AppStorage(DragPinchSettingsStore.enabledKey)
    private var isDragPinchEnabled = DragPinchSettingsStore.defaultEnabled
    private let voiceSync = Timer.publish(every: 1.0 / 30.0, on: .main, in: .common).autoconnect()

    var body: some View {
        ZStack {
            if let engine {
                // Tie the Metal view to this engine instance so rebuilding
                // the engine after a settings toggle creates a new view.
                AvatarView(engine: engine)
                    .id(ObjectIdentifier(engine))
            } else if loadFailed {
                Image(systemName: "exclamationmark.triangle")
                    .font(.system(size: 24))
                    .foregroundStyle(.white.opacity(0.6))
                    .help("Arils avatar could not be loaded; re-save the character from Image Rigging.")
            } else {
                Color.clear
            }
        }
        .onAppear {
            guard engine == nil, !loadFailed else { return }
            loadEngine()
        }
        .onChange(of: isWideHeadRangeEnabled) {
            // The range is fixed per engine; rebuild with the new setting.
            engine = nil
            loadEngine()
        }
        .onChange(of: isNaturalFaceMotionEnabled) {
            engine = nil
            loadEngine()
        }
        .background {
            if isWindowVisible {
                Color.clear
                    .onReceive(voiceSync) { _ in
                        synchronizeEngine()
                    }
            }
        }
    }

    private func loadEngine() {
        loadFailed = false
        do {
            let loaded = try CharacterEngine(
                archiveData: archiveData,
                configuration: CharacterEngine.Configuration(
                    extendedHeadRange: isWideHeadRangeEnabled,
                    followingHair: isNaturalFaceMotionEnabled
                )
            )
            loaded.onTap = onTap
            loaded.pinchesOnDrag = DragPinchSettingsStore.effective(isDragPinchEnabled)
            engine = loaded
        } catch {
            engine = nil
            loadFailed = true
        }
    }

    private func synchronizeEngine() {
        guard let engine else { return }
        engine.expression = expression
        engine.pinchesOnDrag = DragPinchSettingsStore.effective(isDragPinchEnabled)
        engine.isSpeaking = voice.isSpeaking
        if voice.isSpeaking, let level = voice.speechPlaybackEnergy {
            engine.pushSpeechLevel(Float(level))
        }
        engine.energy = voice.isActive ? 0.72 : 0.5
        if let trilobite {
            TrilobiteArilsFaceBridge.apply(trilobite.snapshot, to: engine)
        } else {
            engine.externalGazeTarget = nil
            engine.faceTrackingInput = nil
        }
    }
}

/// Wider head movement (beta): the head turns and tilts about twice as far
/// toward what the pet looks at, and the body follows. Edges the image does
/// not contain can show at the extremes.
/// Dragging the pet pinches the cloth under the pointer; Shift-drag moves
/// the window. Off, a drag moves the window and a stroke on the head pets
/// it, as in 1.1.0.
enum DragPinchSettingsStore {
    static let enabledKey = "Castor.Pet.DragPinch.v1"
    static let defaultEnabled = false
    /// Not offered yet: where a click takes hold is not reliable enough.
    /// Settings hides the switch and a stored "on" is ignored, so pinching
    /// stays off for everyone until this is turned back on.
    static let isOffered = false

    static func effective(_ stored: Bool) -> Bool { isOffered && stored }

    static var isEnabled: Bool {
        effective(UserDefaults.standard.object(forKey: enabledKey) as? Bool ?? defaultEnabled)
    }
}

enum WideHeadRangeSettingsStore {
    static let enabledKey = "Pomegranate.Pet.WideHeadRange.v1"
    static let defaultEnabled = false

    static var isEnabled: Bool {
        UserDefaults.standard.object(forKey: enabledKey) as? Bool ?? defaultEnabled
    }
}

/// More natural face motion: hair beside the head, the neck and the shoulders
/// follow the head. Applied as an Arils pet loads, so pets made earlier get it
/// too. On unless turned off in Settings; the key is new with the default
/// change, so a "Not now" given to the earlier beta offer does not carry over.
enum NaturalFaceMotionSettingsStore {
    static let enabledKey = "Castor.Pet.NaturalFaceMotion.v2"
    static let defaultEnabled = true

    static var isEnabled: Bool {
        UserDefaults.standard.object(forKey: enabledKey) as? Bool ?? defaultEnabled
    }
}
