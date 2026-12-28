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

// ------------------------------------------------------------ faceDetect ---

mod face_goldens {
    // Generated from the Swift `AnimeFaceMath` implementation (14d2755) with
    // deterministic fixed inputs. Float constants are bit patterns; the
    // larger pixel/plane cases are stored as FNV-1a 64-bit hashes over the
    // little-endian value bits in order.
    pub const ANCHORS_4: [[u32; 4]; 3] = [
        [0xc1b5_04f3, 0xc135_04f3, 0x41b5_04f3, 0x4135_04f3],
        [0xc180_0000, 0xc180_0000, 0x4180_0000, 0x4180_0000],
        [0xc135_04f3, 0xc1b5_04f3, 0x4135_04f3, 0x41b5_04f3],
    ];
    pub const ANCHORS_64: [[u32; 4]; 3] = [
        [0xc3b5_04f3, 0xc335_04f3, 0x43b5_04f3, 0x4335_04f3],
        [0xc380_0000, 0xc380_0000, 0x4380_0000, 0x4380_0000],
        [0xc335_04f3, 0xc3b5_04f3, 0x4335_04f3, 0x43b5_04f3],
    ];
    pub const DECODE: [[u32; 4]; 4] = [
        [0, 0, 0x4180_a3fd, 0x417d_f43c],
        [0, 0x4285_2585, 0x4407_428c, 0x428f_a747],
        [0x43bd_8393, 0x4387_67d0, 0x43fa_b9dd, 0x43d0_fe96],
        [0x3ff9_a524, 0x409a_b5df, 0x4160_cb5c, 0x40a5_4a21],
    ];
    pub const KERNEL: [u32; 11] = [
        0x3c10_612c, 0x3cde_5c36, 0x3d85_5a85, 0x3df9_2327, 0x3e35_3f0f, 0x3e4d_6106,
        0x3e35_3f0f, 0x3df9_2327, 0x3d85_5a85, 0x3cde_5c36, 0x3c10_612c,
    ];
    pub const HEAT_7: (u32, u32, u32) = (0x400b_dce9, 0x400b_e955, 0x4040_0000);
    pub const HEAT_16: (u32, u32, u32) = (0x409f_c7a8, 0x40a0_66ac, 0x4040_0000);
    pub const BLUR_9_HASH: u64 = 0x6b52_d7a6_b581_e886;
    pub const RESIZE1_HASH: u64 = 0xdeba_3d02_257b_d6fd;
    pub const RESIZE2_HASH: u64 = 0xc934_43b7_0e3f_bdd5;
    pub const RESIZE3_HASH: u64 = 0xa628_dca6_620f_5bed;
    pub const CROP1_HASH: u64 = 0x4b32_823e_5d7b_734a;
    pub const CROP2_HASH: u64 = 0xd40a_cf8c_8d1d_1fc9;
    pub const ROI_HASH: [[u64; 3]; 2] = [
        [0xadf0_560f_75a2_3d7d, 0x7053_c07d_877c_9e38, 0xbc24_f928_7b09_591a],
        [0xadf0_560f_75a2_3d7d, 0x140d_43dc_5783_4cae, 0x0ce7_5324_5182_edd0],
    ];
}

