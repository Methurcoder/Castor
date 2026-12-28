//! Tests for the unified JSON reader/writer. Expected values for decoder and
//! encoder behaviour were probed with Swift `JSONDecoder` / `JSONEncoder` on
//! macOS (2026-12-29).

use crate::json::*;
use crate::FormatError;

fn parse(text: &str) -> JsonValue {
    parse_json(text.as_bytes()).unwrap_or_else(|error| panic!("{text:?} should parse: {error:?}"))
}

fn rejected(text: &str) -> bool {
    parse_json(text.as_bytes()).is_err()
}

fn rejected_bytes(bytes: &[u8]) -> bool {
    parse_json(bytes).is_err()
}

fn number(value: JsonValue) -> JsonNumber {
    match value {
        JsonValue::Number(number) => number,
        other => panic!("expected number, got {other:?}"),
    }
}

fn object(entries: &[(&str, JsonValue)]) -> JsonValue {
    JsonValue::Object(entries.iter().map(|(key, value)| ((*key).to_string(), value.clone())).collect())
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> JsonValue {
    object(&[
        ("x", JsonValue::number_f64(x).unwrap()),
        ("y", JsonValue::number_f64(y).unwrap()),
        ("width", JsonValue::number_f64(width).unwrap()),
        ("height", JsonValue::number_f64(height).unwrap()),
    ])
}

#[test]
fn parses_objects_arrays_and_scalars() {
    let value = parse(r#" { "a" : [ 1, -2.5, true, false, null ], "b" : {"c":"x"} } "#);
    let entries = value.as_object().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(value.get("a").unwrap().as_array().unwrap().len(), 5);
    assert_eq!(value.get("b").unwrap().get("c").unwrap().as_str().unwrap(), "x");
    assert_eq!(value.get("missing"), None);
    assert_eq!(parse("true").as_bool().unwrap(), true);
    assert_eq!(parse("\"\"").as_str().unwrap(), "");
    assert_eq!(parse("null"), JsonValue::Null);
}

#[test]
fn duplicate_keys_use_the_first_value() {
    assert_eq!(parse(r#"{"a":1,"a":2}"#).get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"a":"first","a":"second"}"#).get("a").unwrap().as_str().unwrap(), "first");
    // A duplicate after an invalid-for-field type still keeps the first value.
    assert_eq!(parse(r#"{"a":1,"a":null}"#).get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"a":1,"a":"x"}"#).get("a").unwrap().as_i64().unwrap(), 1);
    // Duplicate keys are dropped, not appended.
    assert_eq!(parse(r#"{"a":1,"a":2}"#).as_object().unwrap().len(), 1);
}

#[test]
fn accepts_trailing_commas_bom_and_whitespace() {
    let bom = [0xEF, 0xBB, 0xBF];
    let mut with_bom = bom.to_vec();
    with_bom.extend_from_slice(br#"{"a":1}"#);
    assert_eq!(parse_json(&with_bom).unwrap().get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"a":1,}"#).get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"a":1 , }"#).get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse("[1,]").as_array().unwrap().len(), 1);
    assert_eq!(parse("[1 , 2 , ]").as_array().unwrap().len(), 2);
    assert_eq!(parse(" \t\r\n{\"a\":1}\r\n\t ").get("a").unwrap().as_i64().unwrap(), 1);
    assert!(rejected("\u{feff}\u{feff}{}"));
    assert!(rejected("{\"a\":1,,\"b\":2}"));
    assert!(rejected("[1,,]"));
    assert!(rejected("[,1]"));
    assert!(rejected(","));
}

#[test]
fn rejects_invalid_numbers_literals_and_trailing_text() {
    for text in [
        "01", "-01", "1.", ".5", "+1", "1e", "1e+", "1e-", "-", "--1", "0x10", "1_000",
        "NaN", "Infinity", "-Infinity", "nan", "truex", "nul", "1 2", "{} x", "[] x",
        "{\"a\":1}/*x*/", "{\"a\":1}//x", "//x\n{}", "/*x*/{}", "\"a\"x", "1e999",
        "-1e999", "1e-999", "-1e-999", "1e-400", "1e-324", "1e309", "2e308",
        "1.7976931348623159e308", "{\"a\":1e999}", "{\"a\":1,\"x\":1e999}",
        "{\"n\":-1e999}", "{\"n\":1e-999}", "{\"n\":1e-400}", "{\"a\":01}",
        "", " ", "\u{feff}", "{\"a\":1}\0", "{\"a\":1}\u{feff}",
    ] {
        assert!(rejected(text), "{text:?} should be rejected");
    }
    let mut with_nul = br#"{"a":1}"#.to_vec();
    with_nul.push(0);
    assert!(rejected_bytes(&with_nul));
}

#[test]
fn number_boundaries_match_json_decoder() {
    assert_eq!(parse("0e999").as_f64().unwrap(), 0.0);
    assert_eq!(parse("-0e999").as_f64().unwrap().to_bits(), (-0.0f64).to_bits());
    assert_eq!(parse("4e-324").as_f64().unwrap(), 5e-324);
    assert_eq!(parse("5e-324").as_f64().unwrap(), 5e-324);
    assert_eq!(parse("1e-323").as_f64().unwrap(), 1e-323);
    assert_eq!(parse("1e308").as_f64().unwrap(), 1e308);
    assert_eq!(parse("1.7976931348623157e308").as_f64().unwrap(), 1.7976931348623157e308);
    assert_eq!(parse("9007199254740993").as_f64().unwrap(), 9007199254740992.0);
    assert_eq!(parse("9007199254740993").as_i64().unwrap(), 9007199254740993);
    assert_eq!(parse("-0").as_f64().unwrap().to_bits(), (-0.0f64).to_bits());
    assert_eq!(parse("-0").as_i64().unwrap(), 0);
    assert_eq!(parse("18446744073709551615").as_u64().unwrap(), u64::MAX);
    let huge = parse("99999999999999999999999999999999999999999999");
    assert_eq!(huge.as_f64().unwrap(), 1e44);
    assert!(huge.as_i64().is_err());
    assert!(huge.as_u64().is_err());
}

#[test]
fn strings_decode_escapes_and_reject_invalid_forms() {
    assert_eq!(parse(r#""\/\b\f\n\r\t\"\\""#).as_str().unwrap(), "/\u{8}\u{c}\n\r\t\"\\");
    assert_eq!(parse(r#""\u0041\u00e9\uD83D\uDE00\u0000""#).as_str().unwrap(), "Aé😀\0");
    assert_eq!(parse("\"é😀か\u{3099}\"").as_str().unwrap(), "é😀か\u{3099}");
    for text in [
        r#""\ud800""#, r#""\udc00""#, r#""\ud800y""#, r#""y\ud800""#,
        r#""\ud800\ud800""#, r#""\ud800\u0041""#, r#""\x41""#,
        r#""\u12""#, r#""\a""#, "\"abc",
    ] {
        assert!(rejected(text), "{text:?} should be rejected");
    }
    for bytes in [
        br#""x"#.to_vec(),
        vec![b'"', 0x0A, b'"'],
        vec![b'"', 0x09, b'"'],
        vec![b'"', 0x00, b'"'],
        vec![b'"', 0x1F, b'"'],
        vec![b'"', 0xFF, b'"'],
        vec![b'"', 0xC3, b'"'],
        vec![b'"', 0xED, 0xA0, 0x80, b'"'],
    ] {
        assert!(rejected_bytes(&bytes), "{bytes:?} should be rejected");
    }
}

#[test]
fn nesting_limit_is_512_containers() {
    for depth in [0usize, 1, 511, 512] {
        let arrays = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        assert!(parse_json(arrays.as_bytes()).is_ok(), "array depth {depth}");
        let objects = format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth));
        assert!(parse_json(objects.as_bytes()).is_ok(), "object depth {depth}");
    }
    for depth in [513usize, 514, 600] {
        let arrays = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        assert!(parse_json(arrays.as_bytes()).is_err(), "array depth {depth}");
        let objects = format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth));
        assert!(parse_json(objects.as_bytes()).is_err(), "object depth {depth}");
    }
}

#[test]
fn integer_fields_follow_probed_json_decoder_rules() {
    assert_eq!(parse(r#"{"n":1}"#).get("n").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"n":1.0}"#).get("n").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"n":1e0}"#).get("n").unwrap().as_i64().unwrap(), 1);
    assert_eq!(parse(r#"{"n":-0.0}"#).get("n").unwrap().as_i64().unwrap(), 0);
    assert_eq!(parse(r#"{"n":-0}"#).get("n").unwrap().as_i32().unwrap(), 0);
    assert_eq!(parse(r#"{"n":2147483648}"#).get("n").unwrap().as_i64().unwrap(), 2147483648);
    assert!(parse(r#"{"n":2147483648}"#).get("n").unwrap().as_i32().is_err());
    assert!(parse(r#"{"n":-2147483649}"#).get("n").unwrap().as_i32().is_err());
    assert_eq!(parse(r#"{"n":-2147483649}"#).get("n").unwrap().as_i64().unwrap(), -2147483649);
    assert_eq!(parse(r#"{"n":9223372036854775807}"#).get("n").unwrap().as_i64().unwrap(), i64::MAX);
    assert_eq!(parse(r#"{"n":-9223372036854775808}"#).get("n").unwrap().as_i64().unwrap(), i64::MIN);
    for text in [
        r#"{"n":1.5}"#, r#"{"n":1.0000000000000002}"#, r#"{"n":1e20}"#,
        r#"{"n":9223372036854775808}"#, r#"{"n":-9223372036854775809}"#,
        r#"{"n":9.223372036854776e18}"#, r#"{"n":"1"}"#, r#"{"n":true}"#,
        r#"{"n":false}"#, r#"{"n":null}"#, r#"{"n":[]}"#, r#"{"n":{}}"#,
    ] {
        let parsed = parse(text);
        let value = parsed.get("n").unwrap();
        assert!(value.as_i64().is_err(), "{text} should not decode as Int");
    }
}

#[test]
fn unknown_key_out_of_range_decision_is_documented() {
    // JSONDecoder skipped unknown values without converting them, so these
    // probes succeeded there. The unified parser converts eagerly and rejects
    // out-of-range literals even under ignored keys (strict, safe fallback).
    assert!(rejected(r#"{"a":1,"x":1e999}"#));
    assert!(rejected(r#"{"a":1,"x":1e400}"#));
    assert!(rejected(r#"{"a":1,"x":1.0e1000}"#));
    // A finite oversized integer is representable as f64 and stays accepted.
    let value = parse(r#"{"a":1,"x":99999999999999999999999999999999999999999999}"#);
    assert_eq!(value.get("a").unwrap().as_i64().unwrap(), 1);
    assert_eq!(value.get("x").unwrap().as_f64().unwrap(), 1e44);
    assert!(value.get("x").unwrap().as_i64().is_err());
}

#[test]
fn compact_writer_matches_json_encoder_byte_for_byte() {
    let value = object(&[
        ("z", JsonValue::number_f64(0.2).unwrap()),
        ("a", JsonValue::Number(JsonNumber::Int(1))),
        (
            "arr",
            JsonValue::Array(vec![
                JsonValue::number_f64(0.0).unwrap(),
                JsonValue::number_f64(1.0).unwrap(),
                JsonValue::number_f64(0.5).unwrap(),
                JsonValue::number_f64(1e20).unwrap(),
                JsonValue::number_f64(1e-7).unwrap(),
                JsonValue::number_f64(-0.0).unwrap(),
                JsonValue::number_f64(3.141592653589793).unwrap(),
            ]),
        ),
        ("b", JsonValue::Bool(true)),
        ("empty", JsonValue::Array(Vec::new())),
        ("obj", JsonValue::Object(Vec::new())),
        ("s", JsonValue::string("é\"\\\n\t\u{1}\u{7f}\u{2028}/👨‍👩‍👧")),
    ]);
    let expected = "{\"a\":1,\"arr\":[0,1,0.5,1e+20,1e-07,-0,3.141592653589793],\"b\":true,\"empty\":[],\"obj\":{},\"s\":\"é\\\"\\\\\\n\\t\\u0001\u{7f}\u{2028}\\/👨‍👩‍👧\",\"z\":0.2}";
    assert_eq!(write_json(&value, JsonWriteOptions::COMPACT_SORTED).unwrap(), expected);
    assert_eq!(write_json_compact(&parse(expected)).unwrap(), expected);
}

#[test]
fn pretty_sorted_writer_matches_request_layout_golden() {
    let layout = object(&[
        ("head", rect(0.2, 0.1, 0.6, 0.7)),
        ("eyeLeft", rect(0.3, 0.35, 0.12, 0.1)),
        ("eyeRight", rect(0.55, 0.35, 0.15, 0.1)),
        ("mouth", rect(0.42, 0.55, 0.15, 0.08)),
    ]);
    // Rename eyeLeft/eyeRight keys to the CodingKeys used by Swift.
    let layout = match layout {
        JsonValue::Object(entries) => JsonValue::Object(
            entries
                .into_iter()
                .map(|(key, value)| {
                    let key = match key.as_str() {
                        "eyeLeft" => "eye_left",
                        "eyeRight" => "eye_right",
                        other => other,
                    };
                    (key.to_string(), value)
                })
                .collect(),
        ),
        _ => unreachable!(),
    };
    let expected = r#"{
  "eye_left" : {
    "height" : 0.1,
    "width" : 0.12,
    "x" : 0.3,
    "y" : 0.35
  },
  "eye_right" : {
    "height" : 0.1,
    "width" : 0.15,
    "x" : 0.55,
    "y" : 0.35
  },
  "head" : {
    "height" : 0.7,
    "width" : 0.6,
    "x" : 0.2,
    "y" : 0.1
  },
  "mouth" : {
    "height" : 0.08,
    "width" : 0.15,
    "x" : 0.42,
    "y" : 0.55
  }
}"#;
    assert_eq!(write_json_pretty_sorted(&layout).unwrap(), expected);
    assert_eq!(write_json_pretty_sorted(&JsonValue::Array(Vec::new())).unwrap(), "[\n\n]");
    assert_eq!(write_json_pretty_sorted(&JsonValue::Object(Vec::new())).unwrap(), "{\n\n}");
}

#[test]
fn numbers_format_like_json_encoder() {
    let cases: &[(f64, &str)] = &[
        (0.0, "0"),
        (-0.0, "-0"),
        (1.0, "1"),
        (-1.0, "-1"),
        (0.5, "0.5"),
        (0.1, "0.1"),
        (1.5, "1.5"),
        (0.0001, "0.0001"),
        (1e-5, "1e-05"),
        (1e-7, "1e-07"),
        (1e-15, "1e-15"),
        (1e15, "1000000000000000"),
        (1e16, "1e+16"),
        (1e20, "1e+20"),
        (123456789012345.0, "123456789012345"),
        (1234567890123456.0, "1234567890123456"),
        (1234567890123456.8, "1234567890123456.8"),
        (1.2345678901234568e16, "1.2345678901234568e+16"),
        (1.2345678901234568e-5, "1.2345678901234568e-05"),
        (3.141592653589793, "3.141592653589793"),
        (0.30000000000000004, "0.30000000000000004"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (5e-324, "5e-324"),
        (2.2250738585072014e-308, "2.2250738585072014e-308"),
    ];
    for &(value, expected) in cases {
        assert_eq!(format_json_f64(value).unwrap(), expected, "{value:?}");
    }
    assert!(format_json_f64(f64::NAN).is_err());
    assert!(format_json_f64(f64::INFINITY).is_err());
    assert!(write_json(&JsonValue::Number(JsonNumber::Float(f64::NAN)), JsonWriteOptions::COMPACT).is_err());
    assert!(write_json(&JsonValue::Number(JsonNumber::Float(f64::INFINITY)), JsonWriteOptions::COMPACT).is_err());
    assert!(matches!(
        JsonValue::number_f64(f64::NAN),
        Err(FormatError::Malformed(_))
    ));
}

#[test]
fn strings_and_key_order_match_json_encoder() {
    let value = object(&[
        ("B", JsonValue::Number(JsonNumber::Int(1))),
        ("a", JsonValue::Number(JsonNumber::Int(2))),
        ("A", JsonValue::Number(JsonNumber::Int(3))),
        ("_x", JsonValue::Number(JsonNumber::Int(8))),
        ("a b", JsonValue::Number(JsonNumber::Int(11))),
        ("a0", JsonValue::Number(JsonNumber::Int(10))),
        ("é", JsonValue::Number(JsonNumber::Int(5))),
        ("\u{1F600}", JsonValue::Number(JsonNumber::Int(4))),
        ("\u{E000}", JsonValue::Number(JsonNumber::Int(1))),
        ("\u{FFFF}", JsonValue::Number(JsonNumber::Int(3))),
        ("\u{10000}", JsonValue::Number(JsonNumber::Int(2))),
    ]);
    let compact = write_json(&value, JsonWriteOptions::COMPACT_SORTED).unwrap();
    assert_eq!(
        compact,
        "{\"A\":3,\"B\":1,\"_x\":8,\"a\":2,\"a b\":11,\"a0\":10,\"é\":5,\"\u{E000}\":1,\"\u{FFFF}\":3,\"\u{10000}\":2,\"\u{1F600}\":4}"
    );
    let string = JsonValue::string("é\"\\/\n\t\u{1}\u{8}\u{c}😀\u{2028}");
    assert_eq!(
        write_json(&string, JsonWriteOptions::PRETTY_SORTED).unwrap(),
        "\"é\\\"\\\\\\/\\n\\t\\u0001\\b\\f😀\u{2028}\""
    );
    assert_eq!(write_json_pretty_sorted(&JsonValue::string("é")).unwrap(), "\"é\"");
}

#[test]
fn dates_use_reference_date_seconds() {
    assert_eq!(REFERENCE_DATE_UNIX_OFFSET, 978_307_200.0);
    assert_eq!(apple_reference_date_seconds(978_307_200.0), 0.0);
    assert_eq!(apple_reference_date_seconds(978_307_199.0), -1.0);
    let date_value = JsonValue::number_f64(123.456).unwrap();
    assert_eq!(
        write_json(&object(&[("d", date_value)]), JsonWriteOptions::COMPACT_SORTED).unwrap(),
        "{\"d\":123.456}"
    );
}

#[test]
fn pretty_writer_handles_empty_and_nested_containers() {
    let value = parse(r#"{"a":[[],[1]],"b":{"x":{}},"c":[null,{"x":2}]}"#);
    let expected = r#"{
  "a" : [
    [

    ],
    [
      1
    ]
  ],
  "b" : {
    "x" : {

    }
  },
  "c" : [
    null,
    {
      "x" : 2
    }
  ]
}"#;
    assert_eq!(write_json_pretty_sorted(&value).unwrap(), expected);
}
