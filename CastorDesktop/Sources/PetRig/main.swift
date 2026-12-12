// Developer verification tool; end users use the native creation UI.
import ArilsPlayer
import Foundation
import PetRuntime

var args = CommandLine.arguments
// --see-through: fill the hidden areas from the optional 3D component's parts.
let repair: LayeredRigging.HiddenRepair = args.contains("--see-through") ? .seeThrough : .standard
args.removeAll { $0 == "--see-through" }
func markers(_ file: String?, prepared: PreparedPortableRig) throws -> PortableFaceLayout {
    if let file { return try JSONDecoder().decode(PortableFaceLayout.self, from: Data(contentsOf: URL(fileURLWithPath: file))) }
    return LayeredRigging.markers(prepared.face.layout)
}
// --frames ARCHIVE.arils OUTDIR [YAW]: the character turned to its yaw limits (or ±YAW degrees past them,
// for checks), halfway, and its pitch limits (0.png … 6.png).
if args.count >= 4 && args[1] == "--frames" {
    do {
        let archive = try AvatarArchive(data: Data(contentsOf: URL(fileURLWithPath: args[2])))
        let directory = URL(fileURLWithPath: args[3])
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let player = PetPlayer(archive: archive)
        let width = archive.rig.imageWidth, height = archive.rig.imageHeight
        // At the limits the player allows this character, and halfway.
        var limits = archive.rig.validatedPoseLimits
        if args.count >= 5, let yaw = Float(args[4]), yaw > 0 {
            limits.minimumYawDegrees = -yaw
            limits.maximumYawDegrees = yaw
        }
        let poses: [(Float, Float)] = [(limits.minimumYawDegrees, 0), (limits.minimumYawDegrees / 2, 0), (0, 0),
                                       (limits.maximumYawDegrees / 2, 0), (limits.maximumYawDegrees, 0),
                                       (0, limits.maximumPitchDegrees), (0, limits.minimumPitchDegrees)]
        for (index, (yaw, pitch)) in poses.enumerated() {
            player.parameterOverrides = [.angleX: yaw, .angleY: pitch, .angleZ: 0, .bodyAngleX: 0, .bodyAngleZ: 0,
                                         .eyeLeftOpen: 1, .eyeRightOpen: 1, .eyeBallX: 0, .eyeBallY: 0, .mouthOpen: 0]
            var canvas = PetCanvas(width: width, height: height)
            player.render(into: &canvas, time: 0)
            var rgba = [UInt8](repeating: 0, count: width * height * 4)
            for i in 0..<(width * height) {
                let a = Int(canvas.bgra[i * 4 + 3])
                for (to, from) in [(0, 2), (1, 1), (2, 0)] {
                    rgba[i * 4 + to] = a == 0 ? 0 : UInt8(min(255, (Int(canvas.bgra[i * 4 + from]) * 255 + a / 2) / a))
                }
                rgba[i * 4 + 3] = UInt8(a)
            }
            try PortableRigImage(width: width, height: height, rgba: rgba).pngData()
                .write(to: directory.appendingPathComponent("\(index).png"))
        }
        print("parts: " + archive.rig.parts.sorted { $0.zOrder < $1.zOrder }.map(\.id).joined(separator: " "))
        print("pose limits: \(limits)")
        exit(0)
    } catch { print("error: \(error.localizedDescription)"); exit(1) }
}
do {
    let source: PortableRigImage, asset: PetAsset, output: URL
    if args.count >= 7 && args[1] == "--quality" {
        source = try PortableRigImage(png: Data(contentsOf: URL(fileURLWithPath: args[2])))
        let sideImage = try PortableRigImage(png: Data(contentsOf: URL(fileURLWithPath: args[3])))
        let front = try await LayeredRigging.prepare(source), side = try await LayeredRigging.prepare(sideImage)
        let quality = try await LayeredRigging.buildQuality(front: front, side: side,
            frontMarkers: markers(args[5], prepared: front), sideMarkers: markers(args[6], prepared: side),
            direction: args.contains("--left") ? .left : .right, sideFileName: URL(fileURLWithPath: args[3]).lastPathComponent)
        asset = .quality(quality); output = URL(fileURLWithPath: args[4])
    } else if args.count >= 3 && args[1] != "--quality" {
        source = try PortableRigImage(png: Data(contentsOf: URL(fileURLWithPath: args[1])))
        let prepared = try await LayeredRigging.prepare(source)
        if repair == .seeThrough, !PortablePartRepair.isAvailable { print("The 3D component is not installed; using the standard repair.") }
        asset = .standard(try LayeredRigging.build(prepared, markers: markers(args.count > 3 ? args[3] : nil, prepared: prepared),
                                                   repair: repair))
        output = URL(fileURLWithPath: args[2])
        for warning in prepared.warnings { print(warning) }
    } else {
        print("usage: pet-rig INPUT.png OUTPUT.arils|OUTPUT.json [MARKERS.json] [--see-through]\n       pet-rig --quality FRONT.png SIDE.png OUTPUT FRONT_MARKERS.json SIDE_MARKERS.json [--left]\n       pet-rig --frames ARCHIVE.arils OUTDIR [YAW]")
        exit(1)
    }
    let data: Data
    switch output.pathExtension.lowercased() {
    case "arils": data = try asset.data()
    case "json": data = try LayeredRigging.savedPetData(source: source, asset: asset)
    default: throw PortableRigImage.ImageError.invalidImage
    }
    try data.write(to: output, options: .withoutOverwriting)
    print("Created \(source.width) × \(source.height), \(data.count) bytes. Developer output; validate markers/appearance before use.")
} catch { print("error: \(error.localizedDescription)"); exit(1) }
