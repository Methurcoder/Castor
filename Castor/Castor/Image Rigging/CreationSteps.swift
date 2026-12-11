import Foundation
import SwiftUI
import CastorCore

/// The numbered steps of creating a character from an illustration.
/// Only the panel of the current step is shown, so people never face a row
/// of disabled buttons and always know what to do next.
enum CreationStep: Int, CaseIterable, Identifiable {
    case image
    case face
    case build
    case side

    var id: Int { rawValue }

    func title(japanese: Bool) -> String {
        switch self {
        case .image: japanese ? "画像" : "Image"
        case .face: japanese ? "顔の確認" : "Face"
        case .build: japanese ? "作成" : "Create"
        case .side: japanese ? "横向き" : "Side view"
        }
    }

    var isOptional: Bool { self == .side }
}

struct CreationStepBar: View {
    let palette: CastorPalette
    let japanese: Bool
    let current: CreationStep
    let isDone: (CreationStep) -> Bool
    let isReachable: (CreationStep) -> Bool
    let select: (CreationStep) -> Void

    var body: some View {
        HStack(spacing: 4) {
            ForEach(CreationStep.allCases) { step in
                if step != .image {
                    Rectangle()
                        .fill(palette.secondaryText.opacity(0.35))
                        .frame(width: 14, height: 1)
                }
                stepButton(step)
            }
        }
        .padding(5)
        .castorGlassSurface(palette: palette, cornerRadius: 22)
    }

