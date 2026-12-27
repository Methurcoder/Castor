//! Unit tests for the plist reader, model decoder, limits and result blob.

use super::*;
use crate::decode::Budget;

// ------------------------------------------------------- fixtures ---

const SMALL_STD: &[u8] = include_bytes!("../tests/fixtures/small-std.arils");
const SMALL_QUALITY: &[u8] = include_bytes!("../tests/fixtures/small-quality.arils");
const STD_NO_PARENT: &[u8] = include_bytes!("../tests/fixtures/small-std-no-parent.arils");
const STD_NO_DEPTHS: &[u8] = include_bytes!("../tests/fixtures/small-std-no-depths.arils");
const STD_NO_PHYSICS: &[u8] = include_bytes!("../tests/fixtures/small-std-no-physics.arils");
const STD_NO_LIMITS: &[u8] = include_bytes!("../tests/fixtures/small-std-no-limits.arils");
const STD_LEGACY_ALL: &[u8] = include_bytes!("../tests/fixtures/small-std-legacy-all.arils");
const STD_NECK: &[u8] = include_bytes!("../tests/fixtures/small-std-neck-foreground.arils");
const STD_LIMITS_SPECIAL: &[u8] = include_bytes!("../tests/fixtures/small-std-limits-special.arils");
const STD_NEGATIVE_RECT: &[u8] = include_bytes!("../tests/fixtures/small-std-negative-rect.arils");
const STD_EXTRA_UNKNOWN: &[u8] = include_bytes!("../tests/fixtures/small-std-extra-unknown.arils");
const QUALITY_NO_PREFERRED: &[u8] = include_bytes!("../tests/fixtures/small-quality-no-preferred.arils");
const QUALITY_EXPRESSION: &[u8] =
    include_bytes!("../tests/fixtures/small-quality-expression-confidence.arils");
const QUALITY_LEGACY: &[u8] = include_bytes!("../tests/fixtures/small-quality-legacy-all.arils");
const QUALITY_BOTH: &[u8] = include_bytes!("../tests/fixtures/small-quality-both-confidences.arils");
const QUALITY_WEIRD: &[u8] = include_bytes!("../tests/fixtures/small-quality-weird.arils");

// ------------------------------------------------- binary plist builder ---

#[derive(Clone, Debug)]
enum Obj {
    Bool(bool),
    Int(i64),
    F32(f32),
    F64(f64),
    Ascii(String),
    Utf16(String),
    Data(Vec<u8>),
    Array(Vec<usize>),
    Dict(Vec<(usize, usize)>),
    Raw(Vec<u8>),
}

fn encode_count(high: u8, count: usize, out: &mut Vec<u8>) {
    if count < 15 {
        out.push(high | count as u8);
    } else {
        out.push(high | 0x0f);
        encode_int(count as i64, out);
    }
}

fn encode_int(value: i64, out: &mut Vec<u8>) {
    if (0..=0xff).contains(&value) {
        out.push(0x10);
        out.push(value as u8);
    } else if (0..=0xffff).contains(&value) {
        out.push(0x11);
        out.extend_from_slice(&(value as u16).to_be_bytes());
    } else if (0..=0xffff_ffff).contains(&value) {
        out.push(0x12);
        out.extend_from_slice(&(value as u32).to_be_bytes());
    } else {
        out.push(0x13);
        out.extend_from_slice(&(value as u64).to_be_bytes());
    }
}

impl Obj {
    fn encode(&self, rsz: usize, out: &mut Vec<u8>) {
        match self {
            Obj::Bool(true) => out.push(0x09),
            Obj::Bool(false) => out.push(0x08),
            Obj::Int(value) => encode_int(*value, out),
            Obj::F32(value) => {
                out.push(0x22);
                out.extend_from_slice(&value.to_bits().to_be_bytes());
            }
            Obj::F64(value) => {
                out.push(0x23);
                out.extend_from_slice(&value.to_bits().to_be_bytes());
            }
            Obj::Ascii(text) => {
                assert!(text.is_ascii());
                encode_count(0x50, text.len(), out);
                out.extend_from_slice(text.as_bytes());
            }
            Obj::Utf16(text) => {
                let units: Vec<u16> = text.encode_utf16().collect();
                encode_count(0x60, units.len(), out);
                for unit in units {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
            }
            Obj::Data(bytes) => {
                encode_count(0x40, bytes.len(), out);
                out.extend_from_slice(bytes);
            }
            Obj::Array(refs) => {
                encode_count(0xa0, refs.len(), out);
                for &index in refs {
                    out.extend_from_slice(&(index as u64).to_be_bytes()[8 - rsz..]);
                }
            }
            Obj::Dict(entries) => {
                encode_count(0xd0, entries.len(), out);
                for &(key, _) in entries {
                    out.extend_from_slice(&(key as u64).to_be_bytes()[8 - rsz..]);
                }
                for &(_, value) in entries {
                    out.extend_from_slice(&(value as u64).to_be_bytes()[8 - rsz..]);
                }
            }
            Obj::Raw(bytes) => out.extend_from_slice(bytes),
        }
    }
}

struct Pl {
    objects: Vec<Obj>,
    top: usize,
    rsz: usize,
}

impl Pl {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
            top: 0,
            rsz: 4,
        }
    }

    fn add(&mut self, object: Obj) -> usize {
        let index = self.objects.len();
        self.objects.push(object);
        index
    }

    fn ascii(&mut self, text: &str) -> usize {
        self.add(Obj::Ascii(text.to_string()))
    }

    fn int(&mut self, value: i64) -> usize {
        self.add(Obj::Int(value))
    }

    fn f32(&mut self, value: f32) -> usize {
        self.add(Obj::F32(value))
    }

    fn f64(&mut self, value: f64) -> usize {
        self.add(Obj::F64(value))
    }

    fn array(&mut self, items: Vec<usize>) -> usize {
        self.add(Obj::Array(items))
    }

    fn dict(&mut self, pairs: Vec<(&str, usize)>) -> usize {
        let mut entries = Vec::with_capacity(pairs.len());
        for (key, value) in pairs {
            let key = self.ascii(key);
            entries.push((key, value));
        }
        self.add(Obj::Dict(entries))
    }

    fn dict_pos(&self, dict: usize, key: &str) -> Option<usize> {
        match self.objects.get(dict) {
            Some(Obj::Dict(entries)) => entries.iter().position(|(k, _)| {
                matches!(self.objects.get(*k), Some(Obj::Ascii(text)) if text == key)
            }),
            _ => None,
        }
    }

    fn dict_set(&mut self, dict: usize, key: &str, value: usize) {
        match self.dict_pos(dict, key) {
            Some(pos) => match &mut self.objects[dict] {
                Obj::Dict(entries) => entries[pos].1 = value,
                _ => unreachable!(),
            },
            None => {
                let key = self.ascii(key);
                match &mut self.objects[dict] {
                    Obj::Dict(entries) => entries.push((key, value)),
                    _ => panic!("not a dict"),
                }
            }
        }
    }

    fn dict_remove(&mut self, dict: usize, key: &str) {
        if let Some(pos) = self.dict_pos(dict, key) {
            if let Obj::Dict(entries) = &mut self.objects[dict] {
                entries.remove(pos);
            }
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut data = b"bplist00".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for object in &self.objects {
            offsets.push(data.len());
            object.encode(self.rsz, &mut data);
        }
        let table_offset = data.len();
        for offset in &offsets {
            data.extend_from_slice(&(*offset as u64).to_be_bytes()[4..]);
        }
        let mut trailer = [0u8; 32];
        trailer[6] = 4; // offset size
        trailer[7] = self.rsz as u8;
        trailer[8..16].copy_from_slice(&(self.objects.len() as u64).to_be_bytes());
        trailer[16..24].copy_from_slice(&(self.top as u64).to_be_bytes());
        trailer[24..32].copy_from_slice(&(table_offset as u64).to_be_bytes());
        data.extend_from_slice(&trailer);
        data
    }
}