fn fnv_u32(values: impl IntoIterator<Item = u32>) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for value in values {
        for byte in value.to_le_bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn fnv_bytes(values: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in values {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn float_bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|value| value.to_bits()).collect()
}

#[test]
fn face_math_matches_swift_goldens() {
    use crate::face;
    use face_goldens as g;

    let anchors = face::base_anchors(4);
    for (index, anchor) in anchors.iter().enumerate() {
        assert_eq!(
            [anchor.x1.to_bits(), anchor.y1.to_bits(), anchor.x2.to_bits(), anchor.y2.to_bits()],
            g::ANCHORS_4[index]
        );
    }
    let anchors = face::base_anchors(64);
    for (index, anchor) in anchors.iter().enumerate() {
        assert_eq!(
            [anchor.x1.to_bits(), anchor.y1.to_bits(), anchor.x2.to_bits(), anchor.y2.to_bits()],
            g::ANCHORS_64[index]
        );
    }

    let cases = [
        (face::Box { x1: -16.0, y1: -16.0, x2: 16.0, y2: 16.0 }, (0.001, -0.002, 0.003, -0.004), (1.0, 1.0, 1.0, 1.0), 800.0, 800.0),
        (face::Box { x1: 100.0, y1: 50.0, x2: 164.0, y2: 114.0 }, (0.3, -0.2, 2.5, -2.5), (1.0, 1.0, 1.0, 1.0), 800.0, 800.0),
        (face::Box { x1: 380.0, y1: 280.0, x2: 500.0, y2: 420.0 }, (0.02, -0.4, 0.1, 0.25), (0.1, 0.1, 0.2, 0.2), 800.0, 800.0),
        (face::Box { x1: 5.0, y1: 6.0, x2: 7.0, y2: 8.0 }, (10.0, -10.0, 9.0, -9.0), (0.1, 0.1, 0.2, 0.2), 80.0, 60.0),
    ];
    for (index, &(anchor, deltas, stds, max_width, max_height)) in cases.iter().enumerate() {
        let decoded = face::decode_box(anchor, deltas, stds, max_width, max_height);
        assert_eq!(
            [decoded.x1.to_bits(), decoded.y1.to_bits(), decoded.x2.to_bits(), decoded.y2.to_bits()],
            g::DECODE[index],
            "decode {index}"
        );
    }

    let nms_boxes = [
        face::Box { x1: 0.0, y1: 0.0, x2: 10.0, y2: 10.0 },
        face::Box { x1: 1.0, y1: 1.0, x2: 11.0, y2: 11.0 },
        face::Box { x1: 20.0, y1: 20.0, x2: 30.0, y2: 30.0 },
        face::Box { x1: 0.0, y1: 0.0, x2: 10.0, y2: 10.0 },
        face::Box { x1: 100.0, y1: 100.0, x2: 110.0, y2: 110.0 },
    ];
    let nms_scores = [0.6f32, 0.9, 0.5, 0.6, 0.6];
    assert_eq!(face::nms(&nms_boxes, &nms_scores, 0.5).unwrap(), vec![1, 4, 2]);
    assert_eq!(face::nms(&nms_boxes, &nms_scores, 0.7).unwrap(), vec![1, 0, 4, 2]);
    assert_eq!(face::nms(&nms_boxes, &nms_scores[..4], 0.5), Err(LimitError::InvalidArgument));
    let bad_scores = [0.5f32, f32::NAN, 0.5, 0.5, 0.5];
    assert_eq!(face::nms(&nms_boxes, &bad_scores, 0.5), Err(LimitError::InvalidArgument));

    let levels = [
        face::roi_level(face::Box { x1: 0.0, y1: 0.0, x2: 10.0, y2: 10.0 }).unwrap(),
        face::roi_level(face::Box { x1: 0.0, y1: 0.0, x2: 56.0, y2: 56.0 }).unwrap(),
        face::roi_level(face::Box { x1: 0.0, y1: 0.0, x2: 112.0, y2: 112.0 }).unwrap(),
        face::roi_level(face::Box { x1: 10.0, y1: 20.0, x2: 210.0, y2: 240.0 }).unwrap(),
        face::roi_level(face::Box { x1: 0.0, y1: 0.0, x2: 800.0, y2: 800.0 }).unwrap(),
        face::roi_level(face::Box { x1: 0.0, y1: 0.0, x2: 0.001, y2: 0.001 }).unwrap(),
    ];
    assert_eq!(levels, [0, 0, 1, 1, 3, 0]);

    assert_eq!(float_bits(&face::gaussian_kernel()), g::KERNEL);

    // Blur on a small deterministic 9x9 plane.
    let size = 9usize;
    let mut plane = vec![0.0f32; size * size];
    for y in 0..size {
        for x in 0..size {
            plane[y * size + x] = ((y * 11 + x * 5) % 23) as f32 * 0.125 - 0.75;
        }
    }
    let blurred = face::blur(&plane, size).unwrap();
    assert_eq!(fnv_u32(float_bits(&blurred)), g::BLUR_9_HASH);
    assert_eq!(face::blur(&plane, 8), Err(LimitError::InvalidArgument));

    // DARK heatmap decoding with two equal maxima (first wins the argmax).
    for (size, expected) in [(7usize, g::HEAT_7), (16usize, g::HEAT_16)] {
        let mut heatmap = vec![0.0f32; size * size];
        for y in 0..size {
            for x in 0..size {
                heatmap[y * size + x] = ((y * 7 + x * 3) % 13) as f32 * 0.01;
            }
        }
        let p1 = (size / 3) * size + size / 3;
        let p2 = (size * 3 / 4) * size + size * 3 / 4;
        heatmap[p1] = 3.0;
        heatmap[p2] = 3.0;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let yy = size as i32 / 3 + dy;
                let xx = size as i32 / 3 + dx;
                if yy >= 0 && yy < size as i32 && xx >= 0 && xx < size as i32 {
                    let index = yy as usize * size + xx as usize;
                    heatmap[index] = heatmap[index].max(1.5 - (dy.abs() + dx.abs()) as f32 * 0.25);
                }
            }
        }
        let (x, y, score) = face::decode_heatmap(&heatmap, size).unwrap();
        assert_eq!((x.to_bits(), y.to_bits(), score.to_bits()), expected, "size {size}");
    }
    let nonpos: Vec<f32> = (0..64).map(|i| (i % 9) as f32 - 9.0).map(|v| v * 0.25).collect();
    let (x, y, score) = face::decode_heatmap(&nonpos, 8).unwrap();
    assert_eq!((x.to_bits(), y.to_bits(), score.to_bits()), (0xbf80_0000, 0xbf80_0000, 0xbe80_0000));
    let nans = vec![f32::NAN; 64];
    let (x, y, score) = face::decode_heatmap(&nans, 8).unwrap();
    assert_eq!((x.to_bits(), y.to_bits(), score.to_bits()), (0xbf80_0000, 0xbf80_0000, 0xff80_0000));
    assert_eq!(face::decode_heatmap(&nonpos, 0), Err(LimitError::InvalidArgument));
    assert_eq!(face::decode_heatmap(&nonpos[..63], 8), Err(LimitError::InvalidArgument));

    // Resize goldens.
    let mut source = vec![0u8; 13 * 9 * 3];
    let mut g_state: u32 = 0x1234_5678;
    for byte in &mut source {
        g_state = g_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (g_state >> 24) as u8;
    }
    let resized = face::resize(&source, 13, 9, 7, 5).unwrap();
    assert_eq!(resized.len(), 105);
    assert_eq!(fnv_bytes(&resized), g::RESIZE1_HASH);
    let resized = face::resize(&source, 13, 9, 29, 17).unwrap();
    assert_eq!(resized.len(), 1479);
    assert_eq!(fnv_bytes(&resized), g::RESIZE2_HASH);
    let resized = face::resize(&[10, 20, 30], 1, 1, 3, 2).unwrap();
    assert_eq!(resized, vec![10, 20, 30, 10, 20, 30, 10, 20, 30, 10, 20, 30, 10, 20, 30, 10, 20, 30]);
    assert_eq!(fnv_bytes(&resized), g::RESIZE3_HASH);

    // Crop goldens.
    let mut source = vec![0u8; 17 * 11 * 3];
    let mut g_state: u32 = 0x9e37_79b9;
    for byte in &mut source {
        g_state = g_state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (g_state >> 24) as u8;
    }
    let cropped = face::crop(&source, 17, 11, 8.3, 5.2, 14.5, 16).unwrap();
    assert_eq!(cropped.len(), 768);
    assert_eq!(fnv_bytes(&cropped), g::CROP1_HASH);
    let cropped = face::crop(&source, 17, 11, 2.0, 10.7, 20.0, 12).unwrap();
    assert_eq!(cropped.len(), 432);
    assert_eq!(fnv_bytes(&cropped), g::CROP2_HASH);
    assert_eq!(face::crop(&source, 17, 11, 2.0, 10.7, f32::NAN, 12), Err(LimitError::InvalidArgument));

    // RoIAlign pooled values on two small planes.
    for (case_index, &(height, width)) in [(10usize, 12usize), (7, 9)].iter().enumerate() {
        let mut plane = vec![0.0f32; height * width];
        for y in 0..height {
            for x in 0..width {
                plane[y * width + x] = ((y * 13 + x * 7) % 17) as f32 * 0.25 - 0.5;
            }
        }
        let boxes = [
            face::Box { x1: 3.0, y1: 5.0, x2: 30.0, y2: 22.0 },
            face::Box { x1: 0.0, y1: 0.0, x2: 47.0, y2: 39.0 },
            face::Box { x1: 10.5, y1: 2.25, x2: 18.0, y2: 35.5 },
        ];
        for (box_index, &box_) in boxes.iter().enumerate() {
            let bins = face::roi_align_taps(box_, 0.25, height, width, 7).unwrap();
            assert_eq!(bins.len(), 49);
            let mut values = Vec::new();
            for taps in &bins {
                let mut sum = 0.0f32;
                for tap in taps {
                    sum += plane[tap.offset] * tap.weight;
                }
                values.push(sum);
            }
            assert_eq!(fnv_u32(float_bits(&values)), g::ROI_HASH[case_index][box_index], "roi {case_index} {box_index}");
            if case_index == 0 && box_index == 0 {
                let expect_bin = |bin: usize, expected: &[(usize, u32)]| {
                    let got: Vec<(usize, u32)> =
                        bins[bin].iter().map(|tap| (tap.offset, tap.weight.to_bits())).collect();
                    let expected: Vec<(usize, u32)> = expected.to_vec();
                    assert_eq!(got, expected, "bin {bin}");
                };
                expect_bin(0, &[(12, 0x3e81_cbc1), (13, 0x3f31_6344), (24, 0x3c6b_1a29), (25, 0x3d20_a736)]);
                expect_bin(24, &[(27, 0x3d40_0000), (28, 0x3da0_0000), (39, 0x3ea8_0000), (40, 0x3f0c_0000)]);
                expect_bin(48, &[(54, 0x3e15_e0b1), (55, 0x3e20_facf), (66, 0x3eab_eb17), (67, 0x3eb8_a729)]);
            }
        }
    }
    let bad_box = face::Box { x1: f32::NAN, y1: 0.0, x2: 10.0, y2: 10.0 };
    assert_eq!(face::roi_align_taps(bad_box, 0.25, 10, 10, 7), Err(LimitError::InvalidArgument));
}

