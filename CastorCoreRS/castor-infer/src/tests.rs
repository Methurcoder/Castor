use crate::description::{PartModelDescription, Refiner, Student};
use crate::limits::{self, LimitError};
use crate::segmentation;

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

// ---------------------------------------------------- segmentation ---

mod segmentation_goldens {
    // Generated from the Swift `AnimeSegmentationPipeline.downsample`
    // implementation (14d2755) with a fixed source pattern.
    pub const DOWNSAMPLE_AREA: &[u8] = &[134, 136, 135, 148, 123, 109, 147, 94, 143, 103, 92, 134, 174, 109, 103, 115, 169, 122, 135, 115, 123, 94, 135, 131];
    pub const DOWNSAMPLE_SAME: &[u8] = &[117, 205, 37, 75, 132, 226, 234, 242, 166, 129, 32, 103, 67, 52, 178, 110, 75, 226, 153, 84, 115, 118, 127, 241, 204, 117, 153, 141, 30, 171, 206, 219, 151, 57, 101, 110, 202, 152, 195, 113, 11, 110, 250, 137, 164, 59, 47, 20, 110, 59, 26, 71, 197, 20, 36, 202, 246, 23, 232, 220, 130, 58, 26, 28, 230, 10, 22, 135, 201, 65, 163, 62, 175, 187, 160, 40, 150, 243, 176, 138, 45, 79, 24, 31, 113, 211, 100, 77, 241, 21, 133, 129, 255, 118, 123, 219, 148, 8, 203, 153, 162, 168, 60, 3, 37, 29, 173, 188, 43, 99, 255, 192, 159, 94, 87, 106, 153, 152, 66, 75, 113, 221, 121, 192, 233, 193, 76, 112, 24, 111, 246, 61, 249, 73, 98, 61, 198, 60, 30, 211];
    pub const DOWNSAMPLE_BILINEAR_BOTH: &[u8] = &[117, 205, 37, 75, 124, 215, 127, 151, 135, 217, 216, 229, 157, 155, 87, 141, 130, 101, 85, 106, 67, 52, 178, 110, 72, 163, 162, 93, 86, 197, 146, 127, 111, 128, 129, 227, 164, 117, 141, 186, 204, 117, 153, 141, 79, 190, 111, 138, 107, 173, 140, 159, 144, 151, 169, 177, 170, 143, 123, 128, 131, 117, 142, 113, 43, 77, 210, 122, 88, 125, 144, 80, 114, 136, 100, 86, 113, 98, 85, 157, 161, 83, 93, 167, 201, 75, 102, 168, 44, 162, 208, 219, 92, 114, 157, 167, 155, 65, 104, 106, 189, 120, 160, 112, 138, 130, 206, 121, 23, 107, 245, 132, 113, 82, 123, 62, 150, 68, 49, 36, 117, 70, 37, 70, 153, 45, 35, 139, 188, 24, 35, 191, 179, 69, 224, 220, 159, 64, 145, 144, 144, 57, 52, 60, 198, 55, 69, 108, 192, 63, 118, 113, 142, 79, 190, 85, 161, 122, 149, 53, 162, 158, 126, 56, 141, 182, 129, 109, 113, 117, 74, 99, 93, 61, 28, 84, 204, 82, 191, 175, 186, 66, 131, 123, 171, 46, 59, 69, 218, 44, 55, 134, 218, 45, 98, 136, 184, 47, 176, 90, 176, 132, 146, 51, 156, 180, 141, 63, 120, 177, 171, 142, 76, 127, 132, 114, 44, 85, 96, 81, 121, 199, 108, 86, 173, 119, 116, 103, 236, 31, 125, 131, 248, 87, 119, 189, 216, 75, 147, 190, 151, 12, 201, 147, 159, 112, 115, 57, 130, 135, 95, 54, 55, 54, 163, 169, 44, 73, 210, 183, 43, 98, 241, 182, 139, 145, 93, 93, 163, 122, 94, 96, 190, 102, 98, 108, 180, 154, 115, 175, 183, 153, 125, 177, 196, 112, 132, 130, 125, 127, 153, 70, 104, 114, 155, 58, 150, 61, 134, 109, 142, 66, 130, 164, 130, 77, 128, 203, 159, 94, 87, 106, 156, 120, 77, 92, 149, 158, 71, 86, 124, 202, 106, 160, 157, 211, 105, 163, 233, 193, 76, 112, 100, 141, 184, 80, 85, 101, 206, 61, 229, 76, 111, 61, 221, 66, 61, 143, 198, 60, 30, 211];
    pub const DOWNSAMPLE_MIXED: &[u8] = &[123, 213, 111, 138, 154, 119, 50, 104, 74, 204, 156, 87, 171, 117, 143, 179, 107, 185, 129, 151, 162, 129, 101, 108, 98, 158, 128, 70, 169, 90, 106, 170, 81, 138, 160, 174, 175, 144, 185, 115, 137, 81, 82, 40, 165, 44, 45, 156, 132, 87, 161, 165, 200, 89, 130, 120, 160, 113, 111, 38, 129, 82, 54, 117, 203, 36, 155, 148, 226, 17, 40, 126, 178, 172, 160, 43, 84, 141, 81, 71, 179, 94, 131, 119, 235, 65, 92, 173, 168, 159, 115, 31, 60, 103, 161, 137, 161, 137, 109, 96, 229, 117, 131, 208, 148, 145, 94, 27, 60, 72, 206, 187, 158, 124, 90, 95, 166, 180, 121, 192, 87, 130, 176, 52, 158, 68, 112, 167, 157, 116, 79, 94, 128, 218, 115, 182, 50, 121, 225, 67, 217, 65, 56, 155];
    pub const DOWNSAMPLE_LARGE_AREA: &[u8] = &[99, 82, 155, 150, 101, 167, 120, 75, 166, 89, 85, 158, 99, 106, 165, 116, 125, 162, 106, 104, 140, 174, 107, 108, 163, 93, 125, 173, 89, 141, 169, 99, 166, 154, 88, 132, 130, 88, 151, 170, 85, 107, 161, 119, 120, 161, 95, 92, 150, 80, 108, 160, 112, 124, 156, 121, 141, 142, 111, 109, 161, 170, 87, 124, 144, 84, 143, 176, 91, 164, 160, 83, 174, 129, 82, 148, 99, 94, 167, 150];
    pub const RESIZE_CROP_SMALL: &[u32] = &[1055166436, 1042392226, 1060423732, 1055946444, 1055014626, 1055862621, 1055998230, 1058167899, 1052889941, 1054665181, 1052392890, 1058730394, 1059678177, 1055205094, 1052905482, 1060879968, 1054149369, 1056594354, 1060421941, 1051241896, 1061262914];
    pub const RESIZE_CROP_TALL: &[u32] = &[1060225617, 1057632574, 1049410106, 1046555140, 1047563329, 1046561826, 1047424282, 1058326277, 1061846654, 1058396449, 1055803054, 1049908692, 1053677815, 1058551888, 1057126959, 1051335719, 1057731756, 1061064072, 1053227383, 1045192060, 1057141841, 1060185393, 1058330325, 1058880742, 1059824314, 1059795596, 1059442783, 1054853568, 1047604758, 1051035144, 1053410246, 1054076357, 1054464922, 1057252932, 1059333334, 1062899736, 1058725324, 1045377368, 1051877906, 1057521774, 1058565956, 1059603566, 1060621460, 1061215233];
    pub const RESIZE_CROP_SAME: &[u32] = &[1061060286, 1041777816, 1046891750, 1035598010, 1064594676, 1055540970, 1051801265, 1059113121, 1050756257, 1065266687, 1029980388, 1057301125, 1044932808, 1059770283, 1050978469, 1053807312, 1047367918, 1064992506, 1062212816, 1060234162, 1062678487, 1039730937, 1056406775, 1035987136, 1056124147, 1064299504, 1033183381, 1058408854, 1059729578, 1062796249];
    pub const PREPARE_INPUT: &[u32] = &[0, 0, 0, 0, 0, 1026601137, 1059037088, 0, 0, 1045220557, 1061668808, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1044431041, 1061471429, 0, 0, 1051766961, 1064103149, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1051372203, 1063905770, 0, 0, 1056635643, 1032358025, 0, 0, 0, 0, 0];
    pub const PREPARE_LETTERBOX: &[u8] = &[11, 48, 85, 122, 159, 196, 233, 14, 51, 88, 125, 162, 199, 236, 17, 54];
}

