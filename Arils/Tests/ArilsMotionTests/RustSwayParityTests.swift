#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore
@testable import ArilsMotion

/// SwaySimulator gives identical parameters with the Swift and Rust
/// oscillator, including long frames that hit the 0.5 s cap and the clamps.
@Test func rustAndSwiftSwayMatch() {
    let swift = SwaySimulator(channels: SwayChannelSettings.standard, seed: 11, backend: .swift)
    let rust = SwaySimulator(channels: SwayChannelSettings.standard, seed: 11, backend: .rust)
    var time = 0.0
    for step in 0..<600 {
        let dt: Float = step % 97 == 0 ? 0.9 : (step % 13 == 0 ? 0.004 : 1 / 60)
        time += Double(dt)
        let context = MotionContext(time: time, deltaTime: dt, inputs: MotionInputs())
        var a = ParameterValues(descriptors: StandardParameters.all)
        var b = a
        let velocity = sin(Float(step) * 0.05) * (step % 50 < 5 ? 400 : 40)
        let tilt = cos(Float(step) * 0.02) * 12
        let impulse: Float = step % 120 < 8 ? 1 : 0
        swift.update(context: context, headAngularVelocity: velocity, headTilt: tilt, impulse: impulse, values: &a)
        rust.update(context: context, headAngularVelocity: velocity, headTilt: tilt, impulse: impulse, values: &b)
        #expect(a.resolved() == b.resolved())
    }
}
#endif
