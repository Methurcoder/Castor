import ArilsCore
import Foundation
import Testing
@testable import ArilsPartInference

private let modelPartsBase = """
{
  "format": 1, "name": "parts", "version": "1.0",
  "canvasLongSide": 1024, "canvasMultiple": 64,
  "body": {"model":"PartsBody.mlmodelc","onnx":"PartsBody.onnx","input":"image","output":"masks","height":256,"width":256,"tags":["head","face"],"cropThreshold":0.5},
  "head": {"model":"PartsHead.mlmodelc","onnx":"PartsHead.onnx","input":"image","output":"masks","height":256,"width":256,"tags":["hair"]},
  "refiner": {"model":"PartsRefiner.mlmodelc","onnx":"PartsRefiner.onnx","input":"image","output":"masks","tile":64,"overlap":8,"factor":1.5,"cull":0.1},
  "drawOrder": ["head","face","hair"]
}
"""

private let modelDepthBase = """
{
  "format": 1, "name": "depth", "version": "1.0", "precision": "float32",
  "model": "PartsDepth.mlmodelc", "onnx": "PartsDepth.onnx",
  "input": "image", "output": "depth", "height": 256, "width": 256,
  "inputTags": ["head","face","hair"], "depthTags": ["face","hair"],
  "fixed": {"face": 0.5, "hair": 0.25}
}
"""

