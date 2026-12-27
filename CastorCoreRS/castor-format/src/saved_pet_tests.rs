//! Unit tests for the CastorPet.json reader, limits and result blob.

use super::*;
use crate::saved_pet::{decode_base64_with_limit, encode_saved_pet_with_limit};

const SMALL_MAC: &[u8] = include_bytes!("../tests/fixtures/small-mac.json");
const SMALL_WIN: &[u8] = include_bytes!("../tests/fixtures/small-win.json");
const SMALL_STD_ARILS: &[u8] = include_bytes!("../tests/fixtures/small-std.arils");
const SMALL_QUALITY_ARILS: &[u8] = include_bytes!("../tests/fixtures/small-quality.arils");

const PART_ID: &str = "F23FFF3C-746E-4B4B-9B31-1833CF9AFACE";

fn minimal_document(part: &str) -> String {
    format!(
        "{{\"document\":{{\"version\":1,\"imageName\":null,\"imageSize\":[40,50],\"parts\":[{}]}}}}",
        part
    )
}

fn part_json(overrides: &[(&str, &str)]) -> String {
    let mut fields = vec![
        ("id", format!("\"{PART_ID}\"")),
        ("kind", "\"body\"".to_string()),
        ("normalizedRect", "[[0.25,0.5],[0.5,0.25]]".to_string()),
        ("shape", "\"ellipse\"".to_string()),
        ("anchorPoint", "[0.5,0.5]".to_string()),
        ("zIndex", "0".to_string()),
    ];
    for (key, value) in overrides {
        fields.retain(|(name, _)| name != key);
        fields.push((key, (*value).to_string()));
    }
    let body = fields
        .into_iter()
        .map(|(key, value)| format!("\"{key}\":{value}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{body}}}")
}

fn doc_with_part(part: &str) -> String {
    minimal_document(part)
}

fn with_image_data(b64: &str) -> String {
    format!("{{\"imageData\":\"{b64}\"}}")
}

// ----------------------------------------------------------- fixtures ---

#[test]
fn small_mac_fixture_reads_every_field_and_encodes_a_versioned_blob() {
    let parsed = read_saved_pet(SMALL_MAC, true).expect("small-mac reads");
    assert_eq!(parsed.evasion_style, Some(EvasionStyle::Calm));
    assert_eq!(parsed.image_data.as_deref(), Some(&[9u8, 8, 7, 255, 254][..]));
    assert_eq!(
        parsed.arils_archive_data.as_deref(),
        Some(SMALL_STD_ARILS),
        "arilsArchiveData decodes to small-std.arils"
    );
    assert_eq!(parsed.quality_archive_data, None);

    let doc = parsed.document.as_ref().expect("document");
    assert_eq!(doc.version, 1);
    assert_eq!(doc.image_name.as_deref(), Some("絵/a.png"));
    assert_eq!(doc.image_size.map(f64::to_bits), [40.0f64.to_bits(), 50.0f64.to_bits()]);
    assert_eq!(doc.parts.len(), 6);
    assert_eq!(doc.parts[0].id, "F23FFF3C-746E-4B4B-9B31-1833CF9AFACE");
    assert_eq!(doc.parts[0].kind, SavedPetPartKind::Body);
    assert_eq!(doc.parts[0].shape, SavedPetShape::Ellipse);
    assert_eq!(doc.parts[1].kind, SavedPetPartKind::Head);
    assert_eq!(doc.parts[2].kind, SavedPetPartKind::Hair);
    assert_eq!(doc.parts[3].kind, SavedPetPartKind::LeftEye);
    assert_eq!(doc.parts[4].kind, SavedPetPartKind::RightEye);
    assert_eq!(doc.parts[5].kind, SavedPetPartKind::Mouth);
    assert_eq!(doc.parts[0].z_index.to_bits(), 0.0f64.to_bits());
    assert_eq!(doc.parts[5].z_index.to_bits(), 35.0f64.to_bits());
    assert_eq!(doc.parts[0].normalized_rect.x, 0.28);
    assert_eq!(doc.parts[0].anchor_point, [0.5, 0.5]);

    // PetSource semantics ignore evasionStyle, everything else is identical.
    let lenient = read_saved_pet(SMALL_MAC, false).expect("lenient small-mac reads");
    assert_eq!(lenient.evasion_style, None);
    assert_eq!(lenient.document, parsed.document);
    assert_eq!(lenient.image_data, parsed.image_data);
    assert_eq!(lenient.arils_archive_data, parsed.arils_archive_data);

    let blob = read_saved_pet_to_blob(SMALL_MAC, true).expect("blob");
    assert_eq!(&blob[..4], b"CFPJ");
    assert_eq!(u32::from_le_bytes(blob[4..8].try_into().unwrap()), 1);
    assert_eq!(u64::from_le_bytes(blob[8..16].try_into().unwrap()), SMALL_MAC.len() as u64);
    assert_eq!(encode_saved_pet(&parsed, SMALL_MAC.len()).unwrap(), blob);
    let lenient_blob = read_saved_pet_to_blob(SMALL_MAC, false).unwrap();
    assert_eq!(blob.len(), lenient_blob.len() + 4 + 4, "calm = string length + 4 bytes");
}

#[test]
fn small_win_fixture_reads_every_field() {
    let parsed = read_saved_pet(SMALL_WIN, true).expect("small-win reads");
    assert_eq!(parsed.evasion_style, None);
    assert_eq!(parsed.image_data.as_deref(), Some(&[9u8, 8][..]));
    assert_eq!(parsed.arils_archive_data, None);
    assert_eq!(parsed.quality_archive_data.as_deref(), Some(SMALL_QUALITY_ARILS));
    let doc = parsed.document.as_ref().unwrap();
    assert_eq!(doc.version, 1);
    assert_eq!(doc.image_name.as_deref(), Some("絵/a.png"));
    assert_eq!(doc.parts.len(), 6);
    assert_eq!(doc.parts[5].id, "BC79DB96-817C-4547-AAAE-DAFA656AD36F");
    assert_eq!(doc.parts[5].kind, SavedPetPartKind::Mouth);
    assert_eq!(doc.parts[5].z_index.to_bits(), 35.0f64.to_bits());
}

// ------------------------------------------------------ optional/null ---

#[test]
fn empty_null_and_unknown_top_level_fields_follow_decode_if_present() {
    let empty = read_saved_pet(b"{}", true).unwrap();
    assert_eq!(
        empty,
        SavedPet {
            document: None,
            image_data: None,
            arils_archive_data: None,
            quality_archive_data: None,
            evasion_style: None,
        }
    );
    let blob = encode_saved_pet(&empty, 2).unwrap();
    assert_eq!(blob.len(), SAVED_PET_RESULT_HEADER_LEN + 5 * 4);
    assert!(blob[SAVED_PET_RESULT_HEADER_LEN..].iter().all(|&byte| byte == 0));

    let nulls = br#"{
        "document": null, "imageData": null, "arilsArchiveData": null,
        "qualityArchiveData": null, "evasionStyle": null,
        "officialCharacterID": "x", "zzz": [1, {"a": null}]
    }"#;
    assert_eq!(read_saved_pet(nulls, true).unwrap(), empty);
    assert_eq!(read_saved_pet(nulls, false).unwrap(), empty);

    // Empty base64 is valid Data(), distinct from absent/null Data.
    let empty_data = read_saved_pet(br#"{"imageData":""}"#, true).unwrap();
    assert_eq!(empty_data.image_data, Some(Vec::new()));
    let blob = encode_saved_pet(&empty_data, 18).unwrap();
    assert_eq!(blob[SAVED_PET_RESULT_HEADER_LEN..SAVED_PET_RESULT_HEADER_LEN + 4], [0, 0, 0, 0]);
    let image_present = SAVED_PET_RESULT_HEADER_LEN + 4;
    assert_eq!(&blob[image_present..image_present + 4], &1u32.to_le_bytes());
    assert_eq!(&blob[image_present + 4..image_present + 12], &0u64.to_le_bytes());

    // imageName: missing and null are nil; empty string is non-nil.
    let missing_name = read_saved_pet(
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[]}}"#,
        true,
    )
    .unwrap();
    assert_eq!(missing_name.document.unwrap().image_name, None);
    let empty_name = read_saved_pet(
        br#"{"document":{"version":1,"imageName":"","imageSize":[1,2],"parts":[]}}"#,
        true,
    )
    .unwrap();
    assert_eq!(empty_name.document.unwrap().image_name.as_deref(), Some(""));

    // Unknown fields are ignored at every object level (even repeated ones).
    let unknown = read_saved_pet(
        br#"{"zzz":1,"zzz":2,"document":{"version":1,"imageSize":[1,2],"parts":[],
             "zzz":1,"zzz":2}}"#,
        true,
    )
    .unwrap();
    assert!(unknown.document.is_some());

    // Top-level non-objects are rejected.
    for bad in [&b""[..], b"null", b"[]", b"\"x\"", b"5", b"true"] {
        assert!(read_saved_pet(bad, true).is_err(), "{:?}", String::from_utf8_lossy(bad));
    }
}