    private func stepButton(_ step: CreationStep) -> some View {
        let isCurrent = step == current
        let done = isDone(step) && !isCurrent
        return Button {
            select(step)
        } label: {
            HStack(spacing: 7) {
                ZStack {
                    Circle()
                        .strokeBorder(lineWidth: 1.5)
                        .opacity(done ? 0 : 1)
                    if done {
                        Circle().fill(palette.primaryText)
                        Image(systemName: "checkmark")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(palette.background.first ?? .black)
                    } else {
                        Text("\(step.rawValue + 1)")
                            .font(.system(size: 11, weight: .bold))
                    }
                }
                .frame(width: 20, height: 20)
                Text(step.title(japanese: japanese))
                    .fontWeight(isCurrent ? .semibold : .regular)
                if step.isOptional {
                    Text(japanese ? "任意" : "optional")
                        .font(.caption2)
                        .opacity(0.75)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 7)
            .foregroundStyle(isCurrent ? Color.white : (done ? palette.primaryText : palette.secondaryText))
            .background {
                if isCurrent {
                    Capsule().fill(palette.accent)
                }
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .disabled(!isReachable(step))
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }
}

// MARK: - Hidden-region repair choice

/// How the parts hidden behind the head, eyes and mouth are filled in when
/// the character is built. See-through runs in an optional localhost helper;
/// when it is missing or fails, Arils falls back to its standard repair.
enum HiddenRegionRepair: String, CaseIterable, Identifiable {
    case standard
    case seeThrough

    var id: String { rawValue }
}

enum HiddenRegionRepairSettingsStore {
    static let key = "Castor.Arils.HiddenRegionRepair.v1"
    static let defaultValue: HiddenRegionRepair = .standard

    static var current: HiddenRegionRepair {
        get {
            UserDefaults.standard.string(forKey: key).flatMap(HiddenRegionRepair.init(rawValue:)) ?? defaultValue
        }
        set {
            UserDefaults.standard.set(newValue.rawValue, forKey: key)
        }
    }
}

/// The lightweight See-through build needs about 4 GB of GPU memory and
/// about 4 GB of RAM. On Apple Silicon both come from the same unified memory.
enum SeeThroughRequirements {
    static let minimumMemoryGB = 8

    static var memoryGB: Int {
        Int((Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824).rounded())
    }

    static var isAppleSilicon: Bool {
        #if arch(arm64)
        true
        #else
        false
        #endif
    }

    static var meetsRequirements: Bool {
        isAppleSilicon && memoryGB >= minimumMemoryGB
    }
}

/// See-through helper uses the same loopback contract as the LaMa helper
/// (image + mask in, same-size image out) on its own port.
enum SeeThroughInpainting {
    static let endpoint = URL(string: "http://127.0.0.1:8124/v1/inpaint")!

    static func makeClient() -> LaMaInpaintingClient {
        // One decomposition takes about 2.5–4 minutes on an 8 GB Mac.
        LaMaInpaintingClient(endpoint: endpoint, timeout: 600)
    }
}

// MARK: - Build time estimate

/// Remembers how long builds took so the remaining-time hint gets closer to
/// this Mac's real speed after the first build.
enum CreationTimeEstimate {
    enum Kind: String {
        case standard
        case seeThrough
        case quality
    }

    private static func key(_ kind: Kind) -> String { "Castor.Creation.BuildSeconds.\(kind.rawValue).v1" }

    static func seconds(for kind: Kind) -> TimeInterval {
        let stored = UserDefaults.standard.double(forKey: key(kind))
        if stored > 0 { return stored }
        switch kind {
        case .standard: return 20
        // The 3D component splits the picture into parts in a few seconds.
        case .seeThrough: return 30
        case .quality: return 40
        }
    }

    static func record(_ seconds: TimeInterval, for kind: Kind) {
        guard seconds.isFinite, seconds > 0 else { return }
        let previous = UserDefaults.standard.double(forKey: key(kind))
        let blended = previous > 0 ? previous * 0.5 + seconds * 0.5 : seconds
        UserDefaults.standard.set(blended, forKey: key(kind))
    }

    static func remainingText(elapsed: TimeInterval, estimate: TimeInterval, japanese: Bool) -> String {
        let remaining = estimate - elapsed
        if remaining <= 5 {
            return japanese ? "もうすぐできあがり" : "Almost ready"
        }
        if remaining >= 90 {
            let minutes = Int((remaining / 60).rounded())
            return japanese ? "残り 約\(minutes)分" : "About \(minutes) min left"
        }
        let seconds = max(10, Int((remaining / 10).rounded()) * 10)
        return japanese ? "残り 約\(seconds)秒" : "About \(seconds) s left"
    }
}

// MARK: - Cup noodle progress

/// Build progress drawn as instant noodles: hot water is poured, steam rises
/// while the remaining time counts down, and the noodles are slurped when the
/// character is ready. Drawn in the text colour only (black and white).
struct CupNoodleProgressView: View {
    let palette: CastorPalette
    let japanese: Bool
    let startedAt: Date
    let estimate: TimeInterval
    let finishedAt: Date?
    let detail: String
    let cancel: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let slurpDuration: TimeInterval = 1.8

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0, paused: reduceMotion)) { context in
            let now = context.date
            let elapsed = max(0, now.timeIntervalSince(startedAt))
            VStack(spacing: 14) {
                Canvas { graphics, size in
                    draw(in: &graphics, size: size, now: now, elapsed: elapsed)
                }
                .frame(width: 220, height: 224)
                .accessibilityHidden(true)

                VStack(spacing: 4) {
                    Text(headline(elapsed: elapsed))
                        .font(.title3.weight(.semibold))
                        .monospacedDigit()
                    Text(finishedAt == nil ? detail : (japanese ? "キャラクターを表示します。" : "Showing your character."))
                        .font(.callout)
                        .foregroundStyle(palette.secondaryText)
                        .multilineTextAlignment(.center)
                }
                .foregroundStyle(palette.primaryText)

                if finishedAt == nil, let cancel {
                    Button(japanese ? "取り消す" : "Cancel", action: cancel)
                        .buttonStyle(.bordered)
                }
            }
            .padding(24)
            .accessibilityElement(children: .combine)
        }
    }

    private func headline(elapsed: TimeInterval) -> String {
        if finishedAt != nil {
            return japanese ? "できあがり！" : "Ready!"
        }
        if elapsed < pourDuration {
            return japanese ? "お湯を注いでいます…" : "Pouring hot water…"
        }
        return CreationTimeEstimate.remainingText(elapsed: elapsed, estimate: estimate, japanese: japanese)
    }

    private var pourDuration: TimeInterval { min(3.5, max(1.2, estimate * 0.15)) }