private func modelTemp(_ label: String) throws -> URL {
    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("castor-phase5-b6-\(label)-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
}

private func modelFailure<T>(_ result: Result<T, Error>) -> Error? {
    if case .failure(let error) = result { return error }
    return nil
}

private func modelErrorName(_ error: Error) -> String {
    if let description = error as? PartModelDescription.DescriptionError {
        return "description:\(description.description)"
    }
    if error is DecodingError { return "decoding" }
    let ns = error as NSError
    return "\(ns.domain):\(ns.code)"
}

private func writeParts(_ json: String, in directory: URL) throws {
    try Data(json.utf8).write(to: directory.appendingPathComponent("parts.json"))
}

private func writeDepth(_ json: String, in directory: URL) throws {
    try Data(json.utf8).write(to: directory.appendingPathComponent("depth.json"))
}

private func touchModelFiles(in directory: URL, names: [String]) throws {
    for name in names {
        let url = directory.appendingPathComponent(name)
        if name.hasSuffix(".mlmodelc") {
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try Data("model".utf8).write(to: url.appendingPathComponent("model.mil"))
        } else {
            try Data("model".utf8).write(to: url)
        }
    }
}

@Test func phase5ModelFilesPartsAndDepthValidateAlikeOnBothBackends() throws {
    let base = try modelTemp("valid")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Parts")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try writeParts(modelPartsBase, in: directory)
    try writeDepth(modelDepthBase, in: directory)
    let swiftParts = try PartModelFiles(directory: directory, backend: .swift)
    let rustParts = try PartModelFiles(directory: directory, backend: .rust)
    #expect(swiftParts.description == rustParts.description)
    #expect(swiftParts.directory == rustParts.directory)
    let swiftDepth = try PartDepthFiles(directory: directory, backend: .swift)
    let rustDepth = try PartDepthFiles(directory: directory, backend: .rust)
    #expect(swiftDepth.description == rustDepth.description)

    // Optional-absent and unknown-key shapes are accepted by both.
    for variant in [
        modelPartsBase.replacingOccurrences(of: "\"onnx\":\"PartsHead.onnx\",", with: ""),
        modelPartsBase.replacingOccurrences(of: "\"format\": 1,", with: "\"format\": 1, \"extra\": [1,2],"),
        modelPartsBase.replacingOccurrences(of: "\"cropThreshold\":0.5", with: "\"cropThreshold\":null"),
    ] {
        try writeParts(variant, in: directory)
        let swift = try PartModelFiles(directory: directory, backend: .swift)
        let rust = try PartModelFiles(directory: directory, backend: .rust)
        #expect(swift.description == rust.description)
    }
    for variant in [
        modelDepthBase.replacingOccurrences(of: ",\n  \"fixed\": {\"face\": 0.5, \"hair\": 0.25}", with: ""),
        modelDepthBase.replacingOccurrences(of: ",\n  \"fixed\": {\"face\": 0.5, \"hair\": 0.25}", with: ",\n  \"fixed\": null"),
        modelDepthBase.replacingOccurrences(of: "\"format\": 1,", with: "\"format\": 1, \"extra\": true,"),
    ] {
        try writeDepth(variant, in: directory)
        let swift = try PartDepthFiles(directory: directory, backend: .swift)
        let rust = try PartDepthFiles(directory: directory, backend: .rust)
        #expect(swift.description == rust.description)
    }
}

@Test func phase5ModelFilesPartsRefuseMoreThanTwentyMalformedShapesAlike() throws {
    let base = try modelTemp("parts-bad")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Dir")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let cases: [(String, String)] = [
        ("format 2", modelPartsBase.replacingOccurrences(of: "\"format\": 1", with: "\"format\": 2")),
        ("format 0", modelPartsBase.replacingOccurrences(of: "\"format\": 1", with: "\"format\": 0")),
        ("canvas low", modelPartsBase.replacingOccurrences(of: "1024", with: "255")),
        ("canvas high", modelPartsBase.replacingOccurrences(of: "1024", with: "4097")),
        ("multiple low", modelPartsBase.replacingOccurrences(of: "\"canvasMultiple\": 64", with: "\"canvasMultiple\": 0")),
        ("multiple high", modelPartsBase.replacingOccurrences(of: "\"canvasMultiple\": 64", with: "\"canvasMultiple\": 257")),
        ("body height low", modelPartsBase.replacingOccurrences(of: "\"height\":256", with: "\"height\":15")),
        ("head height high", modelPartsBase.replacingOccurrences(of: "\"height\":256", with: "\"height\":2049")),
        ("empty head tags", modelPartsBase.replacingOccurrences(of: "\"tags\":[\"hair\"]", with: "\"tags\":[]")),
        ("no head tag", modelPartsBase.replacingOccurrences(of: "\"tags\":[\"head\",\"face\"]", with: "\"tags\":[\"face\"]")),
        ("tile low", modelPartsBase.replacingOccurrences(of: "\"tile\":64", with: "\"tile\":15")),
        ("tile high", modelPartsBase.replacingOccurrences(of: "\"tile\":64", with: "\"tile\":1025")),
        ("overlap zero", modelPartsBase.replacingOccurrences(of: "\"overlap\":8", with: "\"overlap\":0")),
        ("overlap half", modelPartsBase.replacingOccurrences(of: "\"overlap\":8", with: "\"overlap\":32")),
        ("factor low", modelPartsBase.replacingOccurrences(of: "\"factor\":1.5", with: "\"factor\":0.9")),
        ("duplicate body tag", modelPartsBase.replacingOccurrences(of: "\"tags\":[\"head\",\"face\"]", with: "\"tags\":[\"head\",\"face\",\"face\"]")),
        ("duplicate cross tag", modelPartsBase.replacingOccurrences(of: "\"tags\":[\"hair\"]", with: "\"tags\":[\"head\"]")),
        ("duplicate draw order", modelPartsBase.replacingOccurrences(of: "[\"head\",\"face\",\"hair\"]", with: "[\"head\",\"head\"]")),
        ("unknown draw order", modelPartsBase.replacingOccurrences(of: "[\"head\",\"face\",\"hair\"]", with: "[\"head\",\"unknown\"]")),
        ("empty model name", modelPartsBase.replacingOccurrences(of: "PartsBody.mlmodelc", with: "")),
        ("slash model name", modelPartsBase.replacingOccurrences(of: "PartsBody.mlmodelc", with: "a/PartsBody.mlmodelc")),
        ("backslash model name", modelPartsBase.replacingOccurrences(of: "PartsBody.onnx", with: "a\\\\PartsBody.onnx")),
        ("dotdot model name", modelPartsBase.replacingOccurrences(of: "PartsRefiner.mlmodelc", with: "a..b")),
        ("colon model name", modelPartsBase.replacingOccurrences(of: "PartsRefiner.onnx", with: "C:PartsRefiner.onnx")),
        ("malformed json", "{"),
        ("wrong type format", modelPartsBase.replacingOccurrences(of: "\"format\": 1", with: "\"format\": \"1\"")),
        ("fractional height", modelPartsBase.replacingOccurrences(of: "\"height\":256", with: "\"height\":256.5")),
        ("missing name", modelPartsBase.replacingOccurrences(of: "\"name\": \"parts\",", with: "")),
    ]
    for (label, json) in cases {
        try writeParts(json, in: directory)
        let swift = Result { try PartModelFiles(directory: directory, backend: .swift) }
        let rust = Result { try PartModelFiles(directory: directory, backend: .rust) }
        switch (swift, rust) {
        case let (.failure(a), .failure(b)):
            #expect(modelErrorName(a) == modelErrorName(b), "\(label): \(a) vs \(b)")
        default:
            Issue.record("\(label): expected both to fail, swift=\(swift) rust=\(rust)")
        }
    }
    // Missing, empty and oversized files report the same unsupported reason.
    try? FileManager.default.removeItem(at: directory.appendingPathComponent("parts.json"))
    for setup in ["missing", "empty", "oversized"] {
        if setup == "empty" { try writeParts("", in: directory) }
        if setup == "oversized" { try writeParts(String(repeating: " ", count: 1_048_577), in: directory) }
        let swift = Result { try PartModelFiles(directory: directory, backend: .swift) }
        let rust = Result { try PartModelFiles(directory: directory, backend: .rust) }
        #expect(modelErrorName(modelFailure(swift)!) == modelErrorName(modelFailure(rust)!), "\(setup)")
        #expect(modelErrorName(modelFailure(rust)!).contains("missing or oversized"))
    }
}

