import Foundation

/// A mutable bag of parameter values validated against a descriptor registry.
///
/// Motion layers assemble a frame from three kinds of contributions:
/// - `add` stacks deltas on top of the base (breathing, sway, physics all add);
/// - `override` replaces the *base* value where one system owns the parameter;
/// - `scale` multiplies the combined `(base + additions)` value (e.g. a blink
///   scales total eye openness toward 0 so even wide-eyed surprised poses close
///   completely during a full blink).
///
/// Resolution is `clamp(((override ?? default) + additions) * scale)`: additions
/// still apply on top of an overridden base, and multiplicative gates apply to
/// the sum. Between overrides of the same parameter, the last writer wins.
public struct ParameterValues: Sendable {
    public private(set) var descriptors: [ParameterID: ParameterDescriptor]
    private var additions: [ParameterID: Float] = [:]
    private var overrides: [ParameterID: Float] = [:]
    private var multipliers: [ParameterID: Float] = [:]

    public init(descriptors: [ParameterDescriptor]) {
        self.descriptors = Dictionary(
            descriptors.map { ($0.id, $0) },
            uniquingKeysWith: { first, _ in first }
        )
    }

    /// Adds `delta` on top of whatever the parameter already accumulated.
    public mutating func add(_ id: ParameterID, _ delta: Float) {
        guard delta.isFinite else { return }
        let accumulated = (additions[id] ?? 0) + delta
        guard accumulated.isFinite else { return }
        additions[id] = accumulated
    }

    /// Replaces the parameter's base value (default stays untouched for others).
    public mutating func override(_ id: ParameterID, _ value: Float) {
        guard value.isFinite else { return }
        overrides[id] = value
    }

    /// Multiplies the parameter's `(base + additions)` sum by `factor`.
    public mutating func scale(_ id: ParameterID, by factor: Float) {
        guard factor.isFinite else { return }
        let product = (multipliers[id] ?? 1) * factor
        guard product.isFinite else { return }
        multipliers[id] = product
    }

    /// Removes all contributions, keeping the registry.
    public mutating func clear() {
        additions.removeAll(keepingCapacity: true)
        overrides.removeAll(keepingCapacity: true)
        multipliers.removeAll(keepingCapacity: true)
    }

    /// Final clamped values for every registered parameter.
    public func resolved() -> [ParameterID: Float] {
        var result: [ParameterID: Float] = [:]
        result.reserveCapacity(descriptors.count)
        for (id, descriptor) in descriptors {
            let base = overrides[id] ?? descriptor.defaultValue
            let combined = (base + (additions[id] ?? 0)) * (multipliers[id] ?? 1)
            result[id] = descriptor.clamp(combined.isFinite ? combined : descriptor.defaultValue)
        }
        // Parameters written without a descriptor pass through unclamped so
        // custom rigs can extend the vocabulary; they simply lose validation.
        for (id, value) in overrides where descriptors[id] == nil {
            let combined = (value + (additions[id] ?? 0)) * (multipliers[id] ?? 1)
            result[id] = combined.isFinite ? combined : value
        }
        for (id, delta) in additions where descriptors[id] == nil && overrides[id] == nil {
            let combined = delta * (multipliers[id] ?? 1)
            result[id] = combined.isFinite ? combined : delta
        }
        return result
    }
}
