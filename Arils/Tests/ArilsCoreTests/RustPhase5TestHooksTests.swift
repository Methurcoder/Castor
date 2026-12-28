#if DEBUG
import Foundation
import Testing
@testable import ArilsCore

/// Debug-only, thread-local, one-shot failure switches for phase 5 modules.
@Test func phase5HooksSelectTheCallIndexPerModule() {
    let module = CoreModule.waveDecode
    defer { RustPhase5TestHooks.clear(module) }

    RustPhase5TestHooks.failNext(module, after: 1)
    #expect(!rustPhase5ShouldFail(module))
    #expect(rustPhase5ShouldFail(module))
    #expect(!rustPhase5ShouldFail(module))

    RustPhase5TestHooks.failNext(module)
    #expect(rustPhase5ShouldFail(module))
    #expect(!rustPhase5ShouldFail(module))

    // Another module is unaffected.
    #expect(!rustPhase5ShouldFail(.modelNames))
}

@Test func phase5SendHooksChooseBeforeOrAfterSending() {
    let module = CoreModule.localChat
    defer { RustPhase5TestHooks.clear(module) }

    RustPhase5TestHooks.failNextSend(module, stage: .beforeSending)
    #expect(rustPhase5ShouldFailSend(module, stage: .beforeSending))
    #expect(!rustPhase5ShouldFailSend(module, stage: .afterSending))

    RustPhase5TestHooks.failNextSend(module, after: 1, stage: .afterSending)
    for _ in 0..<2 {
        #expect(!rustPhase5ShouldFailSend(module, stage: .beforeSending))
    }
    #expect(!rustPhase5ShouldFailSend(module, stage: .afterSending))
    #expect(rustPhase5ShouldFailSend(module, stage: .afterSending))
    #expect(!rustPhase5ShouldFailSend(module, stage: .afterSending))

    // Both stages can be armed independently and clear removes both.
    RustPhase5TestHooks.failNextSend(module, stage: .beforeSending)
    RustPhase5TestHooks.failNextSend(module, stage: .afterSending)
    RustPhase5TestHooks.clear(module)
    #expect(!rustPhase5ShouldFailSend(module, stage: .beforeSending))
    #expect(!rustPhase5ShouldFailSend(module, stage: .afterSending))
}

private final class Phase5FlagBox: @unchecked Sendable {
    private let lock = NSLock()
    private var stored = true

    func set(_ value: Bool) {
        lock.lock()
        stored = value
        lock.unlock()
    }

    var value: Bool {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }
}

@Test func phase5HooksAreThreadLocal() {
    // Stay synchronous so the test body remains on one thread; only the
    // detached probe runs elsewhere.
    let module = CoreModule.sentenceStream
    RustPhase5TestHooks.failNext(module)
    let seenOnOtherThread = Phase5FlagBox()
    let done = DispatchSemaphore(value: 0)
    Thread.detachNewThread {
        seenOnOtherThread.set(rustPhase5ShouldFail(module))
        done.signal()
    }
    done.wait()
    #expect(!seenOnOtherThread.value)
    #expect(rustPhase5ShouldFail(module))
    #expect(!rustPhase5ShouldFail(module))
}
#endif