@Test func phase5ModelFilesDepthRefusesMalformedShapesAlike() throws {
    let base = try modelTemp("depth-bad")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Dir")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let cases: [(String, String)] = [
        ("format 2", modelDepthBase.replacingOccurrences(of: "\"format\": 1", with: "\"format\": 2")),
        ("height low", modelDepthBase.replacingOccurrences(of: "\"height\": 256", with: "\"height\": 15")),
        ("width high", modelDepthBase.replacingOccurrences(of: "\"width\": 256", with: "\"width\": 2049")),
        ("empty inputs", modelDepthBase.replacingOccurrences(of: "[\"head\",\"face\",\"hair\"]", with: "[]")),
        ("empty depth tags", modelDepthBase.replacingOccurrences(of: "[\"face\",\"hair\"]", with: "[]")),
        ("duplicate input", modelDepthBase.replacingOccurrences(of: "[\"head\",\"face\",\"hair\"]", with: "[\"head\",\"head\"]")),
        ("duplicate depth", modelDepthBase.replacingOccurrences(of: "[\"face\",\"hair\"]", with: "[\"face\",\"face\"]")),
        ("not subset", modelDepthBase.replacingOccurrences(of: "[\"face\",\"hair\"]", with: "[\"face\",\"unknown\"]")),
        ("empty model", modelDepthBase.replacingOccurrences(of: "PartsDepth.mlmodelc", with: "")),
        ("slash onnx", modelDepthBase.replacingOccurrences(of: "PartsDepth.onnx", with: "sub/PartsDepth.onnx")),
        ("backslash model", modelDepthBase.replacingOccurrences(of: "PartsDepth.onnx", with: "sub\\\\PartsDepth.onnx")),
        ("fixed high", modelDepthBase.replacingOccurrences(of: "\"face\": 0.5", with: "\"face\": 1.1")),
        ("fixed low", modelDepthBase.replacingOccurrences(of: "\"hair\": 0.25", with: "\"hair\": -0.1")),
        ("fixed wrong type", modelDepthBase.replacingOccurrences(of: "\"face\": 0.5", with: "\"face\": \"0.5\"")),
        ("malformed json", "{"),
        ("missing width", modelDepthBase.replacingOccurrences(of: "\"width\": 256,", with: "")),
    ]
    for (label, json) in cases {
        try writeDepth(json, in: directory)
        let swift = Result { try PartDepthFiles(directory: directory, backend: .swift) }
        let rust = Result { try PartDepthFiles(directory: directory, backend: .rust) }
        switch (swift, rust) {
        case let (.failure(a), .failure(b)):
            #expect(modelErrorName(a) == modelErrorName(b), "\(label): \(a) vs \(b)")
        default:
            Issue.record("\(label): expected both to fail, swift=\(swift) rust=\(rust)")
        }
    }
    for setup in ["missing", "empty", "oversized"] {
        if setup == "missing" { try? FileManager.default.removeItem(at: directory.appendingPathComponent("depth.json")) }
        if setup == "empty" { try writeDepth("", in: directory) }
        if setup == "oversized" { try writeDepth(String(repeating: " ", count: 1_048_577), in: directory) }
        let swift = Result { try PartDepthFiles(directory: directory, backend: .swift) }
        let rust = Result { try PartDepthFiles(directory: directory, backend: .rust) }
        #expect(modelErrorName(modelFailure(swift)!) == modelErrorName(modelFailure(rust)!), "\(setup)")
        #expect(modelErrorName(modelFailure(rust)!).contains("depth.json missing or oversized"))
    }
}