fn golden_source() -> Vec<u8> {
    let mut source = vec![0u8; 7 * 5 * 4];
    let mut g: u32 = 0x1234_5678;
    for byte in &mut source {
        g = g.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (g >> 24) as u8;
    }
    source
}

fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn segmentation_letterbox_matches_swift() {
    use crate::segmentation::{letterbox, Letterbox};
    assert_eq!(letterbox(1024, 1536, 1024), Ok(Letterbox { top: 0, left: 171, height: 1024, width: 682 }));
    assert_eq!(letterbox(1586, 992, 1024), Ok(Letterbox { top: 192, left: 0, height: 640, width: 1024 }));
    assert_eq!(letterbox(300, 300, 1024), Ok(Letterbox { top: 0, left: 0, height: 1024, width: 1024 }));
    assert_eq!(letterbox(1, 65_535, 1024), Ok(Letterbox { top: 0, left: 511, height: 1024, width: 1 }));
    assert_eq!(letterbox(0, 10, 1024), Err(LimitError::InvalidArgument));
    assert_eq!(letterbox(10, 0, 1024), Err(LimitError::InvalidArgument));
    assert_eq!(letterbox(10, 10, 0), Err(LimitError::InvalidArgument));
    assert_eq!(letterbox(65_536, 1, 1024), Err(LimitError::InvalidArgument));
}