    private func draw(in g: inout GraphicsContext, size: CGSize, now: Date, elapsed: TimeInterval) {
        let ink = palette.primaryText
        let faint = palette.primaryText.opacity(0.35)
        let t = reduceMotion ? 0 : now.timeIntervalSinceReferenceDate
        let line = StrokeStyle(lineWidth: 2.4, lineCap: .round, lineJoin: .round)

        // Cup: a tapered body with a band and a rim.
        let cx = size.width / 2
        let rimY = size.height * 0.52
        let bottomY = size.height * 0.94
        let topHalf: CGFloat = 52
        let bottomHalf: CGFloat = 38
        var body = Path()
        body.move(to: CGPoint(x: cx - topHalf, y: rimY))
        body.addLine(to: CGPoint(x: cx - bottomHalf, y: bottomY))
        body.addQuadCurve(to: CGPoint(x: cx + bottomHalf, y: bottomY), control: CGPoint(x: cx, y: bottomY + 6))
        body.addLine(to: CGPoint(x: cx + topHalf, y: rimY))
        g.stroke(body, with: .color(ink), style: line)

        let bandTop = rimY + (bottomY - rimY) * 0.32
        let bandBottom = rimY + (bottomY - rimY) * 0.52
        func halfWidth(at y: CGFloat) -> CGFloat {
            topHalf + (bottomHalf - topHalf) * (y - rimY) / (bottomY - rimY)
        }
        var band = Path()
        band.move(to: CGPoint(x: cx - halfWidth(at: bandTop), y: bandTop))
        band.addLine(to: CGPoint(x: cx + halfWidth(at: bandTop), y: bandTop))
        band.addLine(to: CGPoint(x: cx + halfWidth(at: bandBottom), y: bandBottom))
        band.addLine(to: CGPoint(x: cx - halfWidth(at: bandBottom), y: bandBottom))
        band.closeSubpath()
        g.fill(band, with: .color(faint))

        let rim = Path(ellipseIn: CGRect(x: cx - topHalf, y: rimY - 7, width: topHalf * 2, height: 14))

        if let finishedAt {
            drawSlurp(in: &g, cx: cx, rimY: rimY, rim: rim, since: now.timeIntervalSince(finishedAt), t: t, ink: ink, line: line)
            return
        }

        if elapsed < pourDuration {
            // Open cup, kettle spout pouring a wavy stream.
            g.stroke(rim, with: .color(ink), style: line)
            let fill = CGFloat(min(1, elapsed / pourDuration))
            let level = Path(ellipseIn: CGRect(x: cx - topHalf * 0.86, y: rimY - 4 + (1 - fill) * 6, width: topHalf * 1.72, height: 8))
            g.fill(level, with: .color(faint))

            // Kettle: body, lid knob, handle and a spout ending at the stream.
            let spout = CGPoint(x: cx - 30, y: rimY - 56)
            let kettleCenter = CGPoint(x: spout.x - 50, y: spout.y - 14)
            let kettleBody = Path(roundedRect: CGRect(x: kettleCenter.x - 26, y: kettleCenter.y - 18, width: 52, height: 38),
                                  cornerRadius: 14)
            g.stroke(kettleBody, with: .color(ink), style: line)
            var lid = Path()
            lid.move(to: CGPoint(x: kettleCenter.x - 14, y: kettleCenter.y - 18))
            lid.addQuadCurve(to: CGPoint(x: kettleCenter.x + 14, y: kettleCenter.y - 18),
                             control: CGPoint(x: kettleCenter.x, y: kettleCenter.y - 28))
            g.stroke(lid, with: .color(ink), style: line)
            g.fill(Path(ellipseIn: CGRect(x: kettleCenter.x - 3, y: kettleCenter.y - 29, width: 6, height: 6)), with: .color(ink))
            var handle = Path()
            handle.move(to: CGPoint(x: kettleCenter.x - 24, y: kettleCenter.y - 8))
            handle.addQuadCurve(to: CGPoint(x: kettleCenter.x - 22, y: kettleCenter.y + 14),
                                control: CGPoint(x: kettleCenter.x - 42, y: kettleCenter.y + 2))
            g.stroke(handle, with: .color(ink), style: line)
            var spoutPath = Path()
            spoutPath.move(to: CGPoint(x: kettleCenter.x + 24, y: kettleCenter.y + 10))
            spoutPath.addQuadCurve(to: spout, control: CGPoint(x: spout.x - 10, y: kettleCenter.y + 12))
            g.stroke(spoutPath, with: .color(ink), style: line)

            var stream = Path()
            let endY = rimY - 2
            stream.move(to: spout)
            let steps = 14
            for i in 1...steps {
                let p = CGFloat(i) / CGFloat(steps)
                let y = spout.y + (endY - spout.y) * p
                let x = spout.x + 22 * p * p + 2.2 * sin(p * 9 - t * 12)
                stream.addLine(to: CGPoint(x: x, y: y))
            }
            g.stroke(stream, with: .color(ink.opacity(0.7)), style: StrokeStyle(lineWidth: 3, lineCap: .round, dash: [6, 5], dashPhase: CGFloat(-t * 40)))
            return
        }

        // Lid on, chopsticks resting on top, steam rising while it cooks.
        g.fill(rim, with: .color(palette.background.first ?? .black))
        g.stroke(rim, with: .color(ink), style: line)
        var flap = Path()
        flap.move(to: CGPoint(x: cx + topHalf * 0.55, y: rimY - 5))
        flap.addQuadCurve(to: CGPoint(x: cx + topHalf + 8, y: rimY - 16), control: CGPoint(x: cx + topHalf * 0.9, y: rimY - 14))
        g.stroke(flap, with: .color(ink), style: line)

        var chopsticks = Path()
        chopsticks.move(to: CGPoint(x: cx - topHalf - 10, y: rimY - 12))
        chopsticks.addLine(to: CGPoint(x: cx + topHalf - 6, y: rimY - 1))
        chopsticks.move(to: CGPoint(x: cx - topHalf - 10, y: rimY - 4))
        chopsticks.addLine(to: CGPoint(x: cx + topHalf - 6, y: rimY + 3))
        g.stroke(chopsticks, with: .color(ink), style: line)

        for i in 0..<3 {
            let phase = (t * 0.55 + Double(i) / 3).truncatingRemainder(dividingBy: 1)
            let x0 = cx - 24 + CGFloat(i) * 24
            let y0 = rimY - 16 - CGFloat(phase) * 60
            var wisp = Path()
            wisp.move(to: CGPoint(x: x0, y: y0))
            for k in 1...8 {
                let p = CGFloat(k) / 8
                wisp.addLine(to: CGPoint(x: x0 + 6 * sin(p * .pi * 2 + CGFloat(t) * 2 + CGFloat(i)), y: y0 - p * 34))
            }
            let opacity = sin(Double(phase) * .pi) * 0.8
            g.stroke(wisp, with: .color(ink.opacity(opacity)), style: StrokeStyle(lineWidth: 2.2, lineCap: .round))
        }

        // Thin timer ring under the cup.
        let progress = min(1, max(0, (elapsed - pourDuration) / max(1, estimate - pourDuration)))
        var track = Path()
        track.move(to: CGPoint(x: cx - 60, y: size.height - 2))
        track.addLine(to: CGPoint(x: cx + 60, y: size.height - 2))
        g.stroke(track, with: .color(faint), style: StrokeStyle(lineWidth: 3, lineCap: .round))
        var done = Path()
        done.move(to: CGPoint(x: cx - 60, y: size.height - 2))
        done.addLine(to: CGPoint(x: cx - 60 + 120 * CGFloat(progress), y: size.height - 2))
        g.stroke(done, with: .color(ink), style: StrokeStyle(lineWidth: 3, lineCap: .round))
    }