@Test func phase5ModelFilesLocateUsesCandidateOrderAndRuntimeModels() throws {
    let base = try modelTemp("locate")
    defer { try? FileManager.default.removeItem(at: base) }
    let missing = base.appendingPathComponent("missing")
    let invalid = base.appendingPathComponent("invalid")
    let noModels = base.appendingPathComponent("noModels")
    let coreML = base.appendingPathComponent("coreML")
    let onnx = base.appendingPathComponent("onnx")
    for directory in [invalid, noModels, coreML, onnx] {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }
    try writeParts(modelPartsBase, in: invalid)
    try writeParts(modelPartsBase.replacingOccurrences(of: "\"format\": 1", with: "\"format\": 2"), in: noModels)
    let noModelDir = base.appendingPathComponent("validNoModels")
    try FileManager.default.createDirectory(at: noModelDir, withIntermediateDirectories: true)
    try writeParts(modelPartsBase, in: noModelDir)
    try writeParts(modelPartsBase, in: coreML)
    try touchModelFiles(in: coreML, names: ["PartsBody.mlmodelc", "PartsHead.mlmodelc", "PartsRefiner.mlmodelc"])
    try writeParts(modelPartsBase, in: onnx)
    try touchModelFiles(in: onnx, names: ["PartsBody.onnx", "PartsHead.onnx", "PartsRefiner.onnx"])
    let candidates = [missing, invalid, noModelDir, coreML, onnx]
    for backend in [CoreBackend.swift, .rust] {
        let found = PartModelFiles.locate(candidates: candidates, runtime: .coreML, backend: backend)
        #expect(found?.directory.path == coreML.path, "\(backend)")
        let foundOnnx = PartModelFiles.locate(candidates: candidates, runtime: .onnx, backend: backend)
        #expect(foundOnnx?.directory.path == onnx.path, "\(backend)")
        #expect(PartModelFiles.locate(candidates: [missing, noModelDir], runtime: .coreML, backend: backend) == nil)
    }
    // Depth locate checks the single model file for the runtime.
    let depthCore = base.appendingPathComponent("depthCore"), depthOnnx = base.appendingPathComponent("depthOnnx")
    for directory in [depthCore, depthOnnx] {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try writeDepth(modelDepthBase, in: directory)
    }
    try touchModelFiles(in: depthCore, names: ["PartsDepth.mlmodelc"])
    try touchModelFiles(in: depthOnnx, names: ["PartsDepth.onnx"])
    for backend in [CoreBackend.swift, .rust] {
        #expect(PartDepthFiles.locate(candidates: [invalid, noModelDir, depthCore, depthOnnx], runtime: .coreML, backend: backend)?.directory.path == depthCore.path)
        #expect(PartDepthFiles.locate(candidates: [invalid, noModelDir, depthCore, depthOnnx], runtime: .onnx, backend: backend)?.directory.path == depthOnnx.path)
        #expect(PartDepthFiles.locate(candidates: [missing, invalid], runtime: .coreML, backend: backend) == nil)
    }
    // Files with invalid JSON or missing descriptions are skipped.
    let brokenDir = base.appendingPathComponent("broken")
    try FileManager.default.createDirectory(at: brokenDir, withIntermediateDirectories: true)
    try writeParts("{", in: brokenDir)
    try writeDepth("{", in: brokenDir)
    #expect(PartModelFiles.locate(candidates: [brokenDir, coreML], runtime: .coreML, backend: .rust)?.directory.path == coreML.path)
    #expect(PartDepthFiles.locate(candidates: [brokenDir, depthCore], runtime: .coreML, backend: .rust)?.directory.path == depthCore.path)
}