#[test]
fn segmentation_downsample_matches_swift_goldens() {
    use crate::segmentation::downsample;
    let source = golden_source();
    assert_eq!(downsample(&source, 7, 5, 3, 2).unwrap(), segmentation_goldens::DOWNSAMPLE_AREA);
    assert_eq!(downsample(&source, 7, 5, 7, 5).unwrap(), segmentation_goldens::DOWNSAMPLE_SAME);
    assert_eq!(downsample(&source, 7, 5, 11, 8).unwrap(), segmentation_goldens::DOWNSAMPLE_BILINEAR_BOTH);
    assert_eq!(downsample(&source, 7, 5, 4, 9).unwrap(), segmentation_goldens::DOWNSAMPLE_MIXED);
    let large: Vec<u8> = (0..13 * 11 * 4).map(|i| ((i * 73 + 19) % 256) as u8).collect();
    assert_eq!(downsample(&large, 13, 11, 5, 4).unwrap(), segmentation_goldens::DOWNSAMPLE_LARGE_AREA);
}

#[test]
fn segmentation_resize_crop_matches_swift_goldens() {
    use crate::segmentation::{resize_crop, Letterbox};
    let size = 8;
    let mut values = vec![9.0f32; size * size];
    let mut k: u32 = 987_654_321;
    for py in 1..6 {
        for px in 2..8 {
            k = k.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            values[py * size + px] = ((k >> 16) & 0xffff) as f32 / 65535.0;
        }
    }
    let box_ = Letterbox { top: 1, left: 2, height: 5, width: 6 };
    assert_eq!(
        bits(&resize_crop(&values, size, box_, 3, 7).unwrap()),
        segmentation_goldens::RESIZE_CROP_SMALL
    );
    assert_eq!(
        bits(&resize_crop(&values, size, box_, 11, 4).unwrap()),
        segmentation_goldens::RESIZE_CROP_TALL
    );
    assert_eq!(
        bits(&resize_crop(&values, size, box_, 6, 5).unwrap()),
        segmentation_goldens::RESIZE_CROP_SAME
    );
    // Wrong lengths and out-of-range boxes are rejected before allocating.
    assert_eq!(resize_crop(&values, size, box_, 0, 4).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(
        resize_crop(&values, size, Letterbox { top: 4, left: 2, height: 5, width: 6 }, 3, 4).map(|_| ()),
        Err(LimitError::InvalidArgument)
    );
    let short = values[1..].to_vec();
    let mut out = [7.0f32; 12];
    assert_eq!(
        crate::segmentation::resize_crop_into(&short, size, box_, 3, 4, &mut out),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(out, [7.0; 12]);
}

#[test]
fn segmentation_prepare_input_matches_swift_golden() {
    use crate::segmentation::{prepare_input, Letterbox};
    let box_ = Letterbox { top: 1, left: 1, height: 2, width: 2 };
    let mut out = vec![5.0f32; 3 * 4 * 4];
    prepare_input(&segmentation_goldens::PREPARE_LETTERBOX, box_, 4, &mut out).unwrap();
    assert_eq!(bits(&out), segmentation_goldens::PREPARE_INPUT);
    // Wrong pixel and output lengths leave the output untouched.
    let mut untouched = vec![5.0f32; 3 * 4 * 4];
    assert_eq!(
        prepare_input(&segmentation_goldens::PREPARE_LETTERBOX[..15], box_, 4, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(
        prepare_input(&segmentation_goldens::PREPARE_LETTERBOX, box_, 4, &mut untouched[..47]),
        Err(LimitError::InvalidArgument)
    );
    assert!(untouched.iter().all(|&v| v == 5.0));
    let bad = Letterbox { top: 3, left: 1, height: 2, width: 2 };
    assert_eq!(
        prepare_input(&segmentation_goldens::PREPARE_LETTERBOX, bad, 4, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    assert!(untouched.iter().all(|&v| v == 5.0));
}

#[test]
fn segmentation_finish_checks_answer_and_keeps_output() {
    use crate::segmentation::{finish_probability, Letterbox};
    let box_ = Letterbox { top: 0, left: 0, height: 1024, width: 1024 };
    let mut answer = vec![0.25f32; 1024 * 1024];
    let mut out = vec![7.0f32; 3 * 2];
    finish_probability(&answer, box_, 3, 2, &mut out).unwrap();
    assert_eq!(out, vec![0.25; 6]);

    // A non-finite answer is rejected and the output stays unchanged.
    answer[123] = f32::NAN;
    let mut untouched = [7.0f32; 6];
    assert_eq!(
        finish_probability(&answer, box_, 3, 2, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(untouched, [7.0; 6]);
    answer[123] = f32::INFINITY;
    assert_eq!(
        finish_probability(&answer, box_, 3, 2, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    answer[123] = f32::NEG_INFINITY;
    assert_eq!(
        finish_probability(&answer, box_, 3, 2, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    answer[123] = 0.25;
    assert_eq!(
        finish_probability(&answer[..1024 * 1024 - 1], box_, 3, 2, &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(untouched, [7.0; 6]);
    // Out-of-range values clamp to 0...1 like Swift, NaN is the only reject.
    for value in &mut answer {
        *value = -0.5;
    }
    finish_probability(&answer, box_, 3, 2, &mut untouched).unwrap();
    assert_eq!(untouched, [0.0; 6]);
    for value in &mut answer {
        *value = 1.5;
    }
    finish_probability(&answer, box_, 3, 2, &mut untouched).unwrap();
    assert_eq!(untouched, [1.0; 6]);
}

#[test]
fn segmentation_downsample_limits_and_lengths_are_checked() {
    use crate::segmentation::{downsample, downsample_into};
    let source = golden_source();
    assert_eq!(downsample(&source, 7, 5, 0, 2).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(downsample(&source, 0, 5, 2, 2).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(downsample(&source[..source.len() - 1], 7, 5, 2, 2).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(downsample(&source, 65_536, 1, 2, 2).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(downsample(&source, 7, 5, 65_535, 4097).map(|_| ()), Err(LimitError::InvalidArgument));
    let mut out = [9u8; 16];
    assert_eq!(downsample_into(&source, 7, 5, 2, 2, &mut out[..15]), Err(LimitError::InvalidArgument));
    assert_eq!(out, [9u8; 16]);
    // Larger buffers are accepted and only the needed prefix is written.
    let mut large_out = [9u8; 20];
    downsample_into(&source, 7, 5, 2, 2, &mut large_out).unwrap();
    assert_eq!(&large_out[..16], &segmentation::downsample(&source, 7, 5, 2, 2).unwrap()[..]);
    assert_eq!(&large_out[16..], &[9u8; 4]);
}