struct ArchiveIds {
    archive: usize,
    part: usize,
    mesh: usize,
    deformations: usize,
    vertices: usize,
    depths: usize,
    indices: usize,
    textures: usize,
}

fn add_archive(pl: &mut Pl, id: &str) -> ArchiveIds {
    let zero_f64 = pl.f64(0.0);
    let ten_f64 = pl.f64(10.0);
    let point_zero = pl.array(vec![zero_f64, zero_f64]);
    let size_ten = pl.array(vec![ten_f64, ten_f64]);
    let rect = pl.array(vec![point_zero, size_ten]);

    let half = pl.f32(0.5);
    let pivot = pl.array(vec![half, half]);
    let zero_f32 = pl.f32(0.0);
    let vertex0 = pl.array(vec![zero_f32, zero_f32]);
    let vertices = pl.array(vec![vertex0]);
    let depth0 = pl.f32(0.0);
    let depths = pl.array(vec![depth0]);
    let uv0 = pl.array(vec![zero_f32, zero_f32]);
    let uvs = pl.array(vec![uv0]);
    let index0 = pl.int(0);
    let indices = pl.array(vec![index0, index0, index0]);
    let columns = pl.int(1);
    let rows = pl.int(1);
    let mesh = pl.dict(vec![
        ("vertices", vertices),
        ("depths", depths),
        ("uvs", uvs),
        ("indices", indices),
        ("columns", columns),
        ("rows", rows),
    ]);

    let id_obj = pl.ascii(id);
    let kind = pl.ascii("body");
    let z_order = pl.int(0);
    let opacity = pl.f32(1.0);
    let deformations = pl.array(vec![]);
    let part = pl.dict(vec![
        ("id", id_obj),
        ("kind", kind),
        ("rect", rect),
        ("pivot", pivot),
        ("zOrder", z_order),
        ("opacity", opacity),
        ("mesh", mesh),
        ("deformations", deformations),
    ]);

    let parts = pl.array(vec![part]);
    let parameters = pl.array(vec![]);
    let format_version = pl.int(3);
    let width = pl.int(10);
    let height = pl.int(10);
    let rig = pl.dict(vec![
        ("formatVersion", format_version),
        ("imageWidth", width),
        ("imageHeight", height),
        ("parts", parts),
        ("parameters", parameters),
    ]);

    let texture_data = pl.add(Obj::Data(vec![1, 2, 3, 4]));
    let texture_name = pl.ascii(id);
    let textures = pl.add(Obj::Dict(vec![(texture_name, texture_data)]));
    let archive = pl.dict(vec![("rig", rig), ("texturePNGs", textures)]);

    ArchiveIds {
        archive,
        part,
        mesh,
        deformations,
        vertices,
        depths,
        indices,
        textures,
    }
}

struct Built {
    pl: Pl,
    ids: ArchiveIds,
}

impl Built {
    fn top(&self) -> usize {
        self.ids.archive
    }
}

fn build_std() -> Built {
    let mut pl = Pl::new();
    let ids = add_archive(&mut pl, "body");
    pl.top = ids.archive;
    Built { pl, ids }
}