#if DEBUG && CASTOR_RUST_CORE
@Test func phase5ModelFilesPartsActivityAndDebugHook() throws {
    let base = try modelTemp("activity")
    defer { try? FileManager.default.removeItem(at: base) }
    let directory = base.appendingPathComponent("Parts")
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    try writeParts(modelPartsBase, in: directory)
    try writeDepth(modelDepthBase, in: directory)
    try touchModelFiles(in: directory, names: ["PartsBody.mlmodelc", "PartsHead.mlmodelc", "PartsRefiner.mlmodelc", "PartsDepth.mlmodelc"])
    func capture(_ body: () throws -> Void) rethrows -> (rust: Int, fallback: Int) {
        RustCoreActivity.beginThreadCapture()
        defer { RustCoreActivity.endThreadCapture() }
        try body()
        return RustCoreActivity.threadCounts(.modelFiles)
    }
    let initCounts = try capture { _ = try PartModelFiles(directory: directory, backend: .rust) }
    #expect(initCounts.rust == 1 && initCounts.fallback == 0, "\(initCounts)")
    let depthCounts = try capture { _ = try PartDepthFiles(directory: directory, backend: .rust) }
    #expect(depthCounts.rust == 1 && depthCounts.fallback == 0, "\(depthCounts)")
    var found: PartModelFiles?
    let locateCounts = try capture {
        found = PartModelFiles.locate(candidates: [base.appendingPathComponent("missing"), directory], runtime: .coreML, backend: .rust)
    }
    #expect(found?.directory.path == directory.path)
    #expect(locateCounts.rust == 1 && locateCounts.fallback == 0, "\(locateCounts)")
    var none: PartModelFiles?
    let noneCounts = try capture {
        none = PartModelFiles.locate(candidates: [base.appendingPathComponent("missing")], runtime: .coreML, backend: .rust)
    }
    #expect(none == nil)
    #expect(noneCounts.rust == 1 && noneCounts.fallback == 0, "\(noneCounts)")
    #if DEBUG
    RustPhase5TestHooks.failNext(.modelFiles)
    var hooked: (rust: Int, fallback: Int)?
    try capture {
        _ = try PartModelFiles(directory: directory, backend: .rust)
        hooked = RustCoreActivity.threadCounts(.modelFiles)
    }
    #expect(hooked?.rust == 0 && hooked?.fallback == 1, "\(String(describing: hooked))")
    #endif
}
#endif
