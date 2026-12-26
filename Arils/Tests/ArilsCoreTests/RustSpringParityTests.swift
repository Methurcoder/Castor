#if CASTOR_RUST_CORE
import Foundation
import Testing
import ArilsCore

/// SpringDamper / SpringDamper2 give identical floats with Swift and Rust,
/// across dropped frames, zero deltas and very soft or stiff springs.
@Test func rustAndSwiftSpringsMatch() {
    let deltas: [Float] = [1 / 60, 1 / 30, 0, 0.004, 0.25, 1.7, 1 / 120, 0.05]
    for (frequency, damping) in [(Float(0.00001), Float(1)), (1.3, 0.25), (4, 1), (9, 2.5)] {
        var a = SpringDamper(value: 0.3, frequency: frequency, dampingRatio: damping)
        var b = a
        var a2 = SpringDamper2(value: SIMD2(0.1, -0.2), frequency: frequency, dampingRatio: damping)
        var b2 = a2
        for step in 0..<400 {
            let dt = deltas[step % deltas.count]
            let target = sin(Float(step) * 0.37) * 1.4
            let swiftValue = a.step(toward: target, deltaTime: dt, backend: .swift)
            let rustValue = b.step(toward: target, deltaTime: dt, backend: .rust)
            #expect(swiftValue.bitPattern == rustValue.bitPattern)
            #expect(a.velocity.bitPattern == b.velocity.bitPattern)
            let target2 = SIMD2(target, cos(Float(step) * 0.21))
            a2.step(toward: target2, deltaTime: dt, backend: .swift)
            b2.step(toward: target2, deltaTime: dt, backend: .rust)
            // Bit patterns, so a stiff spring that blows up to NaN still compares.
            let bits = { (v: SIMD2<Float>) in [v.x.bitPattern, v.y.bitPattern] }
            #expect(bits(a2.value) == bits(b2.value) && bits(a2.velocity) == bits(b2.velocity))
        }
    }
}
#endif