fn add_quality(
    pl: &mut Pl,
) -> (usize, ArchiveIds, ArchiveIds, usize /*assessment*/, usize /*warnings*/) {
    let front = add_archive(pl, "frontBody");
    let side = add_archive(pl, "sideBody");
    let format_version = pl.int(1);
    let side_direction = pl.ascii("left");
    let half = pl.f32(0.5);
    let neck = pl.array(vec![half, half]);
    let side_scale = pl.f32(1.0);
    let registration = pl.dict(vec![
        ("frontNeck", neck),
        ("sideNeck", neck),
        ("sideScale", side_scale),
    ]);
    let same = pl.f32(0.8);
    let readable = pl.f32(0.6);
    let warnings = pl.array(vec![]);
    let assessment = pl.dict(vec![
        ("sameCharacterConfidence", same),
        ("faceReadabilityConfidence", readable),
        ("warnings", warnings),
    ]);
    let top = pl.dict(vec![
        ("formatVersion", format_version),
        ("front", front.archive),
        ("side", side.archive),
        ("sideDirection", side_direction),
        ("registration", registration),
        ("assessment", assessment),
    ]);
    pl.top = top;
    (top, front, side, assessment, warnings)
}

fn parse(data: &[u8]) -> Result<ParsedArchive, FormatError> {
    read_archive(data)
}

fn single(archive: ParsedArchive) -> AvatarArchive {
    match archive.contents {
        ArchiveContents::Single(archive) => archive,
        ArchiveContents::Quality(_) => panic!("expected single archive"),
    }
}

fn quality(archive: ParsedArchive) -> QualityAvatarArchive {
    match archive.contents {
        ArchiveContents::Quality(quality) => quality,
        ArchiveContents::Single(_) => panic!("expected quality archive"),
    }
}

#[track_caller]
fn assert_malformed(result: Result<ParsedArchive, FormatError>) {
    match result {
        Err(FormatError::Malformed(_)) => {}
        other => panic!("expected Malformed, got {other:?}"),
    }
}

#[track_caller]
fn assert_limit(result: Result<ParsedArchive, FormatError>) {
    match result {
        Err(FormatError::Limit(_)) => {}
        other => panic!("expected Limit, got {other:?}"),
    }
}

// ------------------------------------------------------------- valid ---

#[test]
fn small_standard_fixture_reads_every_field() {
    let parsed = parse(SMALL_STD).expect("small std parses");
    assert_eq!(parsed.kind(), ArchiveKind::Single);
    let archive = single(parsed);
    let rig = &archive.rig;
    assert_eq!(rig.format_version, 3);
    assert_eq!(rig.image_width, 40);
    assert_eq!(rig.image_height, 50);
    assert_eq!(rig.parts.len(), 2);
    let body = &rig.parts[0];
    assert_eq!(body.id, "体");
    assert_eq!(body.kind, PartKind::Body);
    assert_eq!(body.parent_id, None);
    assert_eq!(body.rect.x, 1.5);
    assert_eq!(body.rect.width, 30.0);
    assert_eq!(body.pivot, [0.5, 0.5]);
    assert_eq!(body.z_order, -1);
    assert_eq!(body.opacity, 1.0);
    assert_eq!(body.mesh.vertices.len(), 4);
    assert_eq!(body.mesh.depths, vec![0.0; 4]);
    assert_eq!(body.mesh.uvs.len(), 4);
    assert_eq!(body.mesh.indices, vec![0, 2, 1, 1, 2, 3]);
    assert_eq!(body.mesh.columns, 1);
    assert_eq!(body.mesh.rows, 1);
    assert_eq!(body.deformations.len(), 8);
    match &body.deformations[0] {
        DeformationOp::Translate {
            parameter,
            gain_x,
            gain_y,
        } => {
            assert_eq!(parameter, "angleX");
            assert_eq!(gain_x.to_bits(), 0.1f32.to_bits());
            assert_eq!(gain_y.to_bits(), (-0.2f32).to_bits());
        }
        other => panic!("unexpected op {other:?}"),
    }
    match &body.deformations[7] {
        DeformationOp::ClothPinch(pinch) => {
            assert_eq!(pinch.held_x, "clothGrab.hem");
            assert_eq!(pinch.radius, 12.0);
            assert_eq!(pinch.gather, [0.2, 0.3]);
            assert_eq!(pinch.reach, [4.0, 5.0]);
            assert_eq!(pinch.freedom, vec![0.0, 0.5, 1.0, 0.25]);
        }
        other => panic!("unexpected op {other:?}"),
    }
    let head = &rig.parts[1];
    assert_eq!(head.id, "head");
    assert_eq!(head.kind, PartKind::Head);
    assert_eq!(head.parent_id.as_deref(), Some("体"));
    assert_eq!(head.z_order, 2);
    assert_eq!(head.opacity, 0.5);
    assert_eq!(rig.parameters.len(), 2);
    assert_eq!(rig.parameters[0].id, "angleX");
    assert_eq!(rig.parameters[0].minimum, -30.0);
    assert_eq!(rig.parameters[1].id, "eyeLeftOpen");
    assert_eq!(rig.parameters[1].maximum.to_bits(), 1.2f32.to_bits());
    assert_eq!(rig.physics.channels.len(), 1);
    assert_eq!(rig.physics.channels[0].output, "hairFrontSway");
    assert_eq!(rig.physics.channels[0].frequency.to_bits(), 1.6f32.to_bits());
    assert_eq!(rig.validated_pose_limits, ValidatedPoseLimits::LEGACY_DEFAULT);
    assert_eq!(archive.textures.len(), 2);
    // UTF-8 byte order: "head" before "体".
    assert_eq!(archive.textures[0].name, "head");
    assert_eq!(archive.textures[1].name, "体");
    for texture in &archive.textures {
        let slice = &SMALL_STD[texture.offset..texture.offset + texture.length];
        if texture.name == "head" {
            assert_eq!(slice, [5]);
        } else {
            assert_eq!(slice, [1, 2, 3, 4]);
        }
    }
}