    private func drawSlurp(
        in g: inout GraphicsContext, cx: CGFloat, rimY: CGFloat, rim: Path,
        since: TimeInterval, t: TimeInterval, ink: Color, line: StrokeStyle
    ) {
        g.stroke(rim, with: .color(ink), style: line)
        // Chopsticks lift the noodles and bob as they are slurped.
        let bob = reduceMotion ? 0 : CGFloat(sin(since * 14)) * 4
        let lift = CGFloat(min(1, since / 0.4)) * 54 + bob
        let tip = CGPoint(x: cx + 6, y: rimY - lift)
        var chopsticks = Path()
        chopsticks.move(to: CGPoint(x: tip.x + 46, y: tip.y - 40))
        chopsticks.addLine(to: CGPoint(x: tip.x - 4, y: tip.y))
        chopsticks.move(to: CGPoint(x: tip.x + 54, y: tip.y - 32))
        chopsticks.addLine(to: CGPoint(x: tip.x + 4, y: tip.y + 2))
        g.stroke(chopsticks, with: .color(ink), style: line)

        for i in 0..<4 {
            let x = tip.x - 8 + CGFloat(i) * 5
            var noodle = Path()
            noodle.move(to: CGPoint(x: x, y: tip.y + 2))
            let length = rimY - tip.y
            for k in 1...12 {
                let p = CGFloat(k) / 12
                noodle.addLine(to: CGPoint(x: x + 3 * sin(p * 14 + CGFloat(i) + CGFloat(t) * 6), y: tip.y + 2 + length * p))
            }
            g.stroke(noodle, with: .color(ink), style: StrokeStyle(lineWidth: 1.8, lineCap: .round))
        }

        if since > 0.35 {
            let text = Text(japanese ? "ずるずる" : "slurp")
                .font(.system(size: 15, weight: .bold))
                .foregroundColor(ink)
            g.draw(text, at: CGPoint(x: cx - 58, y: rimY - 52 - bob))
        }
    }
}

enum SeeThroughHelperStatus: Equatable {
    case unknown
    case checking
    case ready
    case unavailable
}
