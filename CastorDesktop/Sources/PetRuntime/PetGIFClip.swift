import ArilsCore
import ArilsPlayer
import Foundation

public struct PetGIFClipOptions: Sendable {
    public enum Motion: String, Sendable { case idle, lookAround }
    public var motion: Motion = .idle
    public var duration: Int = 4
    public var background: [UInt8] = [255, 255, 255] // RGB
    public init() {}
}
public struct PetGIFClipResult: Sendable {
    public let data: Data
    public let dimension: Int
    public let fps: Int
    public let frames: [PetCanvas] // composited preview; no live UI/camera/screen capture
}
public enum PetGIFClip {
    public enum ExportError: LocalizedError {
        case invalidBackground, tooLarge
        public var errorDescription: String? {
            switch self {
            case .invalidBackground: "背景色を確認してください。"
            case .tooLarge: "GIFを5MB以下にできませんでした。長さを短くしてお試しください。"
            }
        }
    }
    public static func make(asset: PetAsset, options: PetGIFClipOptions, maximumBytes: Int = 5_000_000) async throws -> PetGIFClipResult {
        try await make(asset: asset, options: options, maximumBytes: maximumBytes, firstBackend: .automatic,
                       debugFailFirstRustAppend: false)
    }

    /// `firstBackend` is `.automatic` for callers; tests pass `.rust` to check
    /// the error-to-Swift retry even while the gif module is still off by default.
    static func make(asset: PetAsset, options: PetGIFClipOptions, maximumBytes: Int = 5_000_000,
                     firstBackend: CoreBackend, debugFailFirstRustAppend: Bool = false) async throws -> PetGIFClipResult {
        do {
            return try await encode(asset: asset, options: options, maximumBytes: maximumBytes, backend: firstBackend,
                                    debugFailFirstRustAppend: debugFailFirstRustAppend)
        } catch GIFStream.StreamError.backendFailure {
            // A Rust error (a caught panic is reported as one) poisons that
            // writer; re-encode the clip with the Swift writer and keep going.
            return try await encode(asset: asset, options: options, maximumBytes: maximumBytes, backend: .swift,
                                    debugFailFirstRustAppend: false)
        }
    }

    private static func encode(asset: PetAsset, options: PetGIFClipOptions, maximumBytes: Int,
                               backend: CoreBackend, debugFailFirstRustAppend: Bool) async throws -> PetGIFClipResult {
        guard options.background.count == 3 else { throw ExportError.invalidBackground }
        let duration = min(max(options.duration, 3), 5)
        for (dimension, fps) in [(384, 20), (320, 20), (256, 10)] {
            try Task.checkCancellation()
            let player = PetPlayback(asset: asset)
            player.automaticTurn = false
            // GIF uses a centered square composition on both platforms.
            let size = CGSize(width: player.front.rig.imageWidth, height: player.front.rig.imageHeight)
            player.front.imageFrame = QualityRegistrationLayout.aspectFitRect(imageSize: size,
                in: CGRect(x: 0, y: 0, width: dimension, height: dimension))
            var writer = try GIFStream(width: dimension, height: dimension, backend: backend), preview: [PetCanvas] = []
            #if DEBUG && CASTOR_RUST_CORE
            if debugFailFirstRustAppend { writer.debugFailNextRustAppend() }
            #else
            _ = debugFailFirstRustAppend
            #endif
            var canvas = PetCanvas(width: dimension, height: dimension)
            for frame in 0..<(duration * fps) {
                try Task.checkCancellation()
                let time = Double(frame) / Double(fps)
                if options.motion == .lookAround {
                    let x = Float(sin(time / Double(duration) * 2 * .pi)) * 0.8
                    player.viewTurn = x
                    let rect = player.front.rig.firstPart(ofKind: .head)?.rect ?? CGRect(origin: .zero, size: size)
                    let cx = Float(rect.midX), cy = Float(rect.midY)
                    let imageX = cx + x * (x < 0 ? cx : Float(size.width) - cx)
                    let (scale, offset) = player.front.placement(canvasWidth: dimension, canvasHeight: dimension)
                    player.pointerMoved(to: SIMD2(imageX, cy) * scale + offset,
                                        canvasWidth: dimension, canvasHeight: dimension, time: time)
                }
                player.render(into: &canvas, time: time)
                for i in stride(from: 0, to: canvas.bgra.count, by: 4) {
                    let remain = 255 - Int(canvas.bgra[i + 3])
                    for c in 0..<3 {
                        canvas.bgra[i + c] = UInt8(min(255, Int(canvas.bgra[i + c]) + (Int(options.background[2 - c]) * remain + 127) / 255))
                    }
                    canvas.bgra[i + 3] = 255
                }
                preview.append(try writer.append(canvas, delay: 100 / fps))
                if writer.byteCount + 1 > maximumBytes { break }
                await Task.yield()
            }
            if preview.count == duration * fps, writer.byteCount + 1 <= maximumBytes {
                return PetGIFClipResult(data: try writer.finish(), dimension: dimension, fps: fps, frames: preview)
            }
        }
        throw ExportError.tooLarge
    }
    public static func sharingURL() -> URL {
        var components = URLComponents(string: "https://x.com/intent/tweet")!
        components.queryItems = [URLQueryItem(name: "text", value: "Castorで作ったキャラクターです。 #Castor"),
                                URLQueryItem(name: "url", value: "https://github.com/Methurcoder/Castor")]
        return components.url!
    }
}
