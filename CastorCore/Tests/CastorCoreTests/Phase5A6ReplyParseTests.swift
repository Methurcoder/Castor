import ArilsCore
import Foundation
import Testing
@testable import CastorCore

private func replyDescription(_ reply: OllamaReply) -> String {
    let note = reply.speech.performanceNote ?? "nil"
    return "\(reply.text)|\(reply.motionState.rawValue)|\(reply.speech.emotion.rawValue)|\(reply.speech.intensity.bitPattern)|\(reply.speech.speakingRate.bitPattern)|\(note)"
}

#if CASTOR_RUST_CORE
private func replyCapture(_ body: () -> Void) -> (rust: Int, fallback: Int) {
    RustCoreActivity.beginThreadCapture()
    defer { RustCoreActivity.endThreadCapture() }
    body()
    return RustCoreActivity.threadCounts(.replyParse)
}

@Test func replyParseRustMatchesSwiftForFixedInputs() {
    let inputs = [
        "",
        "   plain response.  ",
        #"{"response":"Oh, hello.","motion_state":"surprised","tts":{"emotion":"surprised","intensity":0.85,"speaking_rate":1.15,"performance_note":"A quick, warm intake."}}"#,
        #"{"message":"From message."}"#,
        #"{"response":"R","message":"M"}"#,
        #"{"response":null,"message":"fallback message","motion_state":null,"tts":null}"#,
        "Here is the result:\n{\"response\":\"Let me think.\",\"motion_state\":\"thinking\"}",
        "I considered {another format}, but the model left an unmatched \" before:\n```json\n{\"response\":\"This one is usable.\",\"motion_state\":\"listening\"}\n```",
        "Result:\n{\"response\":\"Keep {this} text.\",\"motion_state\":\"idle\"}\nAdditional {non-JSON} notes.",
        "{\"debug\":true}\n{\"message\":\"A weaker candidate.\"}\n{\"response\":\"Use the complete answer.\",\"motion_state\":\"surprised\",\"tts\":{\"emotion\":\"happy\"}}",
        #"{"response":"first","motion_state":"idle"} {"response":"second","motion_state":"surprised"}"#,
        #"{"response":"first"} {"message":"second"}"#,
        #"{"a":1} trailing {"response":"later"}"#,
        #"{"response":"Still here.","motion_state":"dancing"}"#,
        #"{"response":"We can try again.","motion_state":"idle","tts":{"emotion":"mysterious","intensity":4.0,"speaking_rate":0.1,"performance_note":"   "}}"#,
        #"{"response":"Still usable.","motion_state":"thinking","tts":{"emotion":42,"intensity":"loud","speaking_rate":false,"performance_note":["softly"]}}"#,
        #"{"response":"Partial tts.","tts":{"emotion":" happy ","intensity":0.4,"speaking_rate":"fast","performance_note":"  soft  "}}"#,
        #"{"response":"Wrong outside.","motion_state":7}"#,
        #"{"response":42}"#,
        #"{"response":"x","tts":[]}"#,
        #"{"response":"x","tts":7}"#,
        #"{"response":"x","tts":{}}"#,
        #"{"response":"x","tts":{"emotion":"JEALOUS","intensity":0.5,"speaking_rate":1.0}}"#,
        #"{"response":"x","motion_state":" START-LED "}"#,
        #"{"response":"x","motion_state":"pondering"}"#,
        #"{"response":"x","motion_state":"attentive"}"#,
        #"{"response":"x","motion_state":"surprise"}"#,
        #"{"response":"x","motion_state":"neutral"}"#,
        #"{"response":"x","motion_state":"calm"}"#,
        #"{"response":"x","motion_state":"think"}"#,
        #"{"response":"x","motion_state":"listen"}"#,
        #"{"response":"x","motion_state":"startled"}"#,
        #"{"response":"x","motion_state":"other"}"#,
        #"{"response":"x",}"#,
        "\u{feff}" + #"{"response":"bom"}"#,
        #"{"response":"\u200btrim\u200b"}"#,
        #"{"response":"first","response":"second"}"#,
        #"{"response":"a\/b","tts":{"performance_note":"x\ny"}}"#,
        // Grapheme-boundary quote/brace characters in surrounding text.
        "pre {\"response\":\"ok\"} \"\u{301} post",
        "pre {\"response\":\"ok\",\"extra\":\"}\"} tail",
    ]
    for (index, input) in inputs.enumerated() {
        for fallback in [MotionState.idle, .thinking, .listening, .surprised] {
            let swift = OllamaResponseParser.parse(input, fallback: fallback, backend: .swift)
            let rust = OllamaResponseParser.parse(input, fallback: fallback, backend: .rust)
            #expect(replyDescription(swift) == replyDescription(rust), "input \(index) fallback \(fallback.rawValue)")
        }
    }
}