#[test]
fn quality_fixture_reads_both_views_and_metadata() {
    let parsed = parse(SMALL_QUALITY).expect("small quality parses");
    assert_eq!(parsed.kind(), ArchiveKind::Quality);
    let q = quality(parsed);
    assert_eq!(q.format_version, 1);
    assert_eq!(q.side_direction, QualitySideDirection::Left);
    assert_eq!(q.registration.front_neck, [0.4125, 0.685]);
    assert_eq!(q.registration.side_neck, [0.4125, 0.685]);
    assert_eq!(q.registration.side_scale, 1.0);
    assert_eq!(q.assessment.same_character_confidence.to_bits(), 0.8f32.to_bits());
    assert_eq!(
        q.assessment.face_readability_confidence.to_bits(),
        0.6f32.to_bits()
    );
    assert_eq!(q.assessment.warnings.len(), 2);
    match &q.assessment.warnings[0] {
        QualityPairWarning::ExpressionNotReliable { confidence } => {
            assert_eq!(confidence.to_bits(), 0.4f32.to_bits());
        }
        other => panic!("unexpected warning {other:?}"),
    }
    match &q.assessment.warnings[1] {
        QualityPairWarning::PossibleDifferentCharacter {
            file_name,
            probability,
        } => {
            assert_eq!(file_name, "横.png");
            assert_eq!(probability.to_bits(), 0.7f32.to_bits());
        }
        other => panic!("unexpected warning {other:?}"),
    }
    assert_eq!(q.preferred_presentation_mode, QualityPresentationMode::ThreeD);
    assert_eq!(q.front.rig.parts[0].id, "体");
    assert_eq!(q.side.rig.parts[0].id, "体");
}

#[test]
fn all_fixtures_parse_and_encode_to_blob() {
    let fixtures: [(&str, &[u8], ArchiveKind); 16] = [
        ("small-std", SMALL_STD, ArchiveKind::Single),
        ("small-quality", SMALL_QUALITY, ArchiveKind::Quality),
        ("std-no-parent", STD_NO_PARENT, ArchiveKind::Single),
        ("std-no-depths", STD_NO_DEPTHS, ArchiveKind::Single),
        ("std-no-physics", STD_NO_PHYSICS, ArchiveKind::Single),
        ("std-no-limits", STD_NO_LIMITS, ArchiveKind::Single),
        ("std-legacy-all", STD_LEGACY_ALL, ArchiveKind::Single),
        ("std-neck", STD_NECK, ArchiveKind::Single),
        ("std-limits-special", STD_LIMITS_SPECIAL, ArchiveKind::Single),
        ("std-negative-rect", STD_NEGATIVE_RECT, ArchiveKind::Single),
        ("std-extra-unknown", STD_EXTRA_UNKNOWN, ArchiveKind::Single),
        ("quality-no-preferred", QUALITY_NO_PREFERRED, ArchiveKind::Quality),
        ("quality-expression", QUALITY_EXPRESSION, ArchiveKind::Quality),
        ("quality-legacy", QUALITY_LEGACY, ArchiveKind::Quality),
        ("quality-both", QUALITY_BOTH, ArchiveKind::Quality),
        ("quality-weird", QUALITY_WEIRD, ArchiveKind::Quality),
    ];
    for (name, data, kind) in fixtures {
        let parsed = parse(data).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(parsed.kind(), kind, "{name}");
        let blob = encode_result(&parsed, data.len()).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(blob.len() > RESULT_HEADER_LEN, "{name}");
        assert_eq!(&blob[..4], &RESULT_MAGIC, "{name}");
        assert_eq!(u32::from_le_bytes(blob[4..8].try_into().unwrap()), RESULT_VERSION);
        let expected_kind = match kind {
            ArchiveKind::Single => RESULT_KIND_SINGLE,
            ArchiveKind::Quality => RESULT_KIND_QUALITY,
        };
        assert_eq!(u32::from_le_bytes(blob[8..12].try_into().unwrap()), expected_kind);
        assert_eq!(
            u64::from_le_bytes(blob[12..20].try_into().unwrap()),
            data.len() as u64
        );
    }
}

#[test]
fn result_blob_does_not_copy_texture_bytes_and_is_deterministic() {
    let built = build_std();
    let data = built.pl.encode();
    let parsed = parse(&data).expect("minimal archive parses");
    let blob = encode_result(&parsed, data.len()).expect("encodes");
    let archive = single(parsed);
    assert_eq!(archive.textures.len(), 1);
    let texture = &archive.textures[0];
    assert_eq!(&data[texture.offset..texture.offset + texture.length], &[1, 2, 3, 4]);
    assert!(blob.len() < data.len());
    let second = encode_result(&read_archive(&data).unwrap(), data.len()).unwrap();
    assert_eq!(blob, second);
}