// ---------------------------------------------------- duplicate keys ---

#[test]
fn duplicate_keys_are_rejected_for_matched_fields_everywhere() {
    let cases: &[&[u8]] = &[
        br#"{"imageData":"AQID","imageData":null}"#,
        br#"{"imageData":"AQID","imageData":"AQID"}"#,
        br#"{"arilsArchiveData":"AQID","arilsArchiveData":"AQID"}"#,
        br#"{"qualityArchiveData":null,"qualityArchiveData":"AQID"}"#,
        br#"{"document":null,"document":{"version":1,"imageSize":[1,2],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[]},"document":null}"#,
        br#"{"evasionStyle":"calm","evasionStyle":"robot"}"#,
        br#"{"evasionStyle":null,"evasionStyle":"calm"}"#,
        br#"{"document":{"version":1,"version":2,"imageSize":[1,2],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageName":null,"imageName":"a","imageSize":[1,2],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"imageSize":[3,4],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[],"parts":[]}}"#,
    ];
    for &case in cases {
        assert!(
            matches!(read_saved_pet(case, true), Err(FormatError::Malformed(_))),
            "{}",
            String::from_utf8_lossy(case)
        );
    }

    let part = part_json(&[("zIndex", "-0.0")]);
    let cases = [
        part.replacen(
            &format!("\"id\":\"{PART_ID}\""),
            &format!("\"id\":\"{PART_ID}\",\"id\":\"{PART_ID}\""),
            1,
        ),
        part.replacen("\"kind\":\"body\"", "\"kind\":\"body\",\"kind\":\"head\"", 1),
        part.replacen(
            "\"normalizedRect\":[[0.25,0.5],[0.5,0.25]]",
            "\"normalizedRect\":[[0,0],[1,1]],\"normalizedRect\":[[0,0],[1,1]]",
            1,
        ),
        part.replacen("\"shape\":\"ellipse\"", "\"shape\":\"ellipse\",\"shape\":\"rectangle\"", 1),
        part.replacen(
            "\"anchorPoint\":[0.5,0.5]",
            "\"anchorPoint\":[0.5,0.5],\"anchorPoint\":[0,1]",
            1,
        ),
        part.replacen("\"zIndex\":-0.0", "\"zIndex\":-0.0,\"zIndex\":1", 1),
    ];
    for part in cases {
        let json = doc_with_part(&part);
        assert!(read_saved_pet(json.as_bytes(), true).is_err(), "{part}");
    }

    // PetSource (lenient) ignores evasionStyle completely, including duplicates
    // and invalid values; it still rejects duplicates of fields it does read.
    for lenient_ok in [
        br#"{"evasionStyle":"alien"}"#.as_slice(),
        br#"{"evasionStyle":5}"#,
        br#"{"evasionStyle":true}"#,
        br#"{"evasionStyle":"calm","evasionStyle":"alien"}"#,
        br#"{"evasionStyle":"calm","evasionStyle":5}"#,
        br#"{"evasionStyle":null,"evasionStyle":"calm"}"#,
    ] {
        let parsed = read_saved_pet(lenient_ok, false).expect("PetSource ignores evasionStyle");
        assert_eq!(parsed.evasion_style, None);
    }
    assert!(read_saved_pet(br#"{"imageData":"AQID","imageData":"AQID"}"#, false).is_err());
    assert!(read_saved_pet(br#"{"document":{"version":1,"version":2,"imageSize":[1,2],"parts":[]}}"#, false).is_err());
}

// ------------------------------------------------------ JSON syntax ---

#[test]
fn malformed_json_and_stricter_inputs_are_rejected() {
    let mac = SMALL_MAC;
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice(mac);
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in std::str::from_utf8(mac).unwrap().encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let mut trailing_comma = mac.to_vec();
    trailing_comma.pop(); // closing brace
    trailing_comma.extend_from_slice(b",}");
    let mut trailing_nul = br#"{}"#.to_vec();
    trailing_nul.push(0);

    let bad_cases: Vec<Vec<u8>> = vec![
        b"".to_vec(),
        b"not json".to_vec(),
        bom,
        utf16,
        trailing_comma,
        trailing_nul,
        br#"{} x"#.to_vec(),
        br#"{/*x*/}"#.to_vec(),
        br#"{"imageData":"AQID",}"#.to_vec(),
        b"{\"z\":\"\x01\"}".to_vec(),
    ];
    for bad in &bad_cases {
        assert!(read_saved_pet(bad, true).is_err(), "{:?}", String::from_utf8_lossy(bad));
    }
    // Deep ignored nesting: serde_json's recursion limit rejects beyond 128
    // while Swift accepts deeper input (Rust stricter, caller falls back).
    let mut deep = String::from("{\"z\":");
    deep.push_str(&"[".repeat(200));
    deep.push_str(&"]".repeat(200));
    deep.push('}');
    assert!(matches!(
        read_saved_pet(deep.as_bytes(), true),
        Err(FormatError::Limit("json depth"))
    ));
    let mut deep600 = String::from("{\"z\":");
    deep600.push_str(&"[".repeat(600));
    deep600.push_str(&"]".repeat(600));
    deep600.push('}');
    assert!(matches!(
        read_saved_pet(deep600.as_bytes(), true),
        Err(FormatError::Limit("json depth"))
    ));
    let shallow = {
        let mut text = String::from("{\"z\":");
        text.push_str(&"[".repeat(40));
        text.push_str(&"]".repeat(40));
        text.push('}');
        text
    };
    assert!(read_saved_pet(shallow.as_bytes(), true).is_ok());
    // Brackets inside strings (even 200 of them) do not count as nesting.
    let mut long_string = String::from("{\"z\":\"");
    long_string.push_str(&"[".repeat(200));
    long_string.push_str("\\\"");
    long_string.push_str(&"{".repeat(200));
    long_string.push_str("\"}");
    assert!(read_saved_pet(long_string.as_bytes(), true).is_ok());
    // Out-of-range/underflow and zero-mantissa-with-exponent numbers are
    // rejected globally, even inside ignored values (stricter than Swift's
    // lazy skip for some unknown values, always safe because Swift falls
    // back).
    for number in ["1e999", "1e309", "1e-324", "0E5", "0.000e5", "-0.0E1"] {
        let json = format!(r#"{{"z":{number}}}"#);
        assert!(
            matches!(read_saved_pet(json.as_bytes(), true), Err(FormatError::Malformed("json number"))),
            "{number}"
        );
    }
    assert!(read_saved_pet(br#"{"z":1e+10}"#, true).is_ok());
    // Invalid UTF-8 anywhere is rejected (stricter than Swift for ignored
    // string values, which falls back to Swift).
    let mut bad_utf8 = br#"{"z":""#.to_vec();
    bad_utf8.push(0xFF);
    bad_utf8.extend_from_slice(br#""}"#);
    assert!(matches!(read_saved_pet(&bad_utf8, true), Err(FormatError::Malformed("utf8"))));

    // Unknown key values Swift tolerates (huge exponent) are rejected by
    // serde_json only if its number parser enforces range; either outcome is
    // stricter, so only matched fields below must definitely fail.
    for bad in [
        br#"{"document":5}"#.as_slice(),
        br#"{"document":{"version":1,"imageSize":[1,2]}}"#,
        br#"{"document":{"version":1,"parts":[]}}"#,
        br#"{"document":{"imageSize":[1,2],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":null}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[null]}}"#,
        br#"{"document":{"version":1,"imageSize":[1],"parts":[]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2,3],"parts":[{"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"body","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0.5,0.5],"zIndex":null}]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[{"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"body","normalizedRect":[[0,0]],"shape":"ellipse","anchorPoint":[0.5,0.5],"zIndex":0}]}}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[{"id":"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE","kind":"body","normalizedRect":[[0,0],[1,1]],"shape":"ellipse","anchorPoint":[0.5],"zIndex":0}]}}"#,
    ] {
        assert!(read_saved_pet(bad, true).is_err(), "{}", String::from_utf8_lossy(bad));
    }
}

// ---------------------------------------------------- document rules ---

#[test]
fn document_rules_match_rig_document_codable_without_validate() {
    // All kinds and shapes.
    for (kind, expected) in [
        ("head", SavedPetPartKind::Head),
        ("leftEye", SavedPetPartKind::LeftEye),
        ("rightEye", SavedPetPartKind::RightEye),
        ("mouth", SavedPetPartKind::Mouth),
        ("body", SavedPetPartKind::Body),
        ("hair", SavedPetPartKind::Hair),
    ] {
        let part = part_json(&[("kind", &format!("\"{kind}\"")), ("shape", "\"rectangle\"")]);
        let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
        assert_eq!(doc.parts[0].kind, expected);
        assert_eq!(doc.parts[0].shape, SavedPetShape::Rectangle);
    }
    for bad_kind in ["\"tail\"", "\"HEAD\"", "\"\"", "5", "null"] {
        let part = part_json(&[("kind", bad_kind)]);
        assert!(read_saved_pet(doc_with_part(&part).as_bytes(), true).is_err(), "kind {bad_kind}");
    }
    for bad_shape in ["\"circle\"", "\"Rectangle\"", "\"\"", "5", "null"] {
        let part = part_json(&[("shape", bad_shape)]);
        assert!(read_saved_pet(doc_with_part(&part).as_bytes(), true).is_err(), "shape {bad_shape}");
    }

    // UUID: Swift accepts either hex case and normalizes to uppercase; braces,
    // missing dashes, non-hex, wrong length and non-ASCII are rejected.
    for lower in [
        "f23fff3c-746e-4b4b-9b31-1833cf9aface",
        "f23FFF3c-746E-4b4B-9b31-1833Cf9aFACE",
    ] {
        let part = part_json(&[("id", &format!("\"{lower}\""))]);
        let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
        assert_eq!(doc.parts[0].id, PART_ID);
    }
    for bad_id in [
        "\"{F23FFF3C-746E-4B4B-9B31-1833CF9AFACE}\"",
        "\"F23FFF3C746E4B4B9B311833CF9AFACE\"",
        "\"G23FFF3C-746E-4B4B-9B31-1833CF9AFACE\"",
        "\"F23FFF3C-746E-4B4B-9B31-1833CF9AFAC\"",
        "\"F23FFF3C-746E-4B4B-9B31-1833CF9AFACEE\"",
        "\"Ｆ23FFF3C-746E-4B4B-9B31-1833CF9AFACE\"",
        "5",
        "null",
    ] {
        let part = part_json(&[("id", bad_id)]);
        assert!(read_saved_pet(doc_with_part(&part).as_bytes(), true).is_err(), "id {bad_id}");
    }

    // RigDocument Codable decoding does not call validate(): version 99,
    // empty parts, duplicate part ids, zero/negative sizes and out-of-unit
    // rects/anchors are accepted just as Swift's JSONDecoder accepts them.
    let weird = format!(
        r#"{{"document":{{"version":99,"imageName":"x","imageSize":[-0.5,0],
            "parts":[{p},{p}]}}}}"#,
        p = part_json(&[
            ("normalizedRect", "[[-5,-6],[-7,-8]]"),
            ("anchorPoint", "[-1,2]"),
            ("zIndex", "-1000000000"),
        ])
    );
    let parsed = read_saved_pet(weird.as_bytes(), true).unwrap();
    let doc = parsed.document.unwrap();
    assert_eq!(doc.version, 99);
    assert_eq!(doc.parts.len(), 2);
    assert_eq!(doc.parts[0].id, doc.parts[1].id);
    assert_eq!(doc.image_size, [-0.5, 0.0]);
    let rect = doc.parts[0].normalized_rect;
    assert_eq!((rect.x, rect.y, rect.width, rect.height), (-5.0, -6.0, -7.0, -8.0));
    assert_eq!(doc.parts[0].anchor_point, [-1.0, 2.0]);
    assert_eq!(doc.parts[0].z_index, -1_000_000_000.0);

    // CGSize / CGRect / CGPoint ignore extra array elements like Swift's
    // unkeyed containers, including an extra element of another JSON type.
    let extra = part_json(&[
        ("normalizedRect", "[[0.25,0.5,9],[0.5,0.25],\"ignored\"]"),
        ("anchorPoint", "[0.5,0.5,9]"),
    ]);
    let json = minimal_document(&extra).replace("[40,50]", "[40,50,99]");
    let doc = read_saved_pet(json.as_bytes(), true).unwrap().document.unwrap();
    assert_eq!(doc.image_size, [40.0, 50.0]);
    assert_eq!(doc.parts[0].anchor_point, [0.5, 0.5]);

    // Structs must be JSON objects: serde's derived struct decoder would
    // otherwise accept positional JSON arrays.
    for bad in [
        br#"{"document":[]}"#.as_slice(),
        br#"{"document":[1,null,[1,2],[]]}"#,
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[[\"F23FFF3C-746E-4B4B-9B31-1833CF9AFACE\",\"body\",[[0,0],[1,1]],\"ellipse\",[0,0],0]]}}"#,
    ] {
        assert!(read_saved_pet(bad, true).is_err(), "{}", String::from_utf8_lossy(bad));
    }

    // imageName optional null/string only.
    assert!(read_saved_pet(
        br#"{"document":{"version":1,"imageName":5,"imageSize":[1,2],"parts":[]}}"#,
        true
    )
    .is_err());
    assert!(read_saved_pet(
        br#"{"document":{"version":1,"imageSize":[1,2],"parts":[]}}"#,
        true
    )
    .is_ok());
}

// ----------------------------------------------------------- numbers ---

#[test]
fn numbers_preserve_signed_zero_and_parse_float_roundtrip() {
    // zIndex accepts integer and float JSON numbers; -0.0 and -0 keep sign bit.
    for (literal, bits) in [
        ("0", 0.0f64.to_bits()),
        ("-0", (-0.0f64).to_bits()),
        ("-0.0", (-0.0f64).to_bits()),
        ("3", 3.0f64.to_bits()),
        ("0.5", 0.5f64.to_bits()),
        ("5e-324", f64::from_bits(1).to_bits()),
        ("1.7976931348623157e308", f64::MAX.to_bits()),
    ] {
        let part = part_json(&[("zIndex", literal)]);
        let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
        assert_eq!(doc.parts[0].z_index.to_bits(), bits, "zIndex {literal}");
    }
    // Image size/rect/anchor numbers keep -0 bits.
    let part = part_json(&[
        ("normalizedRect", "[[-0.0,-0.0],[-0.0,-0.0]]"),
        ("anchorPoint", "[-0.0,-0.0]"),
    ]);
    let json = minimal_document(&part).replace("[40,50]", "[-0.0,-0.0]");
    let doc = read_saved_pet(json.as_bytes(), true).unwrap().document.unwrap();
    assert_eq!(doc.image_size.map(f64::to_bits), [(-0.0f64).to_bits(); 2]);
    let rect = doc.parts[0].normalized_rect;
    assert_eq!(
        [rect.x, rect.y, rect.width, rect.height].map(f64::to_bits),
        [(-0.0f64).to_bits(); 4]
    );
    assert_eq!(doc.parts[0].anchor_point.map(f64::to_bits), [(-0.0f64).to_bits(); 2]);

    // Version requires a JSON integer (Swift also accepts integer-valued
    // floats; Rust stricter, fallback handles those), and must fit i64.
    for bad in ["1.0", "1.5", "1e2", "9223372036854775808", "-9223372036854775809", "true", "null"] {
        let json = format!(
            r#"{{"document":{{"version":{bad},"imageSize":[1,2],"parts":[]}}}}"#
        );
        assert!(read_saved_pet(json.as_bytes(), true).is_err(), "version {bad}");
    }
    let limits = read_saved_pet(
        br#"{"document":{"version":-9223372036854775808,"imageSize":[1,2],"parts":[]}}"#,
        true,
    )
    .unwrap();
    assert_eq!(limits.document.unwrap().version, i64::MIN);
    assert!(read_saved_pet(
        br#"{"document":{"version":9223372036854775807,"imageSize":[1,2],"parts":[]}}"#,
        true
    )
    .is_ok());

    for bad in [
        "1e999", "true", "\"0\"", "null", "0E5", "0.000e5", "-0.0E1", "1e-324",
        "1e309", "1e-999", "2.4703282292062327e-324",
    ] {
        let part = part_json(&[("zIndex", bad)]);
        assert!(read_saved_pet(doc_with_part(&part).as_bytes(), true).is_err(), "zIndex {bad}");
    }
    // Subnormal nonzero values Swift accepts stay accepted.
    for (literal, bits) in [
        ("5e-324", 1u64),
        ("2.5e-324", 1u64),
        ("1e-323", 2u64),
    ] {
        let part = part_json(&[("zIndex", literal)]);
        let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
        assert_eq!(doc.parts[0].z_index.to_bits(), bits, "{literal}");
    }
    for bad in ["[1,true]", "[\"1\",2]", "null", "1"] {
        let json = format!(
            r#"{{"document":{{"version":1,"imageSize":{bad},"parts":[]}}}}"#
        );
        assert!(read_saved_pet(json.as_bytes(), true).is_err(), "imageSize {bad}");
    }

    // float_roundtrip: every decimal must match Rust's correctly-rounded
    // parser bit for bit (these are the same values Swift's JSONDecoder
    // must produce; the stress test compares thousands against Swift).
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        state
    };
    for _ in 0..200 {
        let bits = next();
        let value = f64::from_bits(bits);
        if !value.is_finite() {
            continue;
        }
        // 17 significant digits force correct rounding even without shortest.
        let literal = format!("{value:.17e}");
        let part = part_json(&[("zIndex", &literal)]);
        let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
        let expected = literal.parse::<f64>().unwrap();
        assert_eq!(doc.parts[0].z_index.to_bits(), expected.to_bits(), "{literal}");
    }
    // Long decimals from json-odd.py.
    let long = "0.1234567890123456789";
    let part = part_json(&[("zIndex", long)]);
    let doc = read_saved_pet(doc_with_part(&part).as_bytes(), true).unwrap().document.unwrap();
    assert_eq!(doc.parts[0].z_index.to_bits(), long.parse::<f64>().unwrap().to_bits());
}

// ------------------------------------------------------------ base64 ---

#[test]
fn base64_accepts_swift_valid_inputs_and_rejects_invalid_ones() {
    let ok: &[(&str, &[u8])] = &[
        ("", &[]),
        ("CQgH//4=", &[9, 8, 7, 255, 254]),
        ("AA==", &[0]),
        ("AAA=", &[0, 0]),
        ("AAAA", &[0, 0, 0]),
        ("CR==", &[0x09]), // non-zero leftover pad bits are accepted
        ("AB==", &[0x00]),
        ("//++", &[255, 255, 190]),
        ("CQgH\\/\\/4=", &[9, 8, 7, 255, 254]),
    ];
    for &(text, expected) in ok {
        // JSON-level test for unescaped forms; the `\/` case is tested via the
        // raw JSON string below because it is a JSON escape, not base64.
        if text.contains('\\') {
            continue;
        }
        let json = with_image_data(text);
        let parsed = read_saved_pet(json.as_bytes(), true).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        assert_eq!(parsed.image_data.as_deref(), Some(expected), "{text}");
    }
    // Escaped slash in JSON decodes to `/` before base64 decoding.
    let escaped = br#"{"imageData":"CQgH\/\/4="}"#;
    let parsed = read_saved_pet(escaped, true).unwrap();
    assert_eq!(parsed.image_data.as_deref(), Some(&[9u8, 8, 7, 255, 254][..]));
    // Escaped ASCII in the JSON string is accepted like Swift.
    let unicode_escaped = br#"{"imageData":"\u0041AAA"}"#;
    assert_eq!(read_saved_pet(unicode_escaped, true).unwrap().image_data.as_deref(), Some(&[0u8, 0, 0][..]));
    // `\/` accepted for any base64 slash.
    let slash = br#"{"imageData":"\/\/++"}"#;
    assert_eq!(read_saved_pet(slash, true).unwrap().image_data.as_deref(), Some(&[255u8, 255, 190][..]));

    let bad = [
        "CQgH//4",     // missing padding (needs =)
        "CQ",          // missing padding
        "CQ=",         // length not multiple of 4
        "AA",          // missing padding
        "AAA",         // missing padding
        "A",           // too short
        "_-__",        // base64url alphabet
        "-AAA",
        "_AAA",
        "CQgH//4=\\n", // JSON escape -> newline character
        "CQgH\\n//4=",
        "CQgH\\r\\n//4=",
        "CQgH\\t//4=",
        "CQ gH//4=",
        "AA=A",
        "A=AA",
        "AAAA=",
        "AAAA==",
        "====",
        "A===",
        "=",
        "AA=",
        "AAAAA",
        "QUJD\u{00e9}",
        ".AAA",
        "AA%3D",
    ];
    for &text in &bad {
        let json = with_image_data(text);
        assert!(read_saved_pet(json.as_bytes(), true).is_err(), "{text}");
    }
    // Non-string base64 fails.
    for raw in [&br#"{"imageData":5}"#[..], br#"{"imageData":true}"#, br#"{"imageData":[]}"#, br#"{"imageData":{}}"#] {
        assert!(read_saved_pet(raw, true).is_err());
    }
    // PetSource lenient mode uses the same base64 rules for matched fields.
    assert!(read_saved_pet(br#"{"imageData":"CQ"}"#, false).is_err());
    assert_eq!(
        read_saved_pet(br#"{"imageData":"CR=="}"#, false).unwrap().image_data,
        Some(vec![0x09])
    );
}

// ------------------------------------------------------ evasion style ---

#[test]
fn evasion_style_is_strict_for_mac_and_ignored_for_pet_source() {
    for (raw, expected) in [
        ("cute", EvasionStyle::Cute),
        ("calm", EvasionStyle::Calm),
        ("cool", EvasionStyle::Cool),
        ("proud", EvasionStyle::Proud),
        ("robot", EvasionStyle::Robot),
    ] {
        let json = format!(r#"{{"evasionStyle":"{raw}"}}"#);
        let strict = read_saved_pet(json.as_bytes(), true).unwrap();
        assert_eq!(strict.evasion_style, Some(expected), "{raw}");
        assert_eq!(expected.as_str(), raw);
        let lenient = read_saved_pet(json.as_bytes(), false).unwrap();
        assert_eq!(lenient.evasion_style, None);
    }
    for bad in [
        br#"{"evasionStyle":"alien"}"#.as_slice(),
        br#"{"evasionStyle":""}"#,
        br#"{"evasionStyle":"Calm"}"#,
        br#"{"evasionStyle":5}"#,
        br#"{"evasionStyle":true}"#,
        br#"{"evasionStyle":[]}"#,
        br#"{"evasionStyle":{}}"#,
    ] {
        assert!(
            matches!(read_saved_pet(bad, true), Err(FormatError::Malformed(_))),
            "{}",
            String::from_utf8_lossy(bad)
        );
        let parsed = read_saved_pet(bad, false).expect("PetSource ignores evasionStyle");
        assert_eq!(parsed.evasion_style, None);
    }
    // Valid evasionStyle still rejects invalid matched fields in lenient mode.
    assert!(read_saved_pet(br#"{"evasionStyle":"calm","imageData":"CQ"}"#, false).is_err());
}

// ------------------------------------------------------------ limits ---

#[test]
fn input_output_data_and_part_limits_are_enforced() {
    assert!(matches!(
        check_input_len(MAX_INPUT_BYTES + 1),
        Err(FormatError::Limit("input bytes"))
    ));
    assert!(check_input_len(MAX_INPUT_BYTES).is_ok());

    // Small-limit unit test of the output-size budget and base64 decoded cap.
    let parsed = read_saved_pet(SMALL_MAC, true).unwrap();
    let blob = encode_saved_pet(&parsed, SMALL_MAC.len()).unwrap();
    assert!(matches!(
        encode_saved_pet_with_limit(&parsed, SMALL_MAC.len(), blob.len() - 1),
        Err(FormatError::Limit("result size"))
    ));
    assert_eq!(
        encode_saved_pet_with_limit(&parsed, SMALL_MAC.len(), blob.len()).unwrap(),
        blob
    );
    assert!(matches!(
        decode_base64_with_limit("AAAAAAA=", 4),
        Err(FormatError::Limit("data bytes"))
    ));
    assert_eq!(decode_base64_with_limit("AAAAAAA=", 5).unwrap(), vec![0, 0, 0, 0, 0]);

    // Collection count limit: MAX_SAVED_PET_PARTS + 1 minimal parts fail with
    // a Limit, while the same JSON document shape with a normal count works.
    let part = part_json(&[]);
    let mut json = String::from(r#"{"document":{"version":1,"imageSize":[1,2],"parts":["#);
    for index in 0..=MAX_SAVED_PET_PARTS {
        if index > 0 {
            json.push(',');
        }
        json.push_str(&part);
    }
    json.push_str("]}}");
    assert!(matches!(
        read_saved_pet(json.as_bytes(), true),
        Err(FormatError::Limit("parts"))
    ));
    // And a base64 data string over the 192 MiB decoded cap is rejected by
    // the decoder limit path (tested with the small-limit helper above).
    assert_eq!(MAX_SAVED_PET_DATA_BYTES, 192 * 1024 * 1024);
    assert_eq!(MAX_SAVED_PET_RESULT_BYTES, 256 * 1024 * 1024);
    assert_eq!(MAX_SAVED_PET_JSON_DEPTH, 128);
    assert_eq!(SAVED_PET_RESULT_MAGIC, *b"CFPJ");
}
