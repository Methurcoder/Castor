use crate::description::{PartModelDescription, Refiner, Student};
use crate::limits::{self, LimitError};

const BODY_TAGS: [&str; 13] = [
    "front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear", "bottomwear", "legwear",
    "footwear", "tail", "wings", "objects",
];
const HEAD_TAGS: [&str; 11] = [
    "headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears", "earwear", "nose",
    "mouth",
];
const DRAW_ORDER: [&str; 24] = [
    "wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck", "neckwear",
    "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite", "irides", "eyelash",
    "eyebrow", "eyewear", "front hair", "headwear", "objects",
];

fn description<'a>() -> PartModelDescription<'a> {
    PartModelDescription {
        format: 1,
        name: "CastorSeeThrough",
        version: "local",
        precision: Some("fp32"),
        canvas_long_side: 1024,
        canvas_multiple: 64,
        body: Student {
            model: "body.mlmodelc",
            onnx: Some("body.onnx"),
            input: "src",
            output: "layers",
            height: 384,
            width: 192,
            tags: &BODY_TAGS,
            crop_threshold: Some(0.058823529411764705),
        },
        head: Student {
            model: "head.mlmodelc",
            onnx: Some("head.onnx"),
            input: "src",
            output: "layers",
            height: 192,
            width: 192,
            tags: &HEAD_TAGS,
            crop_threshold: None,
        },
        refiner: Refiner {
            model: "refiner.mlmodelc",
            onnx: Some("refiner.onnx"),
            input: "tile_in",
            output: "rgba_out",
            tile: 256,
            overlap: 32,
            factor: 4.0,
            cull: 0.005,
        },
        draw_order: &DRAW_ORDER,
    }
}