#[test]
fn missing_optional_fields_use_swift_defaults() {
    let no_parent = single(parse(STD_NO_PARENT).unwrap());
    assert!(no_parent.rig.parts.iter().all(|part| part.parent_id.is_none()));

    let no_depths = single(parse(STD_NO_DEPTHS).unwrap());
    for part in &no_depths.rig.parts {
        assert_eq!(part.mesh.depths.len(), part.mesh.vertices.len());
        assert!(part.mesh.depths.iter().all(|depth| *depth == 0.0));
    }

    let no_physics = single(parse(STD_NO_PHYSICS).unwrap());
    assert!(no_physics.rig.physics.channels.is_empty());

    let no_limits = single(parse(STD_NO_LIMITS).unwrap());
    assert_eq!(no_limits.rig.validated_pose_limits, ValidatedPoseLimits::LEGACY_DEFAULT);

    let legacy = single(parse(STD_LEGACY_ALL).unwrap());
    assert!(legacy.rig.parts.iter().all(|part| part.parent_id.is_none()));
    assert!(legacy.rig.physics.channels.is_empty());
    assert_eq!(legacy.rig.validated_pose_limits, ValidatedPoseLimits::LEGACY_DEFAULT);
    assert!(legacy
        .rig
        .parts
        .iter()
        .all(|part| part.mesh.depths.iter().all(|depth| *depth == 0.0)));

    let no_preferred = quality(parse(QUALITY_NO_PREFERRED).unwrap());
    assert_eq!(no_preferred.preferred_presentation_mode, QualityPresentationMode::TwoD);

    let old_expression = quality(parse(QUALITY_EXPRESSION).unwrap());
    assert_eq!(old_expression.assessment.face_readability_confidence.to_bits(), 0.6f32.to_bits());

    let both = quality(parse(QUALITY_BOTH).unwrap());
    assert_eq!(both.assessment.face_readability_confidence.to_bits(), 0.6f32.to_bits());

    let legacy_quality = quality(parse(QUALITY_LEGACY).unwrap());
    assert_eq!(legacy_quality.preferred_presentation_mode, QualityPresentationMode::TwoD);
    assert_eq!(legacy_quality.assessment.face_readability_confidence.to_bits(), 0.6f32.to_bits());
}

#[test]
fn old_neck_foreground_part_and_texture_are_retained() {
    let archive = single(parse(STD_NECK).unwrap());
    let neck = archive
        .rig
        .parts
        .iter()
        .find(|part| part.id == "neckForeground")
        .expect("old neckForeground part is kept at read time");
    assert_eq!(neck.kind, PartKind::Accessory);
    let texture = archive
        .textures
        .iter()
        .find(|texture| texture.name == "neckForeground")
        .expect("neckForeground texture is kept");
    assert_eq!(&STD_NECK[texture.offset..texture.offset + texture.length], &[9, 8, 7, 6, 5]);
}

#[test]
fn limits_sanitization_matches_swift_bit_for_bit() {
    let archive = single(parse(STD_LIMITS_SPECIAL).unwrap());
    let limits = archive.rig.validated_pose_limits;
    assert_eq!(limits.minimum_yaw_degrees.to_bits(), (-0.0f32).to_bits());
    assert_eq!(limits.maximum_yaw_degrees.to_bits(), 0.0f32.to_bits());
    assert_eq!(limits.minimum_pitch_degrees.to_bits(), 0.0f32.to_bits());
    assert_eq!(limits.maximum_pitch_degrees.to_bits(), 0.0f32.to_bits());

    let unit = ValidatedPoseLimits::new(f32::NEG_INFINITY, f32::INFINITY, -0.0, 5.0);
    assert_eq!(unit.minimum_yaw_degrees.to_bits(), 0.0f32.to_bits());
    assert_eq!(unit.maximum_yaw_degrees.to_bits(), 0.0f32.to_bits());
    assert_eq!(unit.minimum_pitch_degrees.to_bits(), (-0.0f32).to_bits());
    assert_eq!(unit.maximum_pitch_degrees.to_bits(), 5.0f32.to_bits());
    let inverted = ValidatedPoseLimits::new(9.0, -9.0, 4.0, -4.0);
    assert_eq!(inverted.minimum_yaw_degrees, 0.0);
    assert_eq!(inverted.maximum_yaw_degrees, 0.0);
    assert_eq!(inverted.minimum_pitch_degrees, 0.0);
    assert_eq!(inverted.maximum_pitch_degrees, 0.0);
}

#[test]
fn negative_rect_nan_opacity_and_unknown_version_are_preserved() {
    let archive = single(parse(STD_NEGATIVE_RECT).unwrap());
    assert_eq!(archive.rig.format_version, 99);
    assert_eq!(archive.rig.image_width, -5);
    let part = &archive.rig.parts[0];
    assert_eq!(part.rect.width, -30.0);
    assert_eq!(part.rect.height, -40.0);
    assert!(part.opacity.is_nan());
    assert!(encode_result(&read_archive(STD_NEGATIVE_RECT).unwrap(), STD_NEGATIVE_RECT.len()).is_ok());
}

#[test]
fn unknown_fields_are_ignored_but_validated() {
    let archive = single(parse(STD_EXTRA_UNKNOWN).unwrap());
    assert_eq!(archive.rig.parts.len(), 2);

    let mut built = build_std();
    let boolean = built.pl.add(Obj::Bool(true));
    built.pl.dict_set(built.top(), "extraBool", boolean);
    let data = built.pl.encode();
    assert!(parse(&data).is_ok());

    let mut built = build_std();
    let null = built.pl.add(Obj::Raw(vec![0x00]));
    built.pl.dict_set(built.top(), "extraNull", null);
    assert_malformed(parse(&built.pl.encode()));
}

// -------------------------------------------------- plist strictness ---

#[test]
fn unreachable_corrupt_object_is_rejected() {
    let mut built = build_std();
    built.pl.add(Obj::Raw(vec![0x00]));
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    built.pl.add(Obj::Raw(vec![0x0f]));
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    built.pl.add(Obj::Raw(vec![0x14; 17]));
    assert_malformed(parse(&built.pl.encode()));

    // Unknown keys' nested values are validated structurally too.
    let mut built = build_std();
    let valid = built.pl.int(1);
    let nested = built.pl.array(vec![valid]);
    built.pl.dict_set(built.top(), "extraNested", nested);
    assert!(parse(&built.pl.encode()).is_ok());
}