@Test func replyParseNumericStrictnessFallsBackWithoutCounting() {
    // Unknown out-of-range number: Swift's JSONDecoder skips the ignored key
    // and accepts the payload; Rust reports MALFORMED and retries Swift.
    let unknownHuge = #"{"response":"kept","future":1e999}"#
    let swift = OllamaResponseParser.parse(unknownHuge, backend: .swift)
    var rust: OllamaReply?
    let unknownCounts = replyCapture {
        rust = OllamaResponseParser.parse(unknownHuge, backend: .rust)
    }
    #expect(replyDescription(swift) == replyDescription(rust!))
    #expect(swift.text == "kept")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(unknownCounts.rust == 0 && unknownCounts.fallback == 0, "\(unknownCounts)")
    #endif

    // Known out-of-range number inside `tts`: Swift's per-field `try?` turns
    // decode failure into nil and keeps the response; Rust retries Swift
    // without counting a fallback.
    let knownHuge = #"{"response":"x","tts":{"intensity":1e999}}"#
    var rustKnown: OllamaReply?
    let knownCounts = replyCapture {
        rustKnown = OllamaResponseParser.parse(knownHuge, backend: .rust)
    }
    #expect(rustKnown?.text == "x")
    #expect(replyDescription(OllamaResponseParser.parse(knownHuge, backend: .swift)) == replyDescription(rustKnown!))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(knownCounts.rust == 0 && knownCounts.fallback == 0, "\(knownCounts)")
    #endif

    // Known out-of-range number outside `tts`: Swift rejects the whole object
    // and treats the text as plain; Rust retries Swift without a fallback.
    let outsideHuge = #"{"response":"x","motion_state":1e999}"#
    var rustOutside: OllamaReply?
    let outsideCounts = replyCapture {
        rustOutside = OllamaResponseParser.parse(outsideHuge, backend: .rust)
    }
    #expect(rustOutside?.text == outsideHuge)
    #expect(replyDescription(OllamaResponseParser.parse(outsideHuge, backend: .swift)) == replyDescription(rustOutside!))
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(outsideCounts.rust == 0 && outsideCounts.fallback == 0, "\(outsideCounts)")
    #endif
}

@Test func replyParseRecordsRustOnceAndLimitFallsBack() {
    let input = #"{"response":"Hello.","motion_state":"thinking","tts":{"emotion":"happy","intensity":0.5,"speaking_rate":1.0}}"#
    var reply: OllamaReply?
    let success = replyCapture {
        reply = OllamaResponseParser.parse(input, backend: .rust)
    }
    #expect(reply?.text == "Hello.")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(success.rust == 1 && success.fallback == 0, "\(success)")
    #endif

    // Invalid shape is a normal Rust result (plain fallback text), no fallback.
    var invalid: OllamaReply?
    let invalidCounts = replyCapture {
        invalid = OllamaResponseParser.parse(#"{"response":42}"#, fallback: .listening, backend: .rust)
    }
    #expect(invalid?.text == #"{"response":42}"#)
    #expect(invalid?.motionState == .listening)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(invalidCounts.rust == 1 && invalidCounts.fallback == 0, "\(invalidCounts)")
    #endif

    // Inputs over the 4 MiB limit fall back once and keep Swift's result.
    let huge = String(repeating: "a", count: 4 * 1024 * 1024 + 1)
    var hugeReply: OllamaReply?
    let limited = replyCapture {
        hugeReply = OllamaResponseParser.parse(huge, fallback: .surprised, backend: .rust)
    }
    #expect(hugeReply?.text.count == huge.count)
    #expect(hugeReply?.motionState == .surprised)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(limited.rust == 0 && limited.fallback == 1, "\(limited)")
    #endif

    let swiftCounts = replyCapture {
        _ = OllamaResponseParser.parse(input, backend: .swift)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
}
#endif

#if DEBUG && CASTOR_RUST_CORE
@Test func replyParseHookFallsBackOnceAtSelectedCallIndex() {
    defer { RustPhase5TestHooks.clear(.replyParse) }
    let input = #"{"response":"Hello.","motion_state":"surprised"}"#

    RustPhase5TestHooks.failNext(.replyParse)
    var first: OllamaReply?
    let failed = replyCapture {
        first = OllamaResponseParser.parse(input, backend: .rust)
    }
    #expect(first?.text == "Hello.")
    #expect(first?.motionState == .surprised)
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(failed.rust == 0 && failed.fallback == 1, "\(failed)")
    #endif

    RustPhase5TestHooks.failNext(.replyParse, after: 1)
    var second: OllamaReply?
    let passed = replyCapture {
        second = OllamaResponseParser.parse(input, backend: .rust)
    }
    #expect(second?.text == "Hello.")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(passed.rust == 1 && passed.fallback == 0, "\(passed)")
    #endif
    var third: OllamaReply?
    let tripped = replyCapture {
        third = OllamaResponseParser.parse(input, backend: .rust)
    }
    #expect(third?.text == "Hello.")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(tripped.rust == 0 && tripped.fallback == 1, "\(tripped)")
    #endif

    // Swift backend must not consume the armed failure.
    RustPhase5TestHooks.failNext(.replyParse)
    let swiftCounts = replyCapture {
        _ = OllamaResponseParser.parse(input, backend: .swift)
    }
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(swiftCounts.rust == 0 && swiftCounts.fallback == 0, "\(swiftCounts)")
    #endif
    var armed: OllamaReply?
    let armedCounts = replyCapture {
        armed = OllamaResponseParser.parse(input, backend: .rust)
    }
    #expect(armed?.text == "Hello.")
    #if DEBUG || CASTOR_RUST_COMPARE
    #expect(armedCounts.rust == 0 && armedCounts.fallback == 1, "\(armedCounts)")
    #endif
}
#endif