#[test]
fn image_limits_match_the_shared_rig_rules() {
    assert_eq!(limits::check_image_dimensions(65_535, 1), Ok(65_535));
    assert_eq!(limits::check_image_dimensions(1, 65_535), Ok(65_535));
    assert_eq!(limits::check_image_dimensions(0, 0), Ok(0));
    assert_eq!(limits::check_image_dimensions(16_384, 16_384), Ok(1 << 28));
    assert_eq!(limits::check_image_dimensions(65_535, 4096), Ok(268_431_360));
    assert_eq!(limits::check_image_dimensions(65_536, 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_image_dimensions(1, 65_536), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_image_dimensions(65_535, 4097), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_image_dimensions(20_000, 20_000), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_rgba_bytes(4, 3), Ok(48));
    assert_eq!(limits::check_rgba_bytes(65_536, 1), Err(LimitError::InvalidArgument));
}

#[test]
fn model_part_candidate_and_tile_counts_are_bounded() {
    assert_eq!(limits::check_model_values(1 << 28), Ok(1 << 28));
    assert_eq!(limits::check_model_values((1 << 28) + 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_model_tensor(64, 2048, 2048), Ok(1 << 28));
    assert_eq!(limits::check_model_tensor(256, 2048, 2048), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_part_counts(1024, 0), Ok(1024));
    assert_eq!(limits::check_part_counts(1024, 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_part_counts(1, usize::MAX), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_candidates(1 << 20), Ok(1 << 20));
    assert_eq!(limits::check_candidates((1 << 20) + 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::check_tiles(1 << 18), Ok(1 << 18));
    assert_eq!(limits::check_tiles((1 << 18) + 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::checked_add(usize::MAX, 1), Err(LimitError::InvalidArgument));
    assert_eq!(limits::checked_mul(usize::MAX, 2), Err(LimitError::InvalidArgument));
}

#[test]
fn image_allocations_are_checked_and_fallible() {
    assert_eq!(limits::alloc_rgba(4, 3).map(|v| (v.len(), v.iter().all(|&b| b == 0))), Ok((48, true)));
    assert_eq!(limits::alloc_plane(4, 3).map(|v| (v.len(), v.iter().all(|&v| v == 0.0))), Ok((12, true)));
    assert_eq!(limits::alloc_values::<f32>(16).map(|v| v.capacity() >= 16), Ok(true));
    assert_eq!(limits::alloc_rgba(65_536, 1).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(limits::alloc_plane(20_000, 20_000).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(limits::alloc_values::<f32>((1 << 28) + 1).map(|_| ()), Err(LimitError::InvalidArgument));
    let mut values: Vec<u8> = Vec::new();
    assert_eq!(limits::reserve_exact(&mut values, usize::MAX), Err(LimitError::Allocation));
    assert!(values.is_empty());
}

#[test]
fn part_model_description_accepts_the_reference_shape() {
    assert_eq!(description().validate(), Ok(()));
    let mut empty_order = description();
    empty_order.draw_order = &[];
    assert_eq!(empty_order.validate(), Ok(()));
}

#[test]
fn part_model_description_rejects_out_of_range_values() {
    let mut d = description();
    d.format = 2;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.canvas_long_side = 255;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.canvas_long_side = 4097;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.canvas_multiple = 0;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.canvas_multiple = 257;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    let mut d = description();
    d.body.height = 15;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.body.width = 2049;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.head.height = 2048;
    d.head.width = 2048;
    assert_eq!(d.validate(), Ok(()));

    let mut d = description();
    d.refiner.tile = 15;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.tile = 1025;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.overlap = 0;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.tile = 16;
    d.refiner.overlap = 8;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.factor = 0.5;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.factor = f32::NAN;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    let mut d = description();
    d.refiner.cull = f32::INFINITY;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    for bad in ["", "a/b", "a\\b", "../x", "C:model"] {
        let mut d = description();
        d.body.model = bad;
        assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
        let mut d = description();
        d.head.onnx = Some(bad);
        assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
        let mut d = description();
        d.refiner.model = bad;
        assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    }
}

#[test]
fn part_model_description_rejects_bad_tags_and_oversized_models() {
    const NO_HEAD: [&str; 2] = ["topwear", "face"];
    const FACE: [&str; 1] = ["face"];
    let mut d = description();
    d.body.tags = &NO_HEAD;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    const DUP_HEAD: [&str; 1] = ["head"];
    let mut d = description();
    d.head.tags = &DUP_HEAD;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    let mut d = description();
    d.head.tags = &[];
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    const UNKNOWN_ORDER: [&str; 1] = ["missing"];
    let mut d = description();
    d.draw_order = &UNKNOWN_ORDER;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
    const REPEATED_ORDER: [&str; 2] = ["head", "head"];
    let mut d = description();
    d.draw_order = &REPEATED_ORDER;
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    // 1025 unique parts exceed MAX_PARTS even though the tensors are small.
    let names: Vec<String> = (0..1025).map(|i| if i == 0 { "head".to_owned() } else { format!("part{i}") }).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let small = Student {
        model: "b.mlmodelc",
        onnx: None,
        input: "src",
        output: "layers",
        height: 16,
        width: 16,
        tags: &refs[..1024],
        crop_threshold: None,
    };
    let head = Student { tags: &refs[1024..], ..small };
    let mut d = description();
    d.body = small;
    d.head = head;
    d.draw_order = &[];
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));

    // A valid 16x16 head with too many channels exceeds the 2^28 model limit.
    let many_names: Vec<String> =
        (0..20).map(|i| if i == 0 { "head".to_owned() } else { format!("tag{i}") }).collect();
    let many_refs: Vec<&str> = many_names.iter().map(String::as_str).collect();
    let mut d = description();
    d.body = Student {
        model: "b.mlmodelc",
        onnx: None,
        input: "src",
        output: "layers",
        height: 2048,
        width: 2048,
        tags: &many_refs,
        crop_threshold: None,
    };
    d.head = Student {
        model: "h.mlmodelc",
        onnx: None,
        input: "src",
        output: "layers",
        height: 16,
        width: 16,
        tags: &FACE,
        crop_threshold: None,
    };
    d.draw_order = &[];
    assert_eq!(d.validate(), Err(LimitError::InvalidArgument));
}