#[test]
fn face_image_plans_match_swift_goldens() {
    use crate::face;
    let expected: [(usize, usize, usize, usize, usize, usize); 7] = [
        (1024, 1024, 800, 800, 800, 800),
        (800, 1333, 800, 1333, 800, 1344),
        (1586, 992, 1279, 800, 1280, 800),
        (23, 17, 1082, 800, 1088, 800),
        (300, 100, 1333, 444, 1344, 448),
        (1, 1, 800, 800, 800, 800),
        (10, 10, 800, 800, 800, 800),
    ];
    for &(width, height, new_width, new_height, pad_width, pad_height) in &expected {
        let plan = face::plan_image(width, height).unwrap();
        assert_eq!(
            (plan.width, plan.height, plan.new_width, plan.new_height, plan.pad_width, plan.pad_height),
            (width, height, new_width, new_height, pad_width, pad_height)
        );
        assert_eq!(plan.scale_x.to_bits(), (new_width as f32 / width as f32).to_bits());
        assert_eq!(plan.scale_y.to_bits(), (new_height as f32 / height as f32).to_bits());
    }
    assert_eq!(face::plan_image(1024, 1024).unwrap().scale_x.to_bits(), 0x3f48_0000);
    assert_eq!(face::plan_image(1586, 992).unwrap().scale_x.to_bits(), 0x3f4e_7248);
    assert_eq!(face::plan_image(1586, 992).unwrap().scale_y.to_bits(), 0x3f4e_739d);
    assert_eq!(face::plan_image(10, 10).unwrap().scale_x.to_bits(), 0x42a0_0000);
    assert_eq!(face::plan_image(0, 10), Err(LimitError::InvalidArgument));
    assert_eq!(face::plan_image(10, 0), Err(LimitError::InvalidArgument));
    assert_eq!(face::plan_image(65_536, 10), Err(LimitError::InvalidArgument));
    // Extreme aspect ratios round the short side to zero; Swift's Int(...)
    // would produce a zero-sized input, so Rust rejects it as a limit error.
    assert_eq!(face::plan_image(65_535, 1), Err(LimitError::InvalidArgument));
}