#[test]
fn cycles_and_self_references_are_rejected_everywhere() {
    let mut built = build_std();
    let cycle = built.pl.objects.len();
    built.pl.objects.push(Obj::Raw(vec![]));
    built.pl.objects[cycle] = Obj::Array(vec![cycle]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let cycle = built.pl.objects.len();
    built.pl.objects.push(Obj::Raw(vec![]));
    let key = built.pl.ascii("self");
    built.pl.objects[cycle] = Obj::Dict(vec![(key, cycle)]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let a = built.pl.objects.len();
    let b = a + 1;
    built.pl.objects.push(Obj::Raw(vec![]));
    built.pl.objects.push(Obj::Raw(vec![]));
    built.pl.objects[a] = Obj::Array(vec![b]);
    built.pl.objects[b] = Obj::Array(vec![a]);
    built.pl.dict_set(built.top(), "cycle", a);
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn shared_dag_objects_are_accepted() {
    let mut built = build_std();
    let shared = built.pl.array(vec![]);
    let holder = built.pl.array(vec![shared, shared]);
    built.pl.dict_set(built.top(), "shared", holder);
    let parsed = parse(&built.pl.encode()).expect("shared references are a DAG, not a cycle");
    assert_eq!(single(parsed).rig.parts.len(), 1);
}

#[test]
fn duplicate_dict_keys_are_rejected() {
    let mut built = build_std();
    let value = built.pl.int(1);
    let key = built.pl.ascii("dup");
    let top = built.top();
    if let Obj::Dict(entries) = &mut built.pl.objects[top] {
        entries.push((key, value));
        entries.push((key, value));
    }
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn null_marker_and_null_strings_are_rejected() {
    let mut built = build_std();
    let null_string = built.pl.ascii("$null");
    built.pl.dict_set(built.ids.part, "id", null_string);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let null_string = built.pl.ascii("$null");
    built.pl.dict_set(built.ids.part, "parentID", null_string);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let value = built.pl.int(1);
    let null_key = built.pl.ascii("$null");
    let top = built.top();
    if let Obj::Dict(entries) = &mut built.pl.objects[top] {
        entries.push((null_key, value));
    }
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let null_string = built.pl.ascii("$null");
    built.pl.dict_set(built.top(), "unknownNullString", null_string);
    assert!(parse(&built.pl.encode()).is_ok());
}

#[test]
fn float_field_requires_exactly_representable_double_or_real32() {
    for value in [0.5f64, 1.5, -0.0, 16777216.0, f64::INFINITY, f64::NEG_INFINITY] {
        let mut built = build_std();
        let real = built.pl.f64(value);
        built.pl.dict_set(built.ids.part, "opacity", real);
        let archive = single(parse(&built.pl.encode()).unwrap_or_else(|error| panic!("{value}: {error:?}")));
        let opacity = archive.rig.parts[0].opacity;
        if value == -0.0 {
            assert_eq!(opacity.to_bits(), (-0.0f32).to_bits());
        } else {
            assert_eq!(opacity as f64, value);
        }
    }

    for value in [0.1f64, 1e300, 1e-300, 16777217.0, f64::NAN] {
        let mut built = build_std();
        let real = built.pl.f64(value);
        built.pl.dict_set(built.ids.part, "opacity", real);
        assert_malformed(parse(&built.pl.encode()));
    }

    let mut built = build_std();
    let nan = built.pl.f32(f32::NAN);
    built.pl.dict_set(built.ids.part, "opacity", nan);
    let archive = single(parse(&built.pl.encode()).unwrap());
    assert!(archive.rig.parts[0].opacity.is_nan());
}

#[test]
fn int_at_float_field_and_bool_at_rect_are_rejected_but_float32_and_int_at_rect_are_read() {
    let mut built = build_std();
    let one = built.pl.int(1);
    built.pl.dict_set(built.ids.part, "opacity", one);
    assert_malformed(parse(&built.pl.encode()));

    // Rect x as 4-byte float.
    let mut built = build_std();
    let x = built.pl.f32(1.5);
    let y = built.pl.f64(0.0);
    let origin = built.pl.array(vec![x, y]);
    let w = built.pl.f64(10.0);
    let h = built.pl.f64(10.0);
    let size = built.pl.array(vec![w, h]);
    let rect = built.pl.array(vec![origin, size]);
    built.pl.dict_set(built.ids.part, "rect", rect);
    let archive = single(parse(&built.pl.encode()).unwrap());
    assert_eq!(archive.rig.parts[0].rect.x, 1.5);

    // Rect x as integer.
    let mut built = build_std();
    let one = built.pl.int(1);
    let y = built.pl.f64(0.0);
    let origin = built.pl.array(vec![one, y]);
    let w = built.pl.f64(10.0);
    let size = built.pl.array(vec![w, w]);
    let rect = built.pl.array(vec![origin, size]);
    built.pl.dict_set(built.ids.part, "rect", rect);
    let archive = single(parse(&built.pl.encode()).unwrap());
    assert_eq!(archive.rig.parts[0].rect.x, 1.0);

    // Rect x as bool is rejected.
    let mut built = build_std();
    let boolean = built.pl.add(Obj::Bool(true));
    let y = built.pl.f64(0.0);
    let origin = built.pl.array(vec![boolean, y]);
    let w = built.pl.f64(10.0);
    let size = built.pl.array(vec![w, w]);
    let rect = built.pl.array(vec![origin, size]);
    built.pl.dict_set(built.ids.part, "rect", rect);
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn texture_value_must_be_data() {
    let mut built = build_std();
    let text = built.pl.ascii("abc");
    if let Obj::Dict(entries) = &mut built.pl.objects[built.ids.textures] {
        entries[0].1 = text;
    }
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn mesh_geometry_rules_match_swift() {
    let mut built = build_std();
    built.pl.objects[built.ids.depths] = Obj::Array(vec![]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let nan_x = built.pl.f32(f32::NAN);
    let zero = built.pl.f32(0.0);
    let vertex = built.pl.array(vec![nan_x, zero]);
    built.pl.objects[built.ids.vertices] = Obj::Array(vec![vertex]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let bad = built.pl.int(1);
    built.pl.objects[built.ids.indices] = Obj::Array(vec![bad, bad, bad]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let bad = built.pl.int(-1);
    built.pl.objects[built.ids.indices] = Obj::Array(vec![bad, bad, bad]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let zero = built.pl.int(0);
    built.pl.objects[built.ids.indices] = Obj::Array(vec![zero]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let negative = built.pl.int(-1);
    built.pl.dict_set(built.ids.mesh, "columns", negative);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    built.pl.dict_remove(built.ids.part, "deformations");
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![]);
    assert!(parse(&built.pl.encode()).is_ok());
}

fn translate_op(pl: &mut Pl) -> usize {
    let parameter = pl.ascii("angleX");
    let gain_x = pl.f32(0.1);
    let gain_y = pl.f32(-0.2);
    let payload = pl.dict(vec![
        ("parameter", parameter),
        ("gainX", gain_x),
        ("gainY", gain_y),
    ]);
    let name = pl.ascii("translate");
    pl.add(Obj::Dict(vec![(name, payload)]))
}

#[test]
fn deformation_op_rules() {
    let mut built = build_std();
    let op = translate_op(&mut built.pl);
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![op]);
    let archive = single(parse(&built.pl.encode()).unwrap());
    assert_eq!(archive.rig.parts[0].deformations.len(), 1);

    let mut built = build_std();
    let op = translate_op(&mut built.pl);
    let extra = built.pl.int(1);
    let payload = match &built.pl.objects[op] {
        Obj::Dict(entries) => entries[0].1,
        _ => unreachable!(),
    };
    built.pl.dict_set(payload, "zz", extra);
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![op]);
    let archive = single(parse(&built.pl.encode()).unwrap());
    assert_eq!(archive.rig.parts[0].deformations.len(), 1);

    let mut built = build_std();
    let op = translate_op(&mut built.pl);
    let name = built.pl.ascii("bend");
    if let Obj::Dict(entries) = &mut built.pl.objects[op] {
        entries[0].0 = name;
    }
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![op]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let empty = built.pl.add(Obj::Dict(vec![]));
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![empty]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let op = translate_op(&mut built.pl);
    let second = built.pl.add(Obj::Dict(vec![]));
    let second_name = built.pl.ascii("scale");
    if let Obj::Dict(entries) = &mut built.pl.objects[op] {
        entries.push((second_name, second));
    }
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![op]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let op = translate_op(&mut built.pl);
    let second = built.pl.add(Obj::Dict(vec![]));
    let second_name = built.pl.ascii("bend");
    if let Obj::Dict(entries) = &mut built.pl.objects[op] {
        entries.push((second_name, second));
    }
    built.pl.objects[built.ids.deformations] = Obj::Array(vec![op]);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let tail = built.pl.ascii("tail");
    built.pl.dict_set(built.ids.part, "kind", tail);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let null_string = built.pl.ascii("$null");
    if let Obj::Dict(entries) = &mut built.pl.objects[built.ids.textures] {
        entries[0].1 = null_string;
    }
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn quality_fields_and_warnings_are_validated() {
    let mut pl = Pl::new();
    let (top, ..) = add_quality(&mut pl);
    pl.top = top;
    let parsed = quality(parse(&pl.encode()).unwrap());
    assert_eq!(parsed.preferred_presentation_mode, QualityPresentationMode::TwoD);

    let mut pl = Pl::new();
    let (top, ..) = add_quality(&mut pl);
    let unknown = pl.ascii("fourD");
    pl.dict_set(top, "preferredPresentationMode", unknown);
    assert_malformed(parse(&pl.encode()));

    let mut pl = Pl::new();
    let (top, ..) = add_quality(&mut pl);
    let null_string = pl.ascii("$null");
    pl.dict_set(top, "preferredPresentationMode", null_string);
    assert_malformed(parse(&pl.encode()));

    let mut pl = Pl::new();
    let (top, ..) = add_quality(&mut pl);
    pl.dict_remove(top, "registration");
    assert_malformed(parse(&pl.encode()));

    let mut pl = Pl::new();
    let (_top, _, _, assessment, _) = add_quality(&mut pl);
    pl.dict_remove(assessment, "faceReadabilityConfidence");
    assert_malformed(parse(&pl.encode()));

    let mut pl = Pl::new();
    let (_top, _, _, assessment, _) = add_quality(&mut pl);
    let old_key = pl.ascii("expressionConfidence");
    let old_value = pl.f32(0.6);
    pl.dict_remove(assessment, "faceReadabilityConfidence");
    if let Obj::Dict(entries) = &mut pl.objects[assessment] {
        entries.push((old_key, old_value));
    }
    let parsed = quality(parse(&pl.encode()).unwrap());
    assert_eq!(parsed.assessment.face_readability_confidence.to_bits(), 0.6f32.to_bits());

    let mut pl = Pl::new();
    let (_top, _, _, _, warnings) = add_quality(&mut pl);
    let empty = pl.add(Obj::Dict(vec![]));
    pl.objects[warnings] = Obj::Array(vec![empty]);
    assert_malformed(parse(&pl.encode()));

    let mut pl = Pl::new();
    let (_top, _, _, _, warnings) = add_quality(&mut pl);
    let note = pl.ascii("expressionNotReliable");
    let conf = pl.f32(0.4);
    let payload = pl.dict(vec![("confidence", conf)]);
    let other = pl.ascii("bend");
    let empty = pl.add(Obj::Dict(vec![]));
    let two = pl.add(Obj::Dict(vec![(note, payload), (other, empty)]));
    pl.objects[warnings] = Obj::Array(vec![two]);
    assert_malformed(parse(&pl.encode()));

    // A valid warning round-trips.
    let mut pl = Pl::new();
    let (_top, _, _, _, warnings) = add_quality(&mut pl);
    let note = pl.ascii("expressionNotReliable");
    let conf = pl.f32(0.4);
    let payload = pl.dict(vec![("confidence", conf)]);
    let one = pl.add(Obj::Dict(vec![(note, payload)]));
    pl.objects[warnings] = Obj::Array(vec![one]);
    let parsed = quality(parse(&pl.encode()).unwrap());
    assert_eq!(parsed.assessment.warnings.len(), 1);
}

#[test]
fn top_level_selection_and_bad_headers() {
    let mut pl = Pl::new();
    let top = pl.array(vec![]);
    pl.top = top;
    assert_malformed(parse(&pl.encode()));

    assert_malformed(parse(b""));
    assert_malformed(parse(b"bplist00"));
    assert_malformed(parse(&SMALL_STD[..SMALL_STD.len() / 2]));
    let mut trailing = SMALL_STD.to_vec();
    trailing.push(0);
    assert_malformed(parse(&trailing));
    let mut leading = vec![0u8];
    leading.extend_from_slice(SMALL_STD);
    assert_malformed(parse(&leading));
    let mut xml = b"<?xml version=\"1.0\"?><plist><dict/></plist>".to_vec();
    xml.resize(64, b' ');
    assert_malformed(parse(&xml));

    // A top-level object with a "front" key is treated as Quality.
    let mut built = build_std();
    let empty = built.pl.add(Obj::Dict(vec![]));
    built.pl.dict_set(built.top(), "front", empty);
    assert_malformed(parse(&built.pl.encode()));
}

#[test]
fn non_ascii_ascii_marker_and_bad_utf16_are_rejected() {
    let mut built = build_std();
    let bad = built.pl.add(Obj::Raw(vec![0x51, 0xC3, 0xA9]));
    built.pl.dict_set(built.top(), "badAscii", bad);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let bad = built.pl.add(Obj::Raw(vec![0x61, 0xD8, 0x00]));
    built.pl.dict_set(built.top(), "badUtf16", bad);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let text = built.pl.add(Obj::Utf16("体👩‍👩‍👧".to_string()));
    built.pl.dict_set(built.top(), "extraText", text);
    assert!(parse(&built.pl.encode()).is_ok());
}

#[test]
fn extended_counts_and_invalid_count_markers() {
    let mut built = build_std();
    let zero = built.pl.int(0);
    let many = built.pl.array(vec![zero; 20]);
    built.pl.dict_set(built.top(), "many", many);
    assert!(parse(&built.pl.encode()).is_ok());

    let mut built = build_std();
    let bad = built.pl.add(Obj::Raw(vec![0xaf, 0x50]));
    built.pl.dict_set(built.top(), "badCount", bad);
    assert_malformed(parse(&built.pl.encode()));

    let mut built = build_std();
    let bad = built.pl.add(Obj::Raw(vec![0xaf, 0x14]));
    built.pl.dict_set(built.top(), "badCountWidth", bad);
    assert_malformed(parse(&built.pl.encode()));
}

// ---------------------------------------------------------- limits ---

#[test]
fn input_and_object_table_limits() {
    assert!(check_input_len(MAX_INPUT_BYTES).is_ok());
    assert!(matches!(
        check_input_len(MAX_INPUT_BYTES + 1),
        Err(FormatError::Limit("input bytes"))
    ));

    let mut data = b"bplist00".to_vec();
    let mut trailer = [0u8; 32];
    trailer[6] = 1;
    trailer[7] = 1;
    trailer[8..16].copy_from_slice(&((MAX_PLIST_OBJECTS as u64) + 1).to_le_bytes());
    trailer[16..24].copy_from_slice(&0u64.to_le_bytes());
    trailer[24..32].copy_from_slice(&8u64.to_le_bytes());
    data.extend_from_slice(&trailer);
    assert_limit(parse(&data));
}

#[test]
fn collection_count_limits_are_checked_before_reading_refs() {
    let mut built = build_std();
    let mut raw = vec![0xaf, 0x12];
    raw.extend_from_slice(&2_000_001u32.to_be_bytes());
    let bad = built.pl.add(Obj::Raw(raw));
    built.pl.dict_set(built.top(), "hugeArray", bad);
    assert_limit(parse(&built.pl.encode()));

    let mut pl = Pl::new();
    let mut raw = vec![0xdf, 0x12];
    raw.extend_from_slice(&100_001u32.to_be_bytes());
    let top = pl.add(Obj::Raw(raw));
    pl.top = top;
    assert_limit(parse(&pl.encode()));
}

#[test]
fn nesting_depth_is_limited_without_recursion() {
    let mut pl = Pl::new();
    let mut inner = pl.array(vec![]);
    for _ in 0..MAX_PLIST_DEPTH + 5 {
        inner = pl.array(vec![inner]);
    }
    let top = pl.dict(vec![("deep", inner)]);
    pl.top = top;
    assert_limit(parse(&pl.encode()));
}

#[test]
fn model_item_limit_and_budget_overflow_are_checked() {
    let mut budget = Budget::new();
    assert!(matches!(
        budget.check_list(MAX_MODEL_ITEMS + 1, 1, "items"),
        Err(FormatError::Limit("items"))
    ));
    let mut budget = Budget::new();
    assert!(budget.charge(MAX_RESULT_BYTES, "bytes").is_err());
    let mut budget = Budget::new();
    assert!(matches!(
        budget.charge_fixed_list(usize::MAX / 2, 8, "list"),
        Err(FormatError::Limit("list"))
    ));
}
