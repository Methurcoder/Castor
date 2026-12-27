#if CASTOR_RUST_CORE && DEBUG
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

@Test func rustMotionFailureMidSessionContinuesWithSwift() {
    let configuration = MotionController.Configuration(seed: 7)
    let descriptors = StandardParameters.all
    let swift = MotionController(descriptors: descriptors, configuration: configuration, backend: .swift)
    let rust = MotionController(descriptors: descriptors, configuration: configuration, backend: .rust)
    #expect(!swift.usesRust)
    #expect(rust.usesRust)
    rust.debugFailNextRustUpdate()
    var time = 1000.0
    for step in 0..<120 {
        let inputs = MotionInputs(pointer: SIMD2(sin(Float(step) * 0.1), 0.2), energy: 0.6)
        let a = swift.update(at: time, inputs: inputs)
        let b = rust.update(at: time, inputs: inputs)
        if step == 0 { #expect(!rust.usesRust) }
        #expect(a == b, "step \(step)")
        time += step % 17 == 0 ? 0.2 : 1.0 / 60.0
    }
}
#endif