#[test]
fn face_preprocess_rejects_bad_lengths_and_keeps_outputs() {
    use crate::face;
    // Small direct plan (validated manually) keeps the input plane tiny.
    let plan = face::ImagePlan {
        width: 4,
        height: 3,
        new_width: 4,
        new_height: 3,
        pad_width: 32,
        pad_height: 32,
        scale_x: 1.0,
        scale_y: 1.0,
    };
    let rgb: Vec<u8> = (0..(4 * 3 * 3)).map(|i| (i * 19) as u8).collect();
    let mut out = vec![7.0f32; 3 * 32 * 32];
    face::prepare_features_input(&plan, &rgb, &mut out).unwrap();
    // Padding is zero and the resized image fills the top-left 4x3.
    let plane = 32 * 32;
    assert_eq!(out[4], 0.0);
    assert_eq!(out[3 * 32], 0.0);
    assert!(out[..plane].iter().any(|&v| v != 0.0));

    let mut untouched = vec![5.0f32; 3 * 32 * 32];
    assert_eq!(
        face::prepare_features_input(&plan, &rgb[..rgb.len() - 1], &mut untouched),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(
        face::prepare_features_input(&plan, &rgb, &mut untouched[..3 * 32 * 32 - 1]),
        Err(LimitError::InvalidArgument)
    );
    assert!(untouched.iter().all(|&v| v == 5.0));

    let rgb_small: Vec<u8> = (0..(3 * 2 * 3)).map(|i| (i * 11) as u8).collect();
    let mut crop_out = vec![6.0f32; 3 * 256 * 256];
    face::prepare_landmark_input(&rgb_small, 3, 2, 1.5, 1.0, 2.0, &mut crop_out).unwrap();
    assert!(crop_out.iter().any(|&v| v != 0.0));
    let mut crop_untouched = vec![9.0f32; 3 * 256 * 256];
    assert_eq!(
        face::prepare_landmark_input(&rgb_small, 3, 2, 1.5, 1.0, 2.0, &mut crop_untouched[..197]),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(
        face::prepare_landmark_input(&rgb_small[..17], 3, 2, 1.5, 1.0, 2.0, &mut crop_untouched),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(
        face::prepare_landmark_input(&rgb_small, 3, 2, f32::NAN, 1.0, 2.0, &mut crop_untouched),
        Err(LimitError::InvalidArgument)
    );
    assert!(crop_untouched.iter().all(|&v| v == 9.0));
}

// ------------------------------------------------------ PartResampler ---

mod resampler_goldens {
    // Generated from the Swift `PartResampler` (14d2755) with deterministic
    // inputs. Values are FNV-1a 64-bit hashes over little-endian bit patterns
    // (Float32 for weights/outputs, Int64 for starts/counts).
    pub const COEFF_6_4_LANCZOS: (usize, u64, u64, u64) =
        (11, 0xed87_496f_429b_ab84, 0x9aa5_e9da_5365_1285, 0xdb94_edce_094c_832d);
    pub const COEFF_3_5_BILINEAR: (usize, u64, u64, u64) =
        (3, 0xa722_98ab_5c80_1e67, 0x1c93_9b31_7a55_e887, 0x6306_a7e1_1146_7334);
    pub const COEFF_7_2_BOX: (usize, u64, u64, u64) =
        (5, 0xc350_3953_5423_be1, 0x6b22_8fa2_1f9a_4d82, 0x349b_a659_d63f_8068);
    pub const COEFF_5_3_LANCZOS: (usize, u64, u64, u64) =
        (11, 0x81d2_3fd7_003c_2305, 0xb09c_7b67_75e7_95c0, 0xd270_f288_6d40_e314);
    pub const RESAMPLE_BILINEAR_1X4_1X2: [u32; 2] = [0x3fb6_db6e, 0x4092_4924];
    pub const RESAMPLE_LANCZOS_1X5_1X3: [u32; 3] = [0x404d_d2b8, 0x41a0_0000, 0x4213_22d4];
    pub const RESAMPLE_BILINEAR_1X3_1X5: [u32; 5] = [0, 0x4080_0000, 0x4120_0000, 0x4180_0000, 0x41a0_0000];
    pub const RESAMPLE_BOX_1X4_1X2: [u32; 2] = [0x3f80_0000, 0x40a0_0000];
    pub const RESAMPLE_EIGHTBIT_6X12_4X3: [u32; 12] = [
        0x435a_0000, 0x42ea_0000, 0x42fe_0000, 0x4302_0000, 0x42e0_0000, 0x4278_0000,
        0x4288_0000, 0x4286_0000, 0x434a_0000, 0x42ea_0000, 0x4301_0000, 0x42f4_0000,
    ];
    pub const HASH_8BIT_4CH_5X17_4X5: u64 = 0xc3d9_353d_e34c_a992;
    pub const HASH_8BIT_4CH_19X7_6X5: u64 = 0x77bb_4b22_8ec0_0137;
    pub const HASH_4CH_5X4_11X9: u64 = 0x4592_7326_cf0b_f503;
    pub const HASH_1CH_13X11_5X4_BOX: u64 = 0xd9ab_2f50_9e42_218f;
    pub const HASH_SAME_4X6: u64 = 0x25f1_f7ad_df2e_c2bb;
}

fn fnv_f32(values: &[f32]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for value in values {
        for byte in value.to_bits().to_le_bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn fnv_i64(values: &[usize]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &value in values {
        for byte in (value as i64 as u64).to_le_bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

#[test]
fn resampler_coefficients_match_swift() {
    use crate::resampler::{coefficients, Filter};
    let cases = [
        (6, 4, Filter::Lanczos, resampler_goldens::COEFF_6_4_LANCZOS),
        (3, 5, Filter::Bilinear, resampler_goldens::COEFF_3_5_BILINEAR),
        (7, 2, Filter::Box, resampler_goldens::COEFF_7_2_BOX),
        (5, 3, Filter::Lanczos, resampler_goldens::COEFF_5_3_LANCZOS),
    ];
    for (in_size, out_size, filter, (kernel, starts, counts, weights)) in cases {
        let c = coefficients(in_size, out_size, filter).unwrap();
        assert_eq!(c.kernel, kernel, "{in_size}->{out_size} kernel");
        assert_eq!(fnv_i64(&c.starts), starts, "{in_size}->{out_size} starts");
        assert_eq!(fnv_i64(&c.counts), counts, "{in_size}->{out_size} counts");
        assert_eq!(fnv_f32(&c.weights), weights, "{in_size}->{out_size} weights");
    }
    assert_eq!(coefficients(0, 4, Filter::Box).map(|_| ()), Err(LimitError::InvalidArgument));
    assert_eq!(coefficients(4, 0, Filter::Box).map(|_| ()), Err(LimitError::InvalidArgument));
}

#[test]
fn resampler_matches_swift_and_pillow_goldens() {
    use crate::resampler::{resample, Filter};
    let bits = |values: Vec<f32>| -> Vec<u32> { values.iter().map(|v| v.to_bits()).collect() };
    let bilinear = resample(vec![0.0, 2.0, 4.0, 6.0], 1, 4, 1, 2, 1, Filter::Bilinear, false).unwrap();
    assert_eq!(bits(bilinear), resampler_goldens::RESAMPLE_BILINEAR_1X4_1X2);
    let lanczos = resample(vec![0.0, 10.0, 20.0, 30.0, 40.0], 1, 5, 1, 3, 1, Filter::Lanczos, false).unwrap();
    assert_eq!(bits(lanczos), resampler_goldens::RESAMPLE_LANCZOS_1X5_1X3);
    let up = resample(vec![0.0, 10.0, 20.0], 1, 3, 1, 5, 1, Filter::Bilinear, false).unwrap();
    assert_eq!(bits(up), resampler_goldens::RESAMPLE_BILINEAR_1X3_1X5);
    let boxed = resample(vec![0.0, 2.0, 4.0, 6.0], 1, 4, 1, 2, 1, Filter::Box, false).unwrap();
    assert_eq!(bits(boxed), resampler_goldens::RESAMPLE_BOX_1X4_1X2);

    let eight_source: [f32; 72] = [
        255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0,
        255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0,
        255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0,
        255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0,
        255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 255.0, 0.0, 255.0, 0.0, 255.0, 0.0,
    ];
    let eight = resample(eight_source.to_vec(), 1, 6, 12, 4, 3, Filter::Lanczos, true).unwrap();
    assert_eq!(bits(eight), resampler_goldens::RESAMPLE_EIGHTBIT_6X12_4X3);

    let src4a: Vec<f32> = (0..(4 * 5 * 17)).map(|i| ((i * 73 + 19) % 256) as f32).collect();
    let out4a = resample(src4a, 4, 5, 17, 4, 5, Filter::Lanczos, true).unwrap();
    assert_eq!(fnv_f32(&out4a), resampler_goldens::HASH_8BIT_4CH_5X17_4X5);
    let src4b: Vec<f32> = (0..(4 * 19 * 7)).map(|i| ((i * 41 + 7) % 251) as f32).collect();
    let out4b = resample(src4b, 4, 19, 7, 6, 5, Filter::Bilinear, true).unwrap();
    assert_eq!(fnv_f32(&out4b), resampler_goldens::HASH_8BIT_4CH_19X7_6X5);
    let src4c: Vec<f32> = (0..(4 * 5 * 4)).map(|i| ((i * 17 + 3) % 97) as f32 / 7.0).collect();
    let out4c = resample(src4c, 4, 5, 4, 11, 9, Filter::Lanczos, false).unwrap();
    assert_eq!(fnv_f32(&out4c), resampler_goldens::HASH_4CH_5X4_11X9);
    let src1d: Vec<f32> = (0..(13 * 11)).map(|i| ((i * 29 + 5) % 131) as f32 / 9.0).collect();
    let out1d = resample(src1d, 1, 13, 11, 5, 4, Filter::Box, false).unwrap();
    assert_eq!(fnv_f32(&out1d), resampler_goldens::HASH_1CH_13X11_5X4_BOX);
    let same: Vec<f32> = (0..24).map(|i| i as f32 * 0.125).collect();
    let out_same = resample(same.clone(), 1, 4, 6, 4, 6, Filter::Lanczos, true).unwrap();
    assert_eq!(fnv_f32(&out_same), resampler_goldens::HASH_SAME_4X6);
    assert_eq!(out_same, same);
}

#[test]
fn resampler_limits_and_lengths_are_checked() {
    use crate::resampler::{coefficients, resample, Filter};
    assert_eq!(
        resample(vec![0.0; 7], 1, 4, 1, 2, 1, Filter::Box, false).map(|_| ()),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(
        resample(vec![], 1, 4, 0, 2, 1, Filter::Box, false).map(|_| ()),
        Err(LimitError::InvalidArgument)
    );
    assert_eq!(coefficients(65_536, 2, Filter::Box).map(|_| ()), Err(LimitError::InvalidArgument));
}
