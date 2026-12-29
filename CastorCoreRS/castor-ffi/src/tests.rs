//! Unit tests for the C ABI panic policy and output-parameter contract.
//!
//! These compile only under `cargo test`; none of the test-only probes below
//! are part of the release static library.

use super::*;
use crate::{conversation, format, gif, infer, install, motion, player, raster, surface};

// --------------------------------------------------- test-only probes ---

crate::castor_ffi! {
    fn castor_test_panic() -> i32 {
        panic!("test panic probe");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_usize() -> usize {
        panic!("test panic probe");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_gif(handle: *mut gif::CastorGifWriter) handle(handle) -> i32 {
        let _ = handle;
        panic!("test gif handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_motion(controller: *mut motion::CastorMotionController) handle(controller) -> i32 {
        let _ = controller;
        panic!("test motion handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_deformer(deformer: *mut player::CastorDeformer) handle(deformer) -> i32 {
        let _ = deformer;
        panic!("test deformer handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_rasterizer(rasterizer: *mut raster::CastorRasterizer) handle(rasterizer) -> i32 {
        let _ = rasterizer;
        panic!("test rasterizer handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_texture(texture: *mut raster::CastorRasterTexture) handle(texture) -> i32 {
        let _ = texture;
        panic!("test texture handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_surface_rig(rig: *mut surface::CastorSurfaceRig) handle(rig) -> i32 {
        let _ = rig;
        panic!("test surface rig panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_following_hair(result: *mut rig::CastorFollowingHair) handle(result) -> i32 {
        let _ = result;
        panic!("test following hair panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_layers(layers: *mut rig::CastorLayers) handle(layers) -> i32 {
        let _ = layers;
        panic!("test layers handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_install_flow(handle: *mut install::CastorInstallHandle) handle(handle) -> i32 {
        let _ = handle;
        panic!("install flow handle panic");
    }
}

crate::castor_ffi! {
    fn castor_test_infer_work_status(work: *const infer::CastorInferWork) handle(work) -> i32 {
        let _ = work;
        crate::CASTOR_OK
    }
}

crate::castor_ffi! {
    fn castor_test_panic_on_infer_work(work: *mut infer::CastorInferWork) handle(work) -> i32 {
        let _ = work;
        panic!("test infer work handle panic");
    }
}

// -------------------------------------------------------------- helpers ---

unsafe fn new_motion_controller() -> *mut motion::CastorMotionController {
    const IDS: [&str; 20] = [
        "angleX",
        "angleY",
        "angleZ",
        "eyeLeftOpen",
        "eyeRightOpen",
        "eyeBallX",
        "eyeBallY",
        "mouthOpen",
        "mouthForm",
        "bodyAngleX",
        "bodyAngleZ",
        "bodyY",
        "breath",
        "shoulderY",
        "armLeftSway",
        "armRightSway",
        "touchSquash",
        "armLeftAngle",
        "armRightAngle",
        "eyebrowY",
    ];
    let mut names = Vec::new();
    for id in IDS {
        names.extend_from_slice(id.as_bytes());
        names.push(0);
    }
    let count = IDS.len();
    let has_descriptor = vec![0u8; count];
    let minimums = vec![0.0f32; count];
    let maximums = vec![0.0f32; count];
    let defaults = vec![0.0f32; count];
    let configuration = motion::CastorMotionConfiguration {
        seed: 1,
        sneeze_interval: 5.0,
        hesitation: 0.3,
        responsiveness: 1.0,
        idle_amplitude: 1.0,
        blink_rate: 1.0,
        fidget_rate: 1.0,
        shyness: 0.4,
        expressiveness: 1.0,
        micro_actions_enabled: 0,
        head_turn_gain: 1.0,
    };
    let mut controller: *mut motion::CastorMotionController = std::ptr::null_mut();
    let status = motion::castor_motion_controller_create(
        names.as_ptr(),
        names.len(),
        count,
        has_descriptor.as_ptr(),
        minimums.as_ptr(),
        maximums.as_ptr(),
        defaults.as_ptr(),
        &configuration,
        std::ptr::null(),
        0,
        &mut controller,
    );
    assert_eq!(status, CASTOR_OK);
    assert!(!controller.is_null());
    controller
}

fn minimal_rig_blob() -> Vec<u8> {
    let mut blob = Vec::new();
    blob.extend_from_slice(b"CRIG");
    blob.extend_from_slice(&2u32.to_le_bytes());
    blob.extend_from_slice(&0u32.to_le_bytes()); // parameter count
    blob.extend_from_slice(&(-1i32).to_le_bytes()); // angleY index
    blob.extend_from_slice(&1u32.to_le_bytes()); // part count
    blob.push(0); // PartKind::Body
    blob.extend_from_slice(&(-1i32).to_le_bytes()); // parent
    for value in [0.0f64, 0.0, 10.0, 10.0] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.5f32, 0.5] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    blob.extend_from_slice(&1u32.to_le_bytes()); // vertex count
    for value in [1.0f32, 2.0] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    blob.extend_from_slice(&0.0f32.to_le_bytes()); // depth
    blob.extend_from_slice(&1i64.to_le_bytes()); // columns
    blob.extend_from_slice(&1i64.to_le_bytes()); // rows
    blob.extend_from_slice(&0u32.to_le_bytes()); // op count
    blob
}

// --------------------------------------------------------------- tests ---

#[test]
fn abi_version_matches_header() {
    assert_eq!(unsafe { castor_core_abi_version() }, 28);
}

#[test]
fn version_strings_are_nul_terminated_statics() {
    unsafe {
        let core = castor_core_version();
        assert!(!core.is_null());
        assert_eq!(std::slice::from_raw_parts(core, 6), b"0.2.0\0");
        let gif_version = gif::castor_gif_core_version();
        assert!(!gif_version.is_null());
        assert_eq!(std::slice::from_raw_parts(gif_version, 6), b"0.1.0\0");
    }
}

#[test]
fn panicking_probe_returns_fallback_instead_of_unwinding() {
    assert_eq!(unsafe { castor_test_panic() }, CASTOR_INTERNAL_ERROR);
    assert_eq!(unsafe { castor_test_panic_usize() }, 0);
}

#[test]
fn gif_writer_panics_poison_handle_and_destroy_still_frees() {
    unsafe {
        let mut handle: *mut gif::CastorGifWriter = std::ptr::null_mut();
        assert_eq!(gif::castor_gif_writer_create(2, 2, &mut handle), gif::CASTOR_GIF_OK);
        assert!(!handle.is_null());
        assert!(gif::castor_gif_writer_size(handle) > 0);

        assert_eq!(castor_test_panic_on_gif(handle), CASTOR_INTERNAL_ERROR);
        assert_eq!(gif::castor_gif_writer_size(handle), 0);

        let mut data = 1usize as *mut u8;
        let mut length = 0x1234usize;
        assert_eq!(gif::castor_gif_writer_finish(handle, &mut data, &mut length), CASTOR_INTERNAL_ERROR);
        assert_eq!(data as usize, 1);
        assert_eq!(length, 0x1234);

        let frame = [0u8; 2 * 2 * 4];
        let mut preview = [0xAAu8; 2 * 2 * 4];
        assert_eq!(
            gif::castor_gif_writer_append(
                handle,
                frame.as_ptr(),
                frame.len(),
                5,
                preview.as_mut_ptr(),
                preview.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert!(preview.iter().all(|&b| b == 0xAA));

        // Destroy must free a poisoned handle without tripping the poison gate.
        gif::castor_gif_writer_destroy(handle);
    }
}

#[test]
fn motion_controller_panics_poison_handle_and_destroy_still_frees() {
    unsafe {
        let controller = new_motion_controller();
        let inputs: motion::CastorMotionInputs = std::mem::zeroed();
        let mut values = vec![0f32; 20];
        let mut present = vec![0u8; 20];

        // Healthy handle still works through the macro.
        assert_eq!(
            motion::castor_motion_controller_update(
                controller,
                0.0,
                &inputs,
                values.as_mut_ptr(),
                present.as_mut_ptr(),
                values.len(),
            ),
            CASTOR_OK
        );

        assert_eq!(castor_test_panic_on_motion(controller), CASTOR_INTERNAL_ERROR);

        let mut poisoned_values = vec![11.0f32; 20];
        let mut poisoned_present = vec![0x55u8; 20];
        assert_eq!(
            motion::castor_motion_controller_update(
                controller,
                1.0,
                &inputs,
                poisoned_values.as_mut_ptr(),
                poisoned_present.as_mut_ptr(),
                poisoned_values.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert!(poisoned_values.iter().all(|&v| v == 11.0));
        assert!(poisoned_present.iter().all(|&v| v == 0x55));

        assert_eq!(motion::castor_motion_controller_nod_count(controller), 0);
        // Behavior code 0 = idle; 3 would read as "speaking", not an error.
        assert_eq!(motion::castor_motion_controller_applied_behavior(controller), 0);
        assert_eq!(motion::castor_motion_controller_history_count(controller), 0);

        let mut kind = 77i32;
        let mut start = 88.0f64;
        assert_eq!(
            motion::castor_motion_controller_history_entry(controller, 0, &mut kind, &mut start),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(kind, 77);
        assert_eq!(start, 88.0);

        motion::castor_motion_controller_request_sneeze(controller);
        motion::castor_motion_controller_request_micro_action(controller, 1);

        motion::castor_motion_controller_destroy(controller);
    }
}

#[test]
fn deformer_panics_poison_handle_and_destroy_still_frees() {
    unsafe {
        let blob = minimal_rig_blob();
        let mut deformer: *mut player::CastorDeformer = std::ptr::null_mut();
        assert_eq!(
            player::castor_deformer_create(blob.as_ptr(), blob.len(), &mut deformer),
            CASTOR_OK
        );
        assert!(!deformer.is_null());
        assert_eq!(player::castor_deformer_vertex_count(deformer), 1);

        let mut out = [7.0f32; 3];
        assert_eq!(
            player::castor_deformer_evaluate(
                deformer,
                std::ptr::null(),
                0,
                out.as_mut_ptr(),
                out.len(),
            ),
            CASTOR_OK
        );

        assert_eq!(castor_test_panic_on_deformer(deformer), CASTOR_INTERNAL_ERROR);
        assert_eq!(player::castor_deformer_vertex_count(deformer), 0);

        let mut untouched = [33.0f32; 3];
        assert_eq!(
            player::castor_deformer_evaluate(
                deformer,
                std::ptr::null(),
                0,
                untouched.as_mut_ptr(),
                untouched.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert!(untouched.iter().all(|&v| v == 33.0));

        player::castor_deformer_destroy(deformer);
    }
}

#[test]
fn raster_handles_panic_poison_and_destroy_still_frees() {
    unsafe {
        let pixels = [1.0f32, 0.0, 0.0, 1.0];
        let mut texture: *mut raster::CastorRasterTexture = std::ptr::null_mut();
        assert_eq!(
            raster::castor_raster_texture_create(1, 1, pixels.as_ptr(), pixels.len(), &mut texture),
            CASTOR_OK
        );
        assert!(!texture.is_null());

        let mut rasterizer: *mut raster::CastorRasterizer = std::ptr::null_mut();
        assert_eq!(raster::castor_rasterizer_create(&mut rasterizer), CASTOR_OK);
        assert!(!rasterizer.is_null());

        // Poison the texture.
        assert_eq!(castor_test_panic_on_texture(texture), CASTOR_INTERNAL_ERROR);

        let mut width = 77u32;
        let mut height = 88u32;
        assert_eq!(
            raster::castor_raster_texture_size(texture, &mut width, &mut height),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!((width, height), (77, 88));

        let mut reduced = 1usize as *mut raster::CastorRasterTexture;
        assert_eq!(
            raster::castor_raster_texture_reduced(texture, 2, &mut reduced),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(reduced as usize, 1);

        let poisoned_part = raster::CastorRasterPart {
            texture,
            opacity: 1.0,
            screen_xyz: std::ptr::null(),
            vertex_count: 0,
            uvs: std::ptr::null(),
            uv_count: 0,
            indices: std::ptr::null(),
            index_count: 0,
            light: std::ptr::null(),
            light_count: 0,
        };
        let mut bgra = [0xABu8; 4];
        assert_eq!(
            raster::castor_rasterizer_render(
                rasterizer,
                1,
                1,
                &poisoned_part,
                1,
                0,
                1.0,
                0.5,
                0.0,
                bgra.as_mut_ptr(),
                bgra.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert!(bgra.iter().all(|&b| b == 0xAB));

        // A healthy texture still renders with the healthy rasterizer, so the
        // rejected render did not poison the rasterizer.
        let mut healthy_texture: *mut raster::CastorRasterTexture = std::ptr::null_mut();
        assert_eq!(
            raster::castor_raster_texture_create(1, 1, pixels.as_ptr(), pixels.len(), &mut healthy_texture),
            CASTOR_OK
        );
        let healthy_part = raster::CastorRasterPart {
            texture: healthy_texture,
            opacity: 1.0,
            screen_xyz: std::ptr::null(),
            vertex_count: 0,
            uvs: std::ptr::null(),
            uv_count: 0,
            indices: std::ptr::null(),
            index_count: 0,
            light: std::ptr::null(),
            light_count: 0,
        };
        assert_eq!(
            raster::castor_rasterizer_render(
                rasterizer,
                1,
                1,
                &healthy_part,
                1,
                0,
                1.0,
                0.5,
                0.0,
                bgra.as_mut_ptr(),
                bgra.len(),
            ),
            CASTOR_OK
        );

        // Poison the rasterizer; later renders are rejected without touching output.
        assert_eq!(castor_test_panic_on_rasterizer(rasterizer), CASTOR_INTERNAL_ERROR);
        let mut untouched = [0xCDu8; 4];
        assert_eq!(
            raster::castor_rasterizer_render(
                rasterizer,
                1,
                1,
                &healthy_part,
                1,
                0,
                1.0,
                0.5,
                0.0,
                untouched.as_mut_ptr(),
                untouched.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert!(untouched.iter().all(|&b| b == 0xCD));

        raster::castor_rasterizer_destroy(rasterizer);
        raster::castor_raster_texture_destroy(texture);
        raster::castor_raster_texture_destroy(healthy_texture);
    }
}

#[test]
fn output_parameters_untouched_on_validation_failure() {
    unsafe {
        let mut out_writer = 1usize as *mut gif::CastorGifWriter;
        assert_eq!(
            gif::castor_gif_writer_create(0, 4, &mut out_writer),
            gif::CASTOR_GIF_INVALID_ARGUMENT
        );
        assert_eq!(out_writer as usize, 1);

        let mut width = 77u32;
        let mut height = 88u32;
        assert_eq!(
            raster::castor_raster_texture_size(std::ptr::null(), &mut width, &mut height),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((width, height), (77, 88));

        let controller = new_motion_controller();
        let inputs: motion::CastorMotionInputs = std::mem::zeroed();
        let mut values = [11.0f32; 20];
        let mut present = [0x55u8; 20];
        assert_eq!(
            motion::castor_motion_controller_update(
                controller,
                0.0,
                &inputs,
                values.as_mut_ptr(),
                present.as_mut_ptr(),
                3,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(values.iter().all(|&v| v == 11.0));
        assert!(present.iter().all(|&v| v == 0x55));

        let mut kind = 77i32;
        let mut start = 88.0f64;
        assert_eq!(
            motion::castor_motion_controller_history_entry(controller, 99, &mut kind, &mut start),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((kind, start), (77, 88.0));
        motion::castor_motion_controller_destroy(controller);

        let mut out_count = 99usize;
        let mut components = [123u64; 6];
        assert_eq!(
            crate::rig::castor_rig_subject_components(
                std::ptr::null(),
                4,
                2,
                2,
                components.as_mut_ptr(),
                1,
                &mut out_count,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out_count, 99);
        assert!(components.iter().all(|&v| v == 123));

        let mut offsets = [9.0f32; 10];
        assert_eq!(
            crate::rig::castor_rig_mouth_warp_keyforms(
                std::ptr::null(),
                1,
                offsets.as_mut_ptr(),
                offsets.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_mouth_cavity_keyforms(
                std::ptr::null(),
                1,
                offsets.as_mut_ptr(),
                offsets.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(offsets.iter().all(|&v| v == 9.0));
    }
}

#[test]
fn raster_alpha_and_light_count_validation() {
    unsafe {
        let pixels = [0.2f32, 0.1, 0.05, 0.5];
        let mut texture: *mut raster::CastorRasterTexture = std::ptr::null_mut();
        assert_eq!(
            raster::castor_raster_texture_create(1, 1, pixels.as_ptr(), pixels.len(), &mut texture),
            CASTOR_OK
        );
        let mut alpha = 99.0f32;
        assert_eq!(raster::castor_raster_texture_alpha(texture, 0.5, 0.5, &mut alpha), CASTOR_OK);
        assert!((alpha - 0.5).abs() < 1e-6, "alpha was {alpha}");
        let mut untouched = 7.0f32;
        assert_eq!(
            raster::castor_raster_texture_alpha(std::ptr::null(), 0.5, 0.5, &mut untouched),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(untouched, 7.0);

        let mut rasterizer: *mut raster::CastorRasterizer = std::ptr::null_mut();
        assert_eq!(raster::castor_rasterizer_create(&mut rasterizer), CASTOR_OK);
        let light = [1.0f32];
        let bad = raster::CastorRasterPart {
            texture,
            opacity: 1.0,
            screen_xyz: std::ptr::null(),
            vertex_count: 0,
            uvs: std::ptr::null(),
            uv_count: 0,
            indices: std::ptr::null(),
            index_count: 0,
            light: light.as_ptr(),
            light_count: 1,
        };
        let mut bgra = [0xABu8; 4];
        assert_eq!(
            raster::castor_rasterizer_render(rasterizer, 1, 1, &bad, 1, 0, 1.0, 0.5, 0.0, bgra.as_mut_ptr(), 4),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(bgra.iter().all(|&b| b == 0xAB));

        let good = raster::CastorRasterPart { light: std::ptr::null(), light_count: 0, ..bad };
        assert_eq!(
            raster::castor_rasterizer_render(rasterizer, 1, 1, &good, 1, 0, 1.0, 0.5, 0.0, bgra.as_mut_ptr(), 4),
            CASTOR_OK
        );
        raster::castor_rasterizer_destroy(rasterizer);
        raster::castor_raster_texture_destroy(texture);
    }
}

#[test]
fn ffi_size_limits_reject_oversized_inputs() {
    unsafe {
        let pixels = [0.0f32; 4];
        let mut texture: *mut raster::CastorRasterTexture = 1usize as *mut _;
        assert_eq!(
            raster::castor_raster_texture_create(65_536, 1, pixels.as_ptr(), 4, &mut texture),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(texture as usize, 1);
        assert_eq!(
            raster::castor_raster_texture_create(65_535, 65_535, pixels.as_ptr(), 4, &mut texture),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(texture as usize, 1);

        let mut writer = 1usize as *mut gif::CastorGifWriter;
        assert_eq!(gif::castor_gif_writer_create(65_536, 1, &mut writer), gif::CASTOR_GIF_INVALID_ARGUMENT);
        assert_eq!(writer as usize, 1);
        let mut large = std::ptr::null_mut();
        assert_eq!(gif::castor_gif_writer_create(65_535, 65_535, &mut large), gif::CASTOR_GIF_OK);
        assert!(!large.is_null());
        // A frame with the wrong length is rejected before touching the buffers.
        let mut preview = [0u8; 4];
        assert_eq!(
            gif::castor_gif_writer_append(large, pixels.as_ptr() as *const u8, 4, 5, preview.as_mut_ptr(), 4),
            gif::CASTOR_GIF_INVALID_ARGUMENT
        );
        gif::castor_gif_writer_destroy(large);

        let blob = minimal_rig_blob();
        let mut deformer = 1usize as *mut player::CastorDeformer;
        assert_eq!(
            player::castor_deformer_create(blob.as_ptr(), 256 * 1024 * 1024 + 1, &mut deformer),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(deformer as usize, 1);
        let mut old = blob.clone();
        old[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            player::castor_deformer_create(old.as_ptr(), old.len(), &mut deformer),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(deformer as usize, 1);
        assert_eq!(player::castor_deformer_create(blob.as_ptr(), blob.len(), &mut deformer), CASTOR_OK);
        player::castor_deformer_destroy(deformer);
    }
}

#[test]
fn motion_and_lipsync_size_limits() {
    unsafe {
        let names = [0u8; 4];
        let bytes = [0u8; 4];
        let floats = [0.0f32; 4];
        let config: motion::CastorMotionConfiguration = std::mem::zeroed();
        let mut controller: *mut motion::CastorMotionController = 1usize as *mut _;
        // Over the parameter budget: rejected before reading the name table.
        assert_eq!(
            motion::castor_motion_controller_create(
                names.as_ptr(), 4, 4097,
                bytes.as_ptr(), floats.as_ptr(), floats.as_ptr(), floats.as_ptr(),
                &config, std::ptr::null(), 0, &mut controller,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(controller as usize, 1);
        // Over the byte and channel budgets.
        assert_eq!(
            motion::castor_motion_controller_create(
                names.as_ptr(), (1 << 20) + 1, 1,
                bytes.as_ptr(), floats.as_ptr(), floats.as_ptr(), floats.as_ptr(),
                &config, std::ptr::null(), 0, &mut controller,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            motion::castor_motion_controller_create(
                names.as_ptr(), 4, 1,
                bytes.as_ptr(), floats.as_ptr(), floats.as_ptr(), floats.as_ptr(),
                &config, floats.as_ptr() as *const motion::CastorMotionSwayChannel, 257, &mut controller,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(controller as usize, 1);

        // Appending unregistered parameters stops at the same 4096 ceiling and
        // leaves the controller usable.
        let controller = new_motion_controller();
        let mut index = 0usize;
        for _ in 0..(4096 - 20) {
            assert_eq!(motion::castor_motion_controller_add_parameter(controller, &mut index), CASTOR_OK);
        }
        assert_eq!(index, 4095);
        index = 77;
        assert_eq!(motion::castor_motion_controller_add_parameter(controller, &mut index), CASTOR_INVALID_ARGUMENT);
        assert_eq!(index, 77);

        let inputs: motion::CastorMotionInputs = std::mem::zeroed();
        let mut values = vec![0f32; 4096];
        let mut present = vec![0u8; 4096];
        assert_eq!(
            motion::castor_motion_controller_update(
                controller, 0.0, &inputs, values.as_mut_ptr(), present.as_mut_ptr(), values.len(),
            ),
            CASTOR_OK
        );
        assert_eq!(motion::castor_motion_controller_nod_count(controller), 0);
        motion::castor_motion_controller_destroy(controller);

        // Lip-sync timeline ceilings and validation order.
        let samples = [0.0f32; 4];
        let mut open = [7.0f32; 4];
        let mut form = [8.0f32; 4];
        assert_eq!(motion::castor_lipsync_timeline_frame_count((1 << 26) + 1, 48_000.0, 60.0), 0);
        assert_eq!(
            motion::castor_lipsync_timeline(
                samples.as_ptr(), (1 << 26) + 1, 48_000.0, 60.0,
                open.as_mut_ptr(), form.as_mut_ptr(), open.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(open.iter().all(|&v| v == 7.0) && form.iter().all(|&v| v == 8.0));
        assert_eq!(
            motion::castor_lipsync_timeline(
                samples.as_ptr(), 4, 48_000.0, f64::NAN,
                open.as_mut_ptr(), form.as_mut_ptr(), open.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
    }
}

#[test]
fn raster_rgba8_texture_flattens_like_float_texture() {
    unsafe {
        // 2x1: premultiply and validate limits/arguments without writing on error.
        let rgba = [255u8, 128, 64, 128, 10, 20, 30, 0];
        let mut texture: *mut raster::CastorRasterTexture = std::ptr::null_mut();
        assert_eq!(
            raster::castor_raster_texture_create_rgba8(2, 1, rgba.as_ptr(), rgba.len(), &mut texture),
            CASTOR_OK
        );
        assert!(!texture.is_null());
        let mut alpha = 0f32;
        assert_eq!(raster::castor_raster_texture_alpha(texture, 0.125, 0.5, &mut alpha), CASTOR_OK);
        assert_eq!(alpha, 128.0 / 255.0);
        let mut width = 0u32;
        let mut height = 0u32;
        assert_eq!(raster::castor_raster_texture_size(texture, &mut width, &mut height), CASTOR_OK);
        assert_eq!((width, height), (2, 1));

        let mut untouched = 7usize as *mut raster::CastorRasterTexture;
        assert_eq!(
            raster::castor_raster_texture_create_rgba8(2, 1, rgba.as_ptr(), 7, &mut untouched),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(untouched as usize, 7);
        assert_eq!(
            raster::castor_raster_texture_create_rgba8(0, 1, rgba.as_ptr(), rgba.len(), &mut untouched),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            raster::castor_raster_texture_create_rgba8(65536, 1, rgba.as_ptr(), rgba.len(), &mut untouched),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(untouched as usize, 7);
        raster::castor_raster_texture_destroy(texture);
    }
}

fn empty_surface_rig_blob() -> Vec<u8> {
    let mut blob = Vec::new();
    blob.extend_from_slice(b"CSUR");
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&0i64.to_le_bytes());
    blob.extend_from_slice(&0i64.to_le_bytes());
    blob.extend_from_slice(&0u32.to_le_bytes());
    blob.extend_from_slice(&0u32.to_le_bytes());
    blob
}

#[test]
fn surface_rig_handles_validate_poison_and_free() {
    unsafe {
        let blob = empty_surface_rig_blob();
        let mut rig = 1usize as *mut surface::CastorSurfaceRig;
        assert_eq!(
            surface::castor_surface_rig_create(std::ptr::null(), blob.len(), &mut rig),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(rig as usize, 1);
        assert_eq!(
            surface::castor_surface_rig_create(blob.as_ptr(), blob.len(), std::ptr::null_mut()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut bad = blob.clone();
        bad[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            surface::castor_surface_rig_create(bad.as_ptr(), bad.len(), &mut rig),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(rig as usize, 1);
        assert_eq!(
            surface::castor_surface_rig_create(blob.as_ptr(), 128 * 1024 * 1024 + 1, &mut rig),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(rig as usize, 1);

        assert_eq!(surface::castor_surface_rig_create(blob.as_ptr(), blob.len(), &mut rig), CASTOR_OK);
        assert!(!rig.is_null());
        // An empty rig's hit with null inputs reports invalid arguments and
        // leaves the output untouched.
        let mut out = surface::CastorSurfaceGrip {
            found: 7,
            part_index: 9,
            response: 3,
            separated: 1,
            uses_patch: 1,
            reserved: 0,
            start_x: 1.0,
            start_y: 2.0,
            edge: 0.5,
            radius: 0.25,
            triangle: [1, 2, 3],
            weights: [0.1, 0.2, 0.7],
        };
        assert_eq!(
            surface::castor_surface_grip_hit(
                rig, std::ptr::null(), 0, std::ptr::null(), std::ptr::null(),
                std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0,
                std::ptr::null(), std::ptr::null(), 0, std::ptr::null(),
                std::ptr::null(), 0, 0.0, 0.0, None, std::ptr::null_mut(), &mut out,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out.found, 7);
        assert_eq!(out.triangle, [1, 2, 3]);

        assert_eq!(castor_test_panic_on_surface_rig(rig), CASTOR_INTERNAL_ERROR);
        let mut poisoned_out = out;
        assert_eq!(
            surface::castor_surface_grip_hit(
                rig, std::ptr::null(), 0, std::ptr::null(), std::ptr::null(),
                std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0,
                std::ptr::null(), std::ptr::null(), 0, std::ptr::null(),
                std::ptr::null(), 0, 0.0, 0.0, None, std::ptr::null_mut(), &mut poisoned_out,
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(poisoned_out.found, 7);
        surface::castor_surface_rig_destroy(rig);
    }
}

#[test]
fn surface_ffi_validates_inputs_and_keeps_outputs_untouched() {
    unsafe {
        assert_eq!(surface::castor_surface_interaction_init(std::ptr::null_mut()), CASTOR_INVALID_ARGUMENT);
        let mut state = surface::CastorSurfaceInteractionState {
            grip: std::mem::zeroed(),
            has_grip: 0,
            has_held: 0,
            has_time: 0,
            reserved: 0,
            hand_x: 0.0,
            hand_y: 0.0,
            pin_value_x: 0.0,
            pin_value_y: 0.0,
            pin_velocity_x: 0.0,
            pin_velocity_y: 0.0,
            pin_frequency: 0.0,
            pin_damping_ratio: 0.0,
            lift_value: 0.0,
            lift_velocity: 0.0,
            lift_frequency: 0.0,
            lift_damping_ratio: 0.0,
            skirt_value_x: 0.0,
            skirt_value_y: 0.0,
            skirt_velocity_x: 0.0,
            skirt_velocity_y: 0.0,
            skirt_frequency: 0.0,
            skirt_damping_ratio: 0.0,
            time: 0.0,
        };
        assert_eq!(surface::castor_surface_interaction_init(&mut state), CASTOR_OK);
        assert_eq!(state.pin_frequency, 1.0);
        assert_eq!(state.lift_frequency, 1.0);
        assert_eq!(state.skirt_frequency, 2.45);
        assert_eq!(state.skirt_damping_ratio, 0.48);
        assert_eq!(surface::castor_surface_interaction_move(std::ptr::null_mut(), 1.0, 2.0), CASTOR_INVALID_ARGUMENT);
        assert_eq!(surface::castor_surface_interaction_end(std::ptr::null_mut()), CASTOR_INVALID_ARGUMENT);
        assert_eq!(surface::castor_surface_interaction_begin(std::ptr::null_mut(), std::ptr::null()), CASTOR_INVALID_ARGUMENT);
        let mut result = surface::CastorSurfacePoseResult {
            action: 99,
            grip_cleared: 9,
            translation_x: 1.0,
            translation_y: 2.0,
            depth: 3.0,
            drape_x: 4.0,
            drape_y: 5.0,
        };
        assert_eq!(
            surface::castor_surface_interaction_update(std::ptr::null_mut(), 0.0, &mut result),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(result.action, 99);
        // A valid update on an empty state with no grip keeps the pose and
        // records the time; a non-finite time changes nothing.
        assert_eq!(surface::castor_surface_interaction_update(&mut state, 2.0, &mut result), CASTOR_OK);
        assert_eq!(result.action, 0);
        assert_eq!(state.has_time, 1);
        assert_eq!(state.time, 2.0);
        let saved_time = state.time;
        assert_eq!(surface::castor_surface_interaction_update(&mut state, f64::NAN, &mut result), CASTOR_OK);
        assert_eq!(state.time, saved_time);

        let mut values = [11.0f32; 9];
        let mut present = [0x55u8; 9];
        let grip = surface::CastorSurfaceGrip::empty();
        assert_eq!(
            surface::castor_surface_apply_posture(
                std::ptr::null(), std::ptr::null(), 0, 1.0, 1.0,
                values.as_mut_ptr(), present.as_mut_ptr(), 9,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(values.iter().all(|&v| v == 11.0) && present.iter().all(|&v| v == 0x55));
        assert_eq!(
            surface::castor_surface_apply_posture(
                &grip, std::ptr::null(), 0, 1.0, 1.0,
                values.as_mut_ptr(), present.as_mut_ptr(), 8,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(values.iter().all(|&v| v == 11.0) && present.iter().all(|&v| v == 0x55));

        let mut cloth = surface::CastorClothGrip {
            found: 5,
            part_index: 4,
            grab: 3,
            grab_y: 2,
            pull: 1,
            pull_x: 0,
            pull_y: 0,
            grab_value_x: 1.0,
            grab_value_y: 1.0,
            start_x: 1.0,
            start_y: 1.0,
            reach_x: 1.0,
            reach_y: 1.0,
        };
        assert_eq!(
            surface::castor_surface_cloth_grip_grab(
                std::ptr::null(), 0.0, 0.0, None, std::ptr::null_mut(), &mut cloth,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(cloth.found, 5);

        // Frees are safe on null and on an already zeroed mesh.
        surface::castor_surface_patch_mesh_free(std::ptr::null_mut());
        let mut mesh = surface::CastorSurfacePatchMesh::empty();
        surface::castor_surface_patch_mesh_free(&mut mesh);
        surface::castor_surface_patch_mesh_free(&mut mesh);
        assert_eq!(mesh.present, 0);
    }
}


#[test]
fn format_read_validates_arguments_and_writes_outputs_only_on_success() {
    const STD: &[u8] = include_bytes!("../../castor-format/tests/fixtures/small-std.arils");
    const QUALITY: &[u8] = include_bytes!("../../castor-format/tests/fixtures/small-quality.arils");
    unsafe {
        let mut out: *mut u8 = 0x10 as *mut u8;
        let mut length = 0x55usize;

        // Null arguments leave the outputs untouched.
        assert_eq!(
            format::castor_format_read_archive(std::ptr::null(), STD.len(), &mut out, &mut length),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!(out as usize, 0x10);
        assert_eq!(length, 0x55);
        assert_eq!(
            format::castor_format_read_archive(STD.as_ptr(), STD.len(), std::ptr::null_mut(), &mut length),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!(length, 0x55);
        assert_eq!(
            format::castor_format_read_archive(STD.as_ptr(), STD.len(), &mut out, std::ptr::null_mut()),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!(out as usize, 0x10);

        // Empty and garbage inputs are malformed; outputs are untouched.
        let empty: [u8; 0] = [];
        assert_eq!(
            format::castor_format_read_archive(empty.as_ptr(), 0, &mut out, &mut length),
            format::CASTOR_FORMAT_MALFORMED
        );
        assert_eq!((out as usize, length), (0x10, 0x55));
        let garbage = b"not a binary plist at all";
        assert_eq!(
            format::castor_format_read_archive(garbage.as_ptr(), garbage.len(), &mut out, &mut length),
            format::CASTOR_FORMAT_MALFORMED
        );
        assert_eq!((out as usize, length), (0x10, 0x55));
        let truncated = &STD[..STD.len() / 2];
        assert_eq!(
            format::castor_format_read_archive(truncated.as_ptr(), truncated.len(), &mut out, &mut length),
            format::CASTOR_FORMAT_MALFORMED
        );
        assert_eq!((out as usize, length), (0x10, 0x55));

        // The input cap is checked before forming the slice: a bogus huge
        // length over a tiny buffer is rejected without reading past it.
        assert_eq!(
            format::castor_format_read_archive(STD.as_ptr(), castor_format::MAX_INPUT_BYTES + 1, &mut out, &mut length),
            format::CASTOR_FORMAT_MALFORMED
        );
        assert_eq!((out as usize, length), (0x10, 0x55));

        // Valid standard archive.
        let status = format::castor_format_read_archive(STD.as_ptr(), STD.len(), &mut out, &mut length);
        assert_eq!(status, format::CASTOR_FORMAT_OK);
        assert!(!out.is_null());
        assert!(length > 20);
        let blob = std::slice::from_raw_parts(out, length);
        assert_eq!(&blob[..4], b"CFMT");
        assert_eq!(u32::from_le_bytes(blob[4..8].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(blob[8..12].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(blob[12..20].try_into().unwrap()), STD.len() as u64);
        format::castor_format_result_free(out, length);

        // Valid Quality archive.
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = format::castor_format_read_archive(QUALITY.as_ptr(), QUALITY.len(), &mut out, &mut length);
        assert_eq!(status, format::CASTOR_FORMAT_OK);
        assert!(!out.is_null());
        let blob = std::slice::from_raw_parts(out, length);
        assert_eq!(&blob[..4], b"CFMT");
        assert_eq!(u32::from_le_bytes(blob[8..12].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(blob[12..20].try_into().unwrap()), QUALITY.len() as u64);
        format::castor_format_result_free(out, length);

        // Releasing null or empty buffers is a no-op.
        format::castor_format_result_free(std::ptr::null_mut(), 0);
        format::castor_format_result_free(std::ptr::null_mut(), 12);
    }
}

#[test]
fn saved_pet_read_validates_arguments_and_writes_outputs_only_on_success() {
    const MAC: &[u8] = include_bytes!("../../castor-format/tests/fixtures/small-mac.json");
    let validate = format::CASTOR_FORMAT_SAVED_PET_VALIDATE_EVASION_STYLE;
    unsafe {
        let mut out: *mut u8 = 0x10 as *mut u8;
        let mut length = 0x55usize;

        // Null pointers and unknown flag bits leave outputs untouched.
        assert_eq!(
            format::castor_format_read_saved_pet(
                std::ptr::null(), MAC.len(), validate, &mut out, &mut length
            ),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!((out as usize, length), (0x10, 0x55));
        assert_eq!(
            format::castor_format_read_saved_pet(
                MAC.as_ptr(), MAC.len(), validate, std::ptr::null_mut(), &mut length
            ),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!(
            format::castor_format_read_saved_pet(
                MAC.as_ptr(), MAC.len(), validate, &mut out, std::ptr::null_mut()
            ),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!(
            format::castor_format_read_saved_pet(
                MAC.as_ptr(), MAC.len(), validate | 2, &mut out, &mut length
            ),
            format::CASTOR_FORMAT_INVALID_ARGUMENT
        );
        assert_eq!((out as usize, length), (0x10, 0x55));

        // Empty, garbage, duplicate keys and invalid base64 are malformed.
        let empty: [u8; 0] = [];
        for bad in [&empty[..], b"not json", br#"{"imageData":"CQ"}"#, br#"{"imageData":"AQID","imageData":"AQID"}"#] {
            assert_eq!(
                format::castor_format_read_saved_pet(
                    bad.as_ptr(), bad.len(), validate, &mut out, &mut length
                ),
                format::CASTOR_FORMAT_MALFORMED,
                "{:?}",
                String::from_utf8_lossy(bad)
            );
            assert_eq!((out as usize, length), (0x10, 0x55));
        }

        // Input cap is checked before forming a slice: bogus length over a
        // tiny buffer never reads past it.
        assert_eq!(
            format::castor_format_read_saved_pet(
                MAC.as_ptr(),
                castor_format::MAX_INPUT_BYTES + 1,
                validate,
                &mut out,
                &mut length
            ),
            format::CASTOR_FORMAT_MALFORMED
        );
        assert_eq!((out as usize, length), (0x10, 0x55));

        // Mac mode rejects unknown evasionStyle; PetSource mode ignores it.
        let alien = br#"{"evasionStyle":"alien"}"#;
        assert_eq!(
            format::castor_format_read_saved_pet(
                alien.as_ptr(), alien.len(), validate, &mut out, &mut length
            ),
            format::CASTOR_FORMAT_MALFORMED
        );
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        assert_eq!(
            format::castor_format_read_saved_pet(
                alien.as_ptr(), alien.len(), 0, &mut out, &mut length
            ),
            format::CASTOR_FORMAT_OK
        );
        assert!(!out.is_null());
        let blob = std::slice::from_raw_parts(out, length);
        assert_eq!(&blob[..4], b"CFPJ");
        assert_eq!(u32::from_le_bytes(blob[4..8].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(blob[8..16].try_into().unwrap()), alien.len() as u64);
        format::castor_format_result_free(out, length);

        // Valid sample in strict mode carries the evasion style string.
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = format::castor_format_read_saved_pet(
            MAC.as_ptr(), MAC.len(), validate, &mut out, &mut length
        );
        assert_eq!(status, format::CASTOR_FORMAT_OK);
        assert!(!out.is_null());
        assert!(length > 16);
        let strict_length = length;
        let blob = std::slice::from_raw_parts(out, length);
        assert_eq!(&blob[..4], b"CFPJ");
        assert_eq!(u32::from_le_bytes(blob[4..8].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(blob[8..16].try_into().unwrap()), MAC.len() as u64);
        assert!(blob.windows(4).any(|window| window == b"calm"));
        format::castor_format_result_free(out, length);

        // Same sample in PetSource mode omits the evasion style.
        let mut out: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = format::castor_format_read_saved_pet(
            MAC.as_ptr(), MAC.len(), 0, &mut out, &mut length
        );
        assert_eq!(status, format::CASTOR_FORMAT_OK);
        assert_eq!(length, strict_length - 8, "evasion value is len + calm (presence flag stays)");
        let lenient_blob = std::slice::from_raw_parts(out, length);
        assert!(!lenient_blob.windows(4).any(|window| window == b"calm"));
        format::castor_format_result_free(out, length);

        format::castor_format_result_free(std::ptr::null_mut(), 0);
    }
}


#[test]
fn rig_ffi_limits_reject_malformed_and_oversized_inputs() {
    unsafe {
        // fill_hole: malformed lengths, over-limit dimensions and oversized
        // working grids leave the bitmap and outputs alone.
        let mut hole_pixels = [0u8; 4 * 4 * 4];
        let hole_mask = [0u8; 16];
        assert_eq!(
            crate::rig::castor_rig_fill_hole(
                hole_pixels.as_mut_ptr(), 64, 65_536, 1, 0, 0, 1, 1,
                hole_mask.as_ptr(), hole_mask.len(), 128, 170,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_fill_hole(
                hole_pixels.as_mut_ptr(), 63, 4, 4, 0, 0, 1, 1,
                hole_mask.as_ptr(), hole_mask.len(), 128, 170,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_fill_hole(
                hole_pixels.as_mut_ptr(), 64, 4, 4, 0, 0, 1, 1,
                hole_mask.as_ptr(), hole_mask.len(), 65_536, 170,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_fill_hole(
                hole_pixels.as_mut_ptr(), 64, 4, 4, 0, 0, 2, 1,
                hole_mask.as_ptr(), 3, 128, 170,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(hole_pixels.iter().all(|&v| v == 0));

        let rgba = [0u8; 16];
        let mask = [0f32; 4];
        let mut out_mask = [7f32; 4];
        let mut found = 9u8;
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                rgba.as_ptr(), 16, 65_536, 1, out_mask.as_mut_ptr(), 4, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                rgba.as_ptr(), 16, 65_535, 65_535, out_mask.as_mut_ptr(), 4, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                rgba.as_ptr(), 15, 2, 2, out_mask.as_mut_ptr(), 4, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                rgba.as_ptr(), 16, 2, 2, out_mask.as_mut_ptr(), 3, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(found, 9);
        assert!(out_mask.iter().all(|&v| v == 7.0));

        assert_eq!(
            crate::rig::castor_rig_guided_upsample(
                mask.as_ptr(), 3, 2, 2, rgba.as_ptr(), 16, 2, 2, rgba.as_ptr(), 16, 2, 2,
                out_mask.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_guided_upsample(
                mask.as_ptr(), 4, 2, 2, rgba.as_ptr(), 16, 2, 2, rgba.as_ptr(), 16, 2, 2,
                out_mask.as_mut_ptr(), 3,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(found, 9);
        assert!(out_mask.iter().all(|&v| v == 7.0));

        let options = std::mem::zeroed::<crate::rig::CastorRefineOptions>();
        let mut stats = [9f32; 4];
        let mut accepted = 9u8;
        assert_eq!(
            crate::rig::castor_rig_refine_mask(
                mask.as_ptr(), 3, 2, 2, rgba.as_ptr(), 16, 2, 2, &options,
                out_mask.as_mut_ptr(), 4, stats.as_mut_ptr(), &mut accepted,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(out_mask.iter().all(|&v| v == 7.0));
        assert!(stats.iter().all(|&v| v == 9.0));
        assert_eq!(accepted, 9);
        assert_eq!(
            crate::rig::castor_rig_refine_mask(
                mask.as_ptr(), 4, 2, 2, rgba.as_ptr(), 16, 2, 2, &options,
                out_mask.as_mut_ptr(), 4, stats.as_mut_ptr(), &mut accepted,
            ),
            CASTOR_OK
        );

        let fusion = std::mem::zeroed::<crate::rig::CastorFusionOptions>();
        let mut agreement = 9f32;
        let mut found = 9u8;
        let mut out_mask = [7f32; 4];
        assert_eq!(
            crate::rig::castor_rig_fuse_masks(
                mask.as_ptr(), 3, 2, 2, mask.as_ptr(), 4, 2, 2, &fusion,
                out_mask.as_mut_ptr(), 4, &mut agreement, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_fuse_masks(
                mask.as_ptr(), 4, 2, 2, mask.as_ptr(), 4, 65_536, 2, &fusion,
                out_mask.as_mut_ptr(), 4, &mut agreement, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((agreement, found), (9.0, 9));
        assert!(out_mask.iter().all(|&v| v == 7.0));
        assert_eq!(
            crate::rig::castor_rig_model_only_mask(
                mask.as_ptr(), 3, 2, 2, &fusion, out_mask.as_mut_ptr(), 4, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(found, 9);
        assert!(out_mask.iter().all(|&v| v == 7.0));

        let mut count = 99usize;
        let mut components = [123u64; 6];
        assert_eq!(
            crate::rig::castor_rig_subject_components(
                mask.as_ptr(), 3, 2, 2, components.as_mut_ptr(), 1, &mut count,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(count, 99);
        assert!(components.iter().all(|&v| v == 123));
        assert_eq!(
            crate::rig::castor_rig_select_subject(
                mask.as_ptr(), 3, 2, 2, 0, out_mask.as_mut_ptr(), 4, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((found, out_mask[0]), (9, 7.0));
        assert_eq!(
            crate::rig::castor_rig_supported_extraction_mask(
                mask.as_ptr(), 3, 2, 2, mask.as_ptr(), 4, 2, 2, out_mask.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_supported_extraction_mask(
                mask.as_ptr(), 4, 2, 2, mask.as_ptr(), 4, 2, 2, out_mask.as_mut_ptr(), 3,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(out_mask.iter().all(|&v| v == 7.0));

        let mut depth = [7f32; 4];
        assert_eq!(
            crate::rig::castor_rig_estimate_depth(
                0, mask.as_ptr(), 3, 2, 2, std::ptr::null(), 0, 0.5, 0.0,
                std::ptr::null(), std::ptr::null(), 0, 0, 0, depth.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_estimate_depth(
                0, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 65_536, 0.5, 0.0,
                std::ptr::null(), std::ptr::null(), 0, 0, 0, depth.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_estimate_depth(
                2, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 0, 0.5, 0.0,
                std::ptr::null(), std::ptr::null(), 0, 0, 0, depth.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_estimate_depth(
                1, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 0, 0.5, 0.0,
                std::ptr::null(), std::ptr::null(), 0, 0, 0, depth.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(depth.iter().all(|&v| v == 7.0));

        let mut diagnostics = [7f32; 3];
        assert_eq!(
            crate::rig::castor_rig_depth_diagnostics(
                mask.as_ptr(), 3, 2, 2, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 0,
                0.5, 0.0, 0, std::ptr::null(), rgba.as_ptr(), 16, 2, 2, diagnostics.as_mut_ptr(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_depth_diagnostics(
                mask.as_ptr(), 4, 2, 2, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 65_536,
                0.5, 0.0, 0, std::ptr::null(), rgba.as_ptr(), 16, 2, 2, diagnostics.as_mut_ptr(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_depth_diagnostics(
                mask.as_ptr(), 4, 2, 2, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 0,
                0.5, 0.0, 0, std::ptr::null(), rgba.as_ptr(), 16, 2, 2, diagnostics.as_mut_ptr(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(diagnostics.iter().all(|&v| v == 7.0));

        // Layer extraction and repair masks: invalid sizes keep out pointers.
        let mut out_layers = 1usize as *mut crate::rig::CastorLayers;
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                rgba.as_ptr(), 15, 2, 2, mask.as_ptr(), 4, 2, 2, std::ptr::null(), 0,
                std::ptr::null(), 0, 0, 0, &mut out_layers,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out_layers as usize, 1);
        let plan = crate::rig::CastorLayerPlan {
            image_width: 2,
            image_height: 2,
            subject: [0.0, 0.0, 2.0, 2.0],
            head: [0.0, 0.0, 2.0, 2.0],
            eye_left: [0.0, 0.0, 1.0, 1.0],
            eye_right: [1.0, 0.0, 1.0, 1.0],
            mouth: [0.5, 1.0, 1.0, 0.5],
            collar_height: 1.0,
            eye_left_landmarks: std::ptr::null(),
            eye_left_landmark_count: 0,
            eye_right_landmarks: std::ptr::null(),
            eye_right_landmark_count: 0,
            horizontal_opaque_depth: 0.5,
            vertical_opaque_depth: 0.5,
            horizontal_extent: 1.0,
            vertical_extent: 1.0,
            eye_left_hidden: 0,
            eye_right_hidden: 0,
        };
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 4, 2, 2, &plan, 0,
                std::ptr::null(), 0, 0, 0, &mut out_layers,
            ),
            CASTOR_OK
        );
        assert!(!out_layers.is_null());
        crate::rig::castor_rig_layers_destroy(out_layers);

        let mut out_layers = 1usize as *mut crate::rig::CastorLayers;
        let bad_plan = crate::rig::CastorLayerPlan {
            eye_left_landmark_count: crate::rig::MAX_RIG_VERTICES + 1,
            ..plan
        };
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 4, 2, 2, &bad_plan, 0,
                std::ptr::null(), 0, 0, 0, &mut out_layers,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out_layers as usize, 1);

        let mut repair = [0xABu8; 16];
        let mut found = 9u8;
        assert_eq!(
            crate::rig::castor_rig_occlusion_repair_mask(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 3, 2, 2, &plan, 0,
                repair.as_mut_ptr(), 16, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_occlusion_repair_mask(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 4, 2, 2, &plan, 0,
                repair.as_mut_ptr(), 15, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(found, 9);
        assert!(repair.iter().all(|&v| v == 0xAB));

        // Integrity limits: parts, point/vertex/index counts, planes and canvas.
        let mut areas = [7f32; 3];
        let mut inversions = 99i64;
        assert_eq!(
            crate::rig::castor_rig_integrity(
                std::ptr::null(), crate::rig::MAX_RIG_PARTS + 1, 2, 2, 2,
                &mut inversions, areas.as_mut_ptr(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_integrity(std::ptr::null(), 0, 65_536, 2, 2, &mut inversions, areas.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_integrity(std::ptr::null(), 0, 2, 2, 16_385, &mut inversions, areas.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((inversions, areas[0]), (99, 7.0));
        let mut part = std::mem::zeroed::<crate::rig::CastorIntegrityPart>();
        part.uv_count = crate::rig::MAX_RIG_VERTICES + 1;
        assert_eq!(
            crate::rig::castor_rig_integrity(&part, 1, 2, 2, 2, &mut inversions, areas.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut part = std::mem::zeroed::<crate::rig::CastorIntegrityPart>();
        part.alpha = mask.as_ptr();
        part.alpha_width = 65_536;
        part.alpha_height = 1;
        assert_eq!(
            crate::rig::castor_rig_integrity(&part, 1, 2, 2, 2, &mut inversions, areas.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut part = std::mem::zeroed::<crate::rig::CastorIntegrityPart>();
        part.index_count = crate::rig::MAX_RIG_INDICES + 1;
        assert_eq!(
            crate::rig::castor_rig_integrity(&part, 1, 2, 2, 2, &mut inversions, areas.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((inversions, areas[0]), (99, 7.0));

        let layout = [0f64; 16];
        let mut plan_values = [7f64; 21];
        let mut hidden_out = 9u8;
        assert_eq!(
            crate::rig::castor_rig_part_plan(
                layout.as_ptr(), 0, mask.as_ptr(), 3, 2, 2, 2, 2,
                plan_values.as_mut_ptr(), plan_values.len(), &mut hidden_out,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_part_plan(
                std::ptr::null(), 0, mask.as_ptr(), 4, 2, 2, 2, 2,
                plan_values.as_mut_ptr(), plan_values.len(), &mut hidden_out,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_part_plan(
                layout.as_ptr(), 3, mask.as_ptr(), 4, 2, 2, 2, 2,
                plan_values.as_mut_ptr(), 20, &mut hidden_out,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(plan_values.iter().all(|&v| v == 7.0));
        assert_eq!(hidden_out, 9);
        assert_eq!(
            crate::rig::castor_rig_part_plan(
                layout.as_ptr(), 3, mask.as_ptr(), 4, 2, 2, 2, 2,
                plan_values.as_mut_ptr(), plan_values.len(), &mut hidden_out,
            ),
            CASTOR_OK
        );
        assert_eq!(hidden_out, 3);

        let vertices = [0f32; 2];
        let mut offsets = [7f32; 8];
        for f in [crate::rig::castor_rig_mouth_warp_keyforms, crate::rig::castor_rig_mouth_cavity_keyforms] {
            assert_eq!(
                f(vertices.as_ptr(), crate::rig::MAX_RIG_VERTICES + 1, offsets.as_mut_ptr(), offsets.len()),
                CASTOR_INVALID_ARGUMENT
            );
            assert_eq!(f(vertices.as_ptr(), 1, offsets.as_mut_ptr(), 7), CASTOR_INVALID_ARGUMENT);
            assert!(offsets.iter().all(|&v| v == 7.0));
        }
        let mut cavity = [7f64; 4];
        assert_eq!(crate::rig::castor_rig_mouth_cavity_rect(std::ptr::null(), cavity.as_mut_ptr()), CASTOR_INVALID_ARGUMENT);
        assert_eq!(crate::rig::castor_rig_mouth_cavity_rect([0.0; 4].as_ptr(), cavity.as_mut_ptr()), CASTOR_OK);
        assert!(cavity.iter().all(|&v| v.is_finite()));

        let mut depths = [7f32; 1];
        assert_eq!(
            crate::rig::castor_rig_sampled_depths(
                vertices.as_ptr(), 1, 2, 2, mask.as_ptr(), 3, 2, 2, 1.0, 0.0, 0,
                depths.as_mut_ptr(), 1,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_sampled_depths(
                vertices.as_ptr(), crate::rig::MAX_RIG_VERTICES + 1, 2, 2, mask.as_ptr(), 4, 2, 2,
                1.0, 0.0, 0, depths.as_mut_ptr(), depths.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(depths[0], 7.0);

        let mut rects = [7f64; 16];
        let mut confidence = 7f32;
        let mut found = 9u8;
        assert_eq!(
            crate::rig::castor_rig_estimate_face(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 3, 2, 2,
                rects.as_mut_ptr(), &mut confidence, &mut found,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(rects.iter().all(|&v| v == 7.0));
        assert_eq!((confidence, found), (7.0, 9));

        let mut histogram = [7f32; 64];
        let mut masked_count = 7f32;
        assert_eq!(
            crate::rig::castor_rig_quality_metrics(
                rgba.as_ptr(), 16, 2, 2, mask.as_ptr(), 3, 2, 2,
                histogram.as_mut_ptr(), &mut masked_count,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(histogram.iter().all(|&v| v == 7.0));
        assert_eq!(masked_count, 7.0);

        let mut issues = 77u32;
        let mut confidence = 7f32;
        let review_rects = [0f64; 16];
        assert_eq!(
            crate::rig::castor_rig_review_face_layout(
                review_rects.as_ptr(), 0.5, mask.as_ptr(), 3, 2, 2, 2, 2,
                &mut issues, &mut confidence,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((issues, confidence), (77, 7.0));

        let mut downscaled = [0xABu8; 4];
        assert_eq!(
            crate::rig::castor_rig_area_downscale(
                rgba.as_ptr(), 16, 2, 2, 65_535, 65_535, downscaled.as_mut_ptr(), downscaled.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_area_downscale(
                rgba.as_ptr(), 16, 2, 2, 1, 1, downscaled.as_mut_ptr(), 3,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            crate::rig::castor_rig_area_downscale(
                rgba.as_ptr(), 15, 2, 2, 1, 1, downscaled.as_mut_ptr(), 4,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(downscaled.iter().all(|&v| v == 0xAB));
    }
}

#[test]
fn rig_ffi_allocation_failure_reports_internal_error_and_keeps_outputs() {
    unsafe {
        let pixels = [255u8; 4 * 4 * 4];
        let mut mask = [7f32; 16];
        let mut found = 9u8;
        crate::rig::fail_next_allocation();
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                pixels.as_ptr(), pixels.len(), 4, 4, mask.as_mut_ptr(), mask.len(), &mut found,
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(found, 9);
        assert!(mask.iter().all(|&v| v == 7.0));
        // The same call succeeds once the allocation works again.
        assert_eq!(
            crate::rig::castor_rig_border_background_mask(
                pixels.as_ptr(), pixels.len(), 4, 4, mask.as_mut_ptr(), mask.len(), &mut found,
            ),
            CASTOR_OK
        );

        let model = [0f32; 4];
        let options = std::mem::zeroed::<crate::rig::CastorFusionOptions>();
        let mut out_mask = [7f32; 4];
        found = 9;
        crate::rig::fail_next_allocation();
        assert_eq!(
            crate::rig::castor_rig_model_only_mask(
                model.as_ptr(), model.len(), 2, 2, &options, out_mask.as_mut_ptr(), out_mask.len(), &mut found,
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(found, 9);
        assert!(out_mask.iter().all(|&v| v == 7.0));
        assert_eq!(
            crate::rig::castor_rig_model_only_mask(
                model.as_ptr(), model.len(), 2, 2, &options, out_mask.as_mut_ptr(), out_mask.len(), &mut found,
            ),
            CASTOR_OK
        );
    }
}

#[test]
fn rig_layer_handles_reject_bad_indices_and_stay_usable() {
    unsafe {
        let pixels = vec![200u8; 8 * 8 * 4];
        let mask = vec![1f32; 8 * 8];
        let plan = crate::rig::CastorLayerPlan {
            image_width: 8,
            image_height: 8,
            subject: [0.0, 0.0, 8.0, 8.0],
            head: [0.0, 0.0, 8.0, 6.0],
            eye_left: [1.0, 1.0, 2.0, 2.0],
            eye_right: [5.0, 1.0, 2.0, 2.0],
            mouth: [3.0, 4.0, 2.0, 1.0],
            collar_height: 2.0,
            eye_left_landmarks: std::ptr::null(),
            eye_left_landmark_count: 0,
            eye_right_landmarks: std::ptr::null(),
            eye_right_landmark_count: 0,
            horizontal_opaque_depth: 0.5,
            vertical_opaque_depth: 0.5,
            horizontal_extent: 1.0,
            vertical_extent: 1.0,
            eye_left_hidden: 0,
            eye_right_hidden: 0,
        };
        let mut layers: *mut crate::rig::CastorLayers = std::ptr::null_mut();
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                pixels.as_ptr(), pixels.len(), 8, 8, mask.as_ptr(), mask.len(), 8, 8,
                &plan, 0, std::ptr::null(), 0, 0, 0, &mut layers,
            ),
            CASTOR_OK
        );
        assert!(!layers.is_null());
        let mut width = 77u32;
        let mut height = 88u32;
        let mut bytes = 0x10usize as *const u8;
        let mut present = 9u8;
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 11, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((width, height, bytes as usize, present), (77, 88, 0x10, 9));
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 0, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert!(width > 0 && height > 0 && !bytes.is_null() && present == 1);
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 6, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert!(width >= 2 && height >= 2 && present == 1);
        // No pupil split for this plain plan: layers 7..10 are missing, not
        // zero-sized.
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 7, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert_eq!((width, height, bytes.is_null(), present), (0, 0, true, 0));
        let mut travel = [7f32; 2];
        let mut travel_present = 9u8;
        assert_eq!(
            crate::rig::castor_rig_layers_pupil_travel(layers, 2, &mut travel_present, travel.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(travel_present, 9);
        assert_eq!(
            crate::rig::castor_rig_layers_pupil_travel(layers, 0, &mut travel_present, travel.as_mut_ptr()),
            CASTOR_OK
        );
        assert_eq!(travel_present, 0);
        crate::rig::castor_rig_layers_destroy(layers);
        crate::rig::castor_rig_layers_destroy(std::ptr::null_mut());
    }
}

#[test]
fn rig_phase3_b_landmark_layout_reports_hidden_and_rejects_nonfinite_scores() {
    unsafe {
        let bbox = [0.0f64, 0.0, 100.0, 120.0];
        let mut points = [[0.0f64; 3]; 28];
        for (i, p) in points.iter_mut().enumerate() {
            p[0] = 20.0 + (i % 7) as f64 * 10.0;
            p[1] = 20.0 + (i / 7) as f64 * 20.0;
            p[2] = if (11..=16).contains(&i) { 0.4 } else { 0.95 };
        }
        let mut rects = [7f64; 16];
        let mut confidence = 7f32;
        let mut found = 9u8;
        let mut hidden = 9u8;
        assert_eq!(
            crate::rig::castor_rig_landmark_layout(
                200.0, 200.0, bbox.as_ptr(), points.as_ptr() as *const f64,
                rects.as_mut_ptr(), &mut confidence, &mut found, std::ptr::null_mut(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((confidence, found, hidden), (7.0, 9, 9));
        assert!(rects.iter().all(|&v| v == 7.0));
        assert_eq!(
            crate::rig::castor_rig_landmark_layout(
                200.0, 200.0, bbox.as_ptr(), points.as_ptr() as *const f64,
                rects.as_mut_ptr(), &mut confidence, &mut found, &mut hidden,
            ),
            CASTOR_OK
        );
        assert_eq!((found, hidden), (1, 1));
        assert_ne!(confidence, 7.0);
        assert!(rects.iter().all(|v| v.is_finite()));

        points[5][2] = f64::NAN;
        rects = [7f64; 16];
        confidence = 7.0;
        found = 9;
        hidden = 9;
        assert_eq!(
            crate::rig::castor_rig_landmark_layout(
                200.0, 200.0, bbox.as_ptr(), points.as_ptr() as *const f64,
                rects.as_mut_ptr(), &mut confidence, &mut found, &mut hidden,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!((confidence, found, hidden), (7.0, 9, 9));
        assert!(rects.iter().all(|&v| v == 7.0));
    }
}

#[test]
fn rig_phase3_b_mouth_cavity_helpers_reject_invalid_inputs() {
    unsafe {
        let nan_vertices = [f32::NAN, 0.0];
        let mut offsets = [7f32; 8];
        for f in [crate::rig::castor_rig_mouth_warp_keyforms, crate::rig::castor_rig_mouth_cavity_keyforms] {
            assert_eq!(f(nan_vertices.as_ptr(), 1, offsets.as_mut_ptr(), 8), CASTOR_INVALID_ARGUMENT);
            assert!(offsets.iter().all(|&v| v == 7.0));
        }
        let bad_mouth = [0.0f64, 0.0, f64::NAN, 10.0];
        let mut cavity = [7f64; 4];
        assert_eq!(
            crate::rig::castor_rig_mouth_cavity_rect(bad_mouth.as_ptr(), cavity.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(cavity.iter().all(|&v| v == 7.0));
        assert_eq!(
            crate::rig::castor_rig_mouth_cavity_rect([0.0f64; 4].as_ptr(), std::ptr::null_mut()),
            CASTOR_INVALID_ARGUMENT
        );
        let good_mouth = [10.0f64, 20.0, 40.0, 20.0];
        assert_eq!(
            crate::rig::castor_rig_mouth_cavity_rect(good_mouth.as_ptr(), cavity.as_mut_ptr()),
            CASTOR_OK
        );
        assert_eq!(cavity[0], 10.0 + 40.0 * 0.5 - 40.0 * 0.32);
        assert_eq!(cavity[1], 20.0 + 20.0 * 0.5);
        assert_eq!(cavity[2], 40.0 * 0.64);
        assert_eq!(cavity[3], 20.0 * (0.55f32 as f64));
    }
}

#[test]
fn rig_phase3_b_layers_report_missing_hidden_zero_size_and_poison() {
    unsafe {
        let pixels = vec![200u8; 8 * 8 * 4];
        let mask = vec![1f32; 8 * 8];
        let base_plan = crate::rig::CastorLayerPlan {
            image_width: 8,
            image_height: 8,
            subject: [0.0, 0.0, 8.0, 8.0],
            head: [0.0, 0.0, 8.0, 8.0],
            eye_left: [1.0, 1.0, 2.0, 2.0],
            eye_right: [4.0, 1.0, 2.0, 2.0],
            mouth: [3.0, 4.0, 2.0, 1.0],
            collar_height: 2.0,
            eye_left_landmarks: std::ptr::null(),
            eye_left_landmark_count: 0,
            eye_right_landmarks: std::ptr::null(),
            eye_right_landmark_count: 0,
            horizontal_opaque_depth: 0.5,
            vertical_opaque_depth: 0.5,
            horizontal_extent: 1.0,
            vertical_extent: 1.0,
            eye_left_hidden: 1,
            eye_right_hidden: 0,
        };
        let mut layers: *mut crate::rig::CastorLayers = std::ptr::null_mut();
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                pixels.as_ptr(), pixels.len(), 8, 8, mask.as_ptr(), mask.len(), 8, 8,
                &base_plan, 0, std::ptr::null(), 0, 0, 0, &mut layers,
            ),
            CASTOR_OK
        );
        assert!(!layers.is_null());
        let mut width = 77u32;
        let mut height = 88u32;
        let mut bytes = 0x10usize as *const u8;
        let mut present = 9u8;
        // Hidden left eye keeps a present 2x2 empty bitmap.
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 3, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert_eq!((width, height, present), (2, 2, 1));
        assert!(!bytes.is_null());
        let slice = std::slice::from_raw_parts(bytes, 2 * 2 * 4);
        assert!(slice.iter().all(|&b| b == 0));
        // No split: pupil layers are missing (present 0), distinct from a
        // present zero-sized bitmap below.
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 7, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert_eq!((width, height, bytes.is_null(), present), (0, 0, true, 0));
        // Mouth cavity layer is present.
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 6, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert!(width >= 2 && height >= 2 && present == 1);

        // Poisoning makes getters fail without touching outputs; destroy still frees.
        assert_eq!(crate::tests::castor_test_panic_on_layers(layers), CASTOR_INTERNAL_ERROR);
        width = 77;
        height = 88;
        bytes = 0x10usize as *const u8;
        present = 9;
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 0, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!((width, height, bytes as usize, present), (77, 88, 0x10, 9));
        let mut travel = [7f32; 2];
        let mut travel_present = 9u8;
        assert_eq!(
            crate::rig::castor_rig_layers_pupil_travel(layers, 0, &mut travel_present, travel.as_mut_ptr()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(travel_present, 9);
        crate::rig::castor_rig_layers_destroy(layers);

        // A zero-sized base layer is present=1 with 0x0 size.
        let empty_plan = crate::rig::CastorLayerPlan {
            eye_left: [20.0, 20.0, 1.0, 1.0],
            ..base_plan
        };
        let mut layers: *mut crate::rig::CastorLayers = std::ptr::null_mut();
        assert_eq!(
            crate::rig::castor_rig_extract_layers(
                pixels.as_ptr(), pixels.len(), 8, 8, mask.as_ptr(), mask.len(), 8, 8,
                &empty_plan, 0, std::ptr::null(), 0, 0, 0, &mut layers,
            ),
            CASTOR_OK
        );
        assert_eq!(
            crate::rig::castor_rig_layers_get(layers, 3, &mut width, &mut height, &mut bytes, &mut present),
            CASTOR_OK
        );
        assert_eq!((width, height, present), (0, 0, 1));
        crate::rig::castor_rig_layers_destroy(layers);
    }
}

#[test]
fn rig_matte_cleanup_validates_inputs_and_only_writes_on_success() {
    let (w, h) = (8u32, 8u32);
    let mut source = vec![0u8; (w * h * 4) as usize];
    for i in 0..(w * h) as usize {
        source[i * 4] = 220;
        source[i * 4 + 1] = 190;
        source[i * 4 + 2] = 160;
        source[i * 4 + 3] = 255;
    }
    let mut mask = vec![0f32; (w * h) as usize];
    for y in 2..6 {
        for x in 2..6 {
            mask[y as usize * w as usize + x as usize] = 1.0;
        }
    }
    let head = [1.0f64, 1.0, 4.0, 4.0];
    let mut out_pixels = vec![7u8; (w * h * 4) as usize];
    let mut out_mask = vec![9f32; (w * h) as usize];
    let mut out_w = 0u32;
    let mut out_h = 0u32;
    // Non-finite head rect is rejected and leaves every output untouched.
    let bad_head = [1.0f64, f64::NAN, 4.0, 4.0];
    let status = unsafe {
        rig::castor_rig_matte_cleanup(
            source.as_ptr(), source.len(), w, h, mask.as_ptr(), mask.len(), w, h, bad_head.as_ptr(),
            out_pixels.as_mut_ptr(), out_pixels.len(), out_mask.as_mut_ptr(), out_mask.len(), &mut out_w, &mut out_h,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    assert!(out_pixels.iter().all(|&v| v == 7));
    assert!(out_mask.iter().all(|&v| v == 9.0));
    assert_eq!((out_w, out_h), (0, 0));
    // Output capacity too small is rejected before doing work.
    let status = unsafe {
        rig::castor_rig_matte_cleanup(
            source.as_ptr(), source.len(), w, h, mask.as_ptr(), mask.len(), w, h, head.as_ptr(),
            out_pixels.as_mut_ptr(), out_pixels.len(), out_mask.as_mut_ptr(), out_mask.len() - 1, &mut out_w, &mut out_h,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    // A truncated source length is rejected.
    let status = unsafe {
        rig::castor_rig_matte_cleanup(
            source.as_ptr(), source.len() - 1, w, h, mask.as_ptr(), mask.len(), w, h, head.as_ptr(),
            out_pixels.as_mut_ptr(), out_pixels.len(), out_mask.as_mut_ptr(), out_mask.len(), &mut out_w, &mut out_h,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    // Valid call writes both outputs and reports source-sized mask dimensions.
    let status = unsafe {
        rig::castor_rig_matte_cleanup(
            source.as_ptr(), source.len(), w, h, mask.as_ptr(), mask.len(), w, h, head.as_ptr(),
            out_pixels.as_mut_ptr(), out_pixels.len(), out_mask.as_mut_ptr(), out_mask.len(), &mut out_w, &mut out_h,
        )
    };
    assert_eq!(status, CASTOR_OK);
    assert_eq!((out_w, out_h), (w, h));

    // Source-bake: mismatched mask dimensions copy the source unchanged.
    let mut baked = vec![0u8; source.len()];
    let small_mask = [0f32; 4];
    let status = unsafe {
        rig::castor_rig_source_bake_cleaned_mask(
            source.as_ptr(), source.len(), w, h, small_mask.as_ptr(), small_mask.len(), 2, 2,
            baked.as_mut_ptr(), baked.len(),
        )
    };
    assert_eq!(status, CASTOR_OK);
    assert_eq!(baked, source);
    let mut short = vec![0u8; source.len() - 1];
    let status = unsafe {
        rig::castor_rig_source_bake_cleaned_mask(
            source.as_ptr(), source.len(), w, h, mask.as_ptr(), mask.len(), w, h,
            short.as_mut_ptr(), short.len(),
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    assert!(short.iter().all(|&v| v == 0));
}

#[test]
fn rig_mascot_layout_validates_and_reports_nil_without_writing_outputs() {
    let mut bitmap = vec![0u8; 20 * 20 * 4];
    for p in bitmap.chunks_mut(4) {
        p.copy_from_slice(&[240, 230, 220, 255]);
    }
    let mask = vec![0f32; 20 * 20];
    let mut rects = [9.0f64; 16];
    let mut confidence = 7.0f32;
    let mut left = [8.0f64; 12];
    let mut right = [6.0f64; 12];
    let mut found = 9u8;
    // A nil layout is a successful call with out_found = 0 and no writes.
    let status = unsafe {
        rig::castor_rig_mascot_layout(
            bitmap.as_ptr(), bitmap.len(), 20, 20, mask.as_ptr(), mask.len(), 20, 20,
            1.0, 1.0, 0, 20, 20, rects.as_mut_ptr(), &mut confidence, left.as_mut_ptr(),
            right.as_mut_ptr(), &mut found,
        )
    };
    assert_eq!(status, CASTOR_OK);
    assert_eq!(found, 0);
    assert!(rects.iter().all(|&v| v == 9.0));
    assert_eq!(confidence, 7.0);
    assert!(left.iter().all(|&v| v == 8.0));
    assert!(right.iter().all(|&v| v == 6.0));
    // Non-finite scale and negative image bounds are rejected without writes.
    found = 9;
    let status = unsafe {
        rig::castor_rig_mascot_layout(
            bitmap.as_ptr(), bitmap.len(), 20, 20, mask.as_ptr(), mask.len(), 20, 20,
            f64::NAN, 1.0, 1, 20, 20, rects.as_mut_ptr(), &mut confidence, left.as_mut_ptr(),
            right.as_mut_ptr(), &mut found,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    assert_eq!(found, 9);
    let status = unsafe {
        rig::castor_rig_mascot_layout(
            bitmap.as_ptr(), bitmap.len(), 20, 20, mask.as_ptr(), mask.len(), 20, 20,
            1.0, 1.0, 0, -1, 20, rects.as_mut_ptr(), &mut confidence, left.as_mut_ptr(),
            right.as_mut_ptr(), &mut found,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
    assert_eq!(found, 9);
    // Null output pointer rejected.
    let status = unsafe {
        rig::castor_rig_mascot_layout(
            bitmap.as_ptr(), bitmap.len(), 20, 20, mask.as_ptr(), mask.len(), 20, 20,
            1.0, 1.0, 0, 20, 20, std::ptr::null_mut(), &mut confidence, left.as_mut_ptr(),
            right.as_mut_ptr(), &mut found,
        )
    };
    assert_eq!(status, CASTOR_INVALID_ARGUMENT);
}


#[test]
fn rig_following_hair_validates_and_handles_empty_result() {
    let blob = minimal_rig_blob();
    let mut input = crate::rig::CastorFollowingHairInput {
        image_width: 10,
        image_height: 10,
        neck_index: -1,
        has_side_hair: 0,
        has_head_layer: 0,
        has_body_layer: 0,
        pad: [0; 5],
        params: [crate::rig::CastorFollowingHairParam {
            index: u32::MAX,
            minimum: 0.0,
            maximum: 0.0,
            default_value: 0.0,
            has_descriptor: 0,
            pad: [0; 3],
        }; 4],
    };
    let mut result: *mut crate::rig::CastorFollowingHair = 0x10 as *mut _;
    // Non-finite descriptor metadata is rejected without writing out_result.
    input.params[0].has_descriptor = 1;
    input.params[0].minimum = f32::NAN;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair(
                blob.as_ptr(), blob.len(), &input, std::ptr::null(), 0, 0, 0,
                std::ptr::null(), 0, 0, 0, &mut result,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(result as usize, 0x10);
    input.params[0].has_descriptor = 0;
    input.params[0].minimum = 0.0;
    // Bad neck index and truncated blob are rejected.
    input.neck_index = -2;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair(
                blob.as_ptr(), blob.len(), &input, std::ptr::null(), 0, 0, 0,
                std::ptr::null(), 0, 0, 0, &mut result,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    input.neck_index = -1;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair(
                blob.as_ptr(), blob.len() - 1, &input, std::ptr::null(), 0, 0, 0,
                std::ptr::null(), 0, 0, 0, &mut result,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(result as usize, 0x10);
    // Missing layers are not a failure: the rig has no head anyway, so the
    // call returns an unchanged result handle.
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair(
                blob.as_ptr(), blob.len(), &input, std::ptr::null(), 0, 0, 0,
                std::ptr::null(), 0, 0, 0, &mut result,
            )
        },
        CASTOR_OK
    );
    assert!(!result.is_null());
    assert_eq!(unsafe { crate::rig::castor_rig_following_hair_changed(result) }, 0);
    assert_eq!(unsafe { crate::rig::castor_rig_following_hair_has_side(result) }, 0);
    let mut width = 7u32;
    let mut height = 8u32;
    let mut bytes = 0x10usize as *const u8;
    let mut present = 9u8;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_layer(result, 0, &mut width, &mut height, &mut bytes, &mut present)
        },
        CASTOR_OK
    );
    assert_eq!((width, height, bytes.is_null(), present), (0, 0, true, 0));
    // Invalid layer selector and keyform role/op are rejected.
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_layer(result, 2, &mut width, &mut height, &mut bytes, &mut present)
        },
        CASTOR_INVALID_ARGUMENT
    );
    let mut key_count = 5u32;
    let mut vertex_count = 6u32;
    let mut values = 0x10usize as *const f32;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_keyforms(
                result, 0, 0, &mut present, &mut key_count, &mut vertex_count, &mut values,
            )
        },
        CASTOR_OK
    );
    assert_eq!((present, key_count, vertex_count, values.is_null()), (0, 0, 0, true));
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_keyforms(
                result, 3, 0, &mut present, &mut key_count, &mut vertex_count, &mut values,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_keyforms(
                result, 0, 2, &mut present, &mut key_count, &mut vertex_count, &mut values,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    let mut rect = [7.0f64; 4];
    assert_eq!(unsafe { crate::rig::castor_rig_following_hair_side_rect(result, rect.as_mut_ptr()) }, CASTOR_INVALID_STATE);
    assert!(rect.iter().all(|&v| v == 7.0));
    // Poisoned handle refuses getters and leaves outputs untouched; destroy frees.
    assert_eq!(unsafe { crate::tests::castor_test_panic_on_following_hair(result) }, CASTOR_INTERNAL_ERROR);
    width = 7;
    height = 8;
    present = 9;
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_following_hair_layer(result, 0, &mut width, &mut height, &mut bytes, &mut present)
        },
        CASTOR_INTERNAL_ERROR
    );
    assert_eq!((width, height, present), (7, 8, 9));
    assert_eq!(unsafe { crate::rig::castor_rig_following_hair_changed(result) }, 0);
    unsafe { crate::rig::castor_rig_following_hair_destroy(result); }
    // Null destroy is safe.
    unsafe { crate::rig::castor_rig_following_hair_destroy(std::ptr::null_mut()); }
}

#[test]
fn rig_pose_sweep_validates_and_keeps_outputs_until_success() {
    let mut blob = Vec::new();
    blob.extend_from_slice(b"CRIG");
    blob.extend_from_slice(&2u32.to_le_bytes());
    blob.extend_from_slice(&2u32.to_le_bytes()); // parameter count
    blob.extend_from_slice(&0f32.to_le_bytes());
    blob.extend_from_slice(&0f32.to_le_bytes());
    blob.extend_from_slice(&1i32.to_le_bytes()); // angleY index
    blob.extend_from_slice(&1u32.to_le_bytes()); // one part
    blob.push(1); // Head
    blob.extend_from_slice(&(-1i32).to_le_bytes());
    for value in [0.0f64, 0.0, 20.0, 20.0] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.5f32, 0.5] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    blob.extend_from_slice(&4u32.to_le_bytes());
    for value in [0.0f32, 0.0, 20.0, 0.0, 0.0, 20.0, 20.0, 20.0] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..4 {
        blob.extend_from_slice(&0f32.to_le_bytes());
    }
    blob.extend_from_slice(&1i64.to_le_bytes());
    blob.extend_from_slice(&1i64.to_le_bytes());
    blob.extend_from_slice(&1u32.to_le_bytes()); // one op: translate angleX
    blob.push(0);
    blob.extend_from_slice(&0u32.to_le_bytes());
    blob.extend_from_slice(&0.01f32.to_le_bytes());
    blob.extend_from_slice(&0f32.to_le_bytes());
    let uvs = [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let indices = [0u32, 1, 3, 0, 3, 2];
    let part = crate::rig::CastorPoseSweepPart {
        part_index: 0,
        opacity: 1.0,
        uvs: uvs.as_ptr(),
        uv_count: 4,
        indices: indices.as_ptr(),
        index_count: 6,
    };
    let yaws = [-10.0f32, 0.0, 10.0];
    let pitches = [0.0f32];
    let mut accepted = [7.0f32; 4];
    let mut safety = [8.0f32; 4];
    let mut inversions = [9i64; 3];
    let mut nonfinite = [10i64; 3];
    let mut areas = [11.0f32; 9];
    let mut dispositions = [9u8; 3];
    let call = |input: &[f32], parts: &[crate::rig::CastorPoseSweepPart]| -> i32 {
        let mut inv = [9i64; 3];
        let mut nf = [10i64; 3];
        let mut ar = [11.0f32; 9];
        let mut dis = [9u8; 3];
        let mut acc = [7.0f32; 4];
        let mut saf = [8.0f32; 4];
        let status = unsafe {
            crate::rig::castor_rig_pose_sweep(
                blob.as_ptr(), blob.len(), 0, 1, 40, 40, input.as_ptr(), 3, pitches.as_ptr(), 1,
                0, 0.02, 0.05, 0.005, 16, parts.as_ptr(), parts.len(),
                std::ptr::null(), 0, acc.as_mut_ptr(), saf.as_mut_ptr(), inv.as_mut_ptr(),
                nf.as_mut_ptr(), ar.as_mut_ptr(), dis.as_mut_ptr(),
            )
        };
        if status != CASTOR_OK {
            assert_eq!((acc, saf, inv, nf, ar, dis), ([7.0; 4], [8.0; 4], [9; 3], [10; 3], [11.0; 9], [9; 3]));
        }
        status
    };
    // NaN yaw is rejected without writing outputs.
    assert_eq!(call(&[f32::NAN, 0.0, 10.0], std::slice::from_ref(&part)), CASTOR_INVALID_ARGUMENT);
    // Wrong part count is rejected.
    assert_eq!(call(&yaws, &[]), CASTOR_INVALID_ARGUMENT);
    // Oversized sample count is rejected before reading the angle buffers.
    let mut acc = [7.0f32; 4];
    let mut saf = [8.0f32; 4];
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_pose_sweep(
                blob.as_ptr(), blob.len(), 0, 1, 40, 40, std::ptr::null(), 65_536, pitches.as_ptr(), 2,
                0, 0.02, 0.05, 0.005, 16, &part, 1, std::ptr::null(), 0,
                acc.as_mut_ptr(), saf.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(),
                std::ptr::null_mut(), std::ptr::null_mut(),
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(acc, [7.0; 4]);
    // A bad plane (wrong length) is rejected.
    let mut plane_values = [1.0f32; 4];
    let bad_plane = crate::rig::CastorPoseSweepPlane {
        part_index: 0,
        kind: 0,
        pad: [0; 3],
        width: 4,
        height: 4,
        values: plane_values.as_mut_ptr(),
        length: 4,
    };
    let mut acc = [7.0f32; 4];
    let mut saf = [8.0f32; 4];
    assert_eq!(
        unsafe {
            crate::rig::castor_rig_pose_sweep(
                blob.as_ptr(), blob.len(), 0, 1, 40, 40, yaws.as_ptr(), 3, pitches.as_ptr(), 1,
                0, 0.02, 0.05, 0.005, 16, &part, 1, &bad_plane, 1,
                acc.as_mut_ptr(), saf.as_mut_ptr(), inversions.as_mut_ptr(), nonfinite.as_mut_ptr(),
                areas.as_mut_ptr(), dispositions.as_mut_ptr(),
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(inversions, [9; 3]);
    // Valid call writes all outputs and stays in the 0/1/2 disposition range.
    let status = unsafe {
        crate::rig::castor_rig_pose_sweep(
            blob.as_ptr(), blob.len(), 0, 1, 40, 40, yaws.as_ptr(), 3, pitches.as_ptr(), 1,
            0, 0.02, 0.05, 0.005, 16, &part, 1, std::ptr::null(), 0,
            accepted.as_mut_ptr(), safety.as_mut_ptr(), inversions.as_mut_ptr(), nonfinite.as_mut_ptr(),
            areas.as_mut_ptr(), dispositions.as_mut_ptr(),
        )
    };
    assert_eq!(status, CASTOR_OK);
    assert!(accepted.iter().all(|v| v.is_finite()));
    assert!(safety.iter().all(|v| v.is_finite()));
    assert!(dispositions.iter().all(|&d| d <= 2));
    assert!(nonfinite.iter().all(|&n| n == 0));
}

#[test]
fn infer_image_check_enforces_shared_limits_and_keeps_output() {
    unsafe {
        let mut pixels = 77u64;
        assert_eq!(infer::castor_infer_check_image(1024, 1024, &mut pixels), CASTOR_OK);
        assert_eq!(pixels, 1024 * 1024);
        assert_eq!(infer::castor_infer_check_image(65_535, 4096, &mut pixels), CASTOR_OK);
        assert_eq!(pixels, 268_431_360);
        assert_eq!(infer::castor_infer_check_image(0, 0, &mut pixels), CASTOR_OK);
        assert_eq!(pixels, 0);
        assert_eq!(infer::castor_infer_check_image(1024, 1024, std::ptr::null_mut()), CASTOR_OK);

        pixels = 77;
        for (width, height) in [(65_536u32, 1u32), (1, 65_536), (65_535, 4097), (20_000, 20_000)] {
            assert_eq!(infer::castor_infer_check_image(width, height, &mut pixels), CASTOR_INVALID_ARGUMENT);
            assert_eq!(pixels, 77, "{width}x{height}");
        }
        assert_eq!(
            infer::castor_infer_check_image(u32::MAX, u32::MAX, &mut pixels),
            CASTOR_INVALID_ARGUMENT
        );
    }
}

#[test]
fn infer_work_handle_panics_poison_and_reject_later_calls() {
    unsafe {
        let mut work = Box::new(infer::CastorInferWork::new_for_test());
        let pointer = &mut *work as *mut infer::CastorInferWork;
        assert_eq!(castor_test_infer_work_status(pointer), CASTOR_OK);
        assert_eq!(castor_test_panic_on_infer_work(pointer), CASTOR_INTERNAL_ERROR);
        assert_eq!(castor_test_infer_work_status(pointer), CASTOR_INTERNAL_ERROR);
        drop(work);
        assert_eq!(infer::status_for(castor_infer::limits::LimitError::Allocation), CASTOR_INTERNAL_ERROR);
        assert_eq!(
            infer::status_for(castor_infer::limits::LimitError::InvalidArgument),
            CASTOR_INVALID_ARGUMENT
        );
    }
}

#[test]
fn infer_segmentation_downsample_matches_kernel_and_checks_limits() {
    use castor_infer::segmentation;
    unsafe {
        let mut source = vec![0u8; 7 * 5 * 4];
        let mut g: u32 = 0x1234_5678;
        for byte in &mut source {
            g = g.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (g >> 24) as u8;
        }
        let expected = segmentation::downsample(&source, 7, 5, 3, 2).unwrap();
        let mut out = vec![9u8; 3 * 2 * 4];
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 3, 2, out.as_mut_ptr(), out.len(),
            ),
            CASTOR_OK
        );
        assert_eq!(out, expected);

        let mut untouched = [7u8; 24];
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 3, 2, std::ptr::null_mut(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                std::ptr::null(), source.len(), 7, 5, 3, 2, untouched.as_mut_ptr(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 3, 2, untouched.as_mut_ptr(), 23,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len() - 1, 7, 5, 3, 2, untouched.as_mut_ptr(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 0, 2, untouched.as_mut_ptr(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 65_536, 1, 3, 2, untouched.as_mut_ptr(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 65_535, 4097, untouched.as_mut_ptr(), untouched.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(untouched, [7u8; 24]);
        // A larger output buffer writes only the needed prefix.
        let mut larger = [9u8; 32];
        assert_eq!(
            infer::castor_infer_segmentation_downsample(
                source.as_ptr(), source.len(), 7, 5, 3, 2, larger.as_mut_ptr(), larger.len(),
            ),
            CASTOR_OK
        );
        assert_eq!(&larger[..24], &expected[..]);
        assert_eq!(&larger[24..], &[9u8; 8]);
    }
}

#[test]
fn infer_segmentation_handoff_runs_model_request_and_finish() {
    use castor_infer::segmentation::{self, Letterbox};
    unsafe fn name(ptr: *const u8) -> Option<String> {
        if ptr.is_null() {
            None
        } else {
            Some(std::ffi::CStr::from_ptr(ptr as *const std::os::raw::c_char).to_string_lossy().into_owned())
        }
    }
    unsafe {
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(std::ptr::null_mut()), CASTOR_INVALID_ARGUMENT);
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert!(!work.is_null());

        // Empty work has no request.
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert!(infer::castor_infer_work_request_input(work).is_null());
        assert!(infer::castor_infer_work_request_output(work).is_null());
        let mut dims = [77u32; 4];
        let mut rank = 88u32;
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 4, &mut rank),
            CASTOR_INVALID_STATE
        );
        assert_eq!(dims, [77u32; 4]);
        assert_eq!(rank, 88);

        // Invalid begin arguments leave the work empty.
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, -1, 0, 4, 2, 5, 3),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 0, 0, 0, 2, 5, 3),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 1023, 0, 2, 2, 5, 3),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 0, 0, 4, 2, 0, 3),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 0, 0, 4, 2, 65_536, 3),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(infer::castor_infer_work_request_model(work).is_null());

        // A small crop inside the 1024 square keeps the test fast.
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 2, 3, 4, 2, 5, 3),
            CASTOR_OK
        );
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 2, 3, 4, 2, 5, 3),
            CASTOR_INVALID_STATE
        );
        assert_eq!(name(infer::castor_infer_work_request_model(work)).as_deref(), Some("AnimeSegmentation"));
        assert_eq!(name(infer::castor_infer_work_request_input(work)).as_deref(), Some("image"));
        assert_eq!(name(infer::castor_infer_work_request_output(work)).as_deref(), Some("probability"));
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 3, &mut rank),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(dims, [77u32; 4]);
        assert_eq!(rank, 88);
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 4, &mut rank),
            CASTOR_OK
        );
        assert_eq!(dims, [1, 3, 1024, 1024]);
        assert_eq!(rank, 4);

        let letterboxed: Vec<u8> = (0..4 * 2 * 4).map(|i| (i * 41 + 7) as u8).collect();
        let mut input = vec![5.0f32; 3 * 1024 * 1024];
        // Finish before the input is written is an invalid state.
        let answer: Vec<f32> = (0..1024 * 1024).map(|i| ((i * 37) % 1024) as f32 / 1023.0).collect();
        let mut out = vec![6.0f32; 5 * 3];
        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, answer.as_ptr(), answer.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INVALID_STATE
        );
        assert_eq!(out, [6.0f32; 15]);
        assert_eq!(
            infer::castor_infer_segmentation_write_input(
                work, letterboxed.as_ptr(), letterboxed.len() - 1, input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(input.iter().all(|&v| v == 5.0));
        assert_eq!(
            infer::castor_infer_segmentation_write_input(
                work, letterboxed.as_ptr(), letterboxed.len(), input.as_mut_ptr(), input.len() - 1,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(input.iter().all(|&v| v == 5.0));
        assert_eq!(
            infer::castor_infer_segmentation_write_input(
                work, letterboxed.as_ptr(), letterboxed.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_OK
        );
        // Padding stays zero and the crop lands at (left, top).
        let plane = 1024usize * 1024;
        for &(x, y) in &[(0usize, 0usize), (2, 2), (7, 2), (3, 1), (3, 4)] {
            assert_eq!(input[y * 1024 + x], 0.0);
            assert_eq!(input[plane + y * 1024 + x], 0.0);
            assert_eq!(input[2 * plane + y * 1024 + x], 0.0);
        }
        for y in 0..2 {
            for x in 0..4 {
                let source = (y * 4 + x) * 4;
                let target = (y + 2) * 1024 + (x + 3);
                assert_eq!(input[target], letterboxed[source] as f32 / 255.0);
                assert_eq!(input[plane + target], letterboxed[source + 1] as f32 / 255.0);
                assert_eq!(input[2 * plane + target], letterboxed[source + 2] as f32 / 255.0);
            }
        }
        // Wrong answer length and a non-finite answer keep the output intact.
        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, answer.as_ptr(), answer.len() - 1, out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out, [6.0f32; 15]);
        let mut bad = answer.clone();
        bad[5000] = f32::NAN;
        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, bad.as_ptr(), bad.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(out, [6.0f32; 15]);

        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, answer.as_ptr(), answer.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_OK
        );
        let box_ = Letterbox { top: 2, left: 3, height: 2, width: 4 };
        let expected = segmentation::resize_crop(&answer, 1024, box_, 5, 3).unwrap();
        assert_eq!(out, expected);

        // Finished work rejects every further stage and frees cleanly.
        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, answer.as_ptr(), answer.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INVALID_STATE
        );
        assert_eq!(
            infer::castor_infer_segmentation_write_input(
                work, letterboxed.as_ptr(), letterboxed.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INVALID_STATE
        );
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 4, &mut rank),
            CASTOR_INVALID_STATE
        );
        infer::castor_infer_work_destroy(work);
    }
}

#[test]
fn infer_segmentation_poisoned_work_rejects_and_destroy_frees() {
    use castor_infer::segmentation;
    unsafe {
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 0, 0, 2, 2, 3, 3),
            CASTOR_OK
        );
        assert_eq!(castor_test_panic_on_infer_work(work), CASTOR_INTERNAL_ERROR);

        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert!(infer::castor_infer_work_request_input(work).is_null());
        assert!(infer::castor_infer_work_request_output(work).is_null());
        let mut dims = [77u32; 4];
        let mut rank = 88u32;
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 4, &mut rank),
            CASTOR_INTERNAL_ERROR
        );
        let letterboxed = [1u8; 2 * 2 * 4];
        let mut input = vec![5.0f32; 3 * 1024 * 1024];
        assert_eq!(
            infer::castor_infer_segmentation_write_input(
                work, letterboxed.as_ptr(), letterboxed.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(input[0], 5.0);
        let answer = vec![0.5f32; 1024 * 1024];
        let mut out = [6.0f32; 3 * 3];
        assert_eq!(
            infer::castor_infer_segmentation_finish(
                work, answer.as_ptr(), answer.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(out, [6.0f32; 9]);
        assert_eq!(
            infer::castor_infer_segmentation_begin(work, 0, 0, 2, 2, 3, 3),
            CASTOR_INTERNAL_ERROR
        );
        infer::castor_infer_work_destroy(work);
        // The kernel still works through a fresh handle.
        let mut fresh: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut fresh), CASTOR_OK);
        assert_eq!(
            infer::castor_infer_segmentation_begin(fresh, 0, 0, 2, 2, 3, 3),
            CASTOR_OK
        );
        infer::castor_infer_work_destroy(fresh);
        assert_eq!(segmentation::INPUT_SHAPE, [1, 3, 1024, 1024]);
    }
}

#[test]
fn infer_face_handoff_no_face_success_and_rejections() {
    use castor_infer::face;
    use infer::CastorInferTensorView;
    unsafe fn name(ptr: *const u8) -> Option<String> {
        if ptr.is_null() {
            None
        } else {
            Some(std::ffi::CStr::from_ptr(ptr as *const std::os::raw::c_char).to_string_lossy().into_owned())
        }
    }
    fn make_view(values: &[f32], dims: &[u32]) -> CastorInferTensorView {
        let dim = |i: usize| dims.get(i).copied().unwrap_or(0);
        CastorInferTensorView {
            values: values.as_ptr(),
            length: values.len(),
            rank: dims.len() as u32,
            dim0: dim(0),
            dim1: dim(1),
            dim2: dim(2),
            dim3: dim(3),
        }
    }

    // 10 x 10 RGB -> 800 x 800 padded features input.
    let plan = face::plan_image(10, 10).unwrap();
    assert_eq!((plan.new_width, plan.pad_width, plan.pad_height), (800, 800, 800));
    let p_shapes = [(200u32, 200u32), (100, 100), (50, 50), (25, 25)];
    let rpn_shapes = [(200u32, 200u32), (100, 100), (50, 50), (25, 25), (13, 13)];
    let mut p_answers: Vec<Vec<f32>> = p_shapes
        .iter()
        .map(|&(h, w)| vec![0.0f32; 256 * h as usize * w as usize])
        .collect();
    let mut score_answers: Vec<Vec<f32>> = rpn_shapes
        .iter()
        .map(|&(h, w)| vec![-10.0f32; 3 * h as usize * w as usize])
        .collect();
    let mut delta_answers: Vec<Vec<f32>> = rpn_shapes
        .iter()
        .map(|&(h, w)| vec![1.0e9f32; 12 * h as usize * w as usize])
        .collect();
    // One strong RPN candidate on level 0 (a = 1, iy = 100, ix = 100).
    score_answers[0][(1 * 200 + 100) * 200 + 100] = 10.0;
    let candidate_delta_index = |channel: usize| (channel * 200 + 100) * 200 + 100;
    // (Deltas stay huge for the no-face pass first.)
    let rgb: Vec<u8> = (0..10 * 10 * 3).map(|i| (i * 29 + 7) as u8).collect();
    let feature_views = |p: &[Vec<f32>], s: &[Vec<f32>], d: &[Vec<f32>]| -> Vec<CastorInferTensorView> {
        let mut views = Vec::new();
        for (level, values) in p.iter().enumerate() {
            let (h, w) = p_shapes[level];
            views.push(make_view(values, &[1, 256, h, w]));
        }
        for (level, values) in s.iter().enumerate() {
            let (h, w) = rpn_shapes[level];
            views.push(make_view(values, &[1, 3, h, w]));
        }
        for (level, values) in d.iter().enumerate() {
            let (h, w) = rpn_shapes[level];
            views.push(make_view(values, &[1, 12, h, w]));
        }
        views
    };

    unsafe {
        // --- Pass 1: validation, no-face finish, state order ---
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(work, 0, 10), CASTOR_INVALID_ARGUMENT);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 0), CASTOR_INVALID_ARGUMENT);
        assert_eq!(infer::castor_infer_face_begin(work, 65_536, 10), CASTOR_INVALID_ARGUMENT);
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_INVALID_STATE);

        assert_eq!(name(infer::castor_infer_work_request_model(work)).as_deref(), Some("AnimeFaceFeatures"));
        assert_eq!(name(infer::castor_infer_work_request_input(work)).as_deref(), Some("image"));
        assert_eq!(infer::castor_infer_work_request_output_count(work), 14);
        assert_eq!(name(infer::castor_infer_work_request_output(work)).as_deref(), Some("p2"));
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 0)).as_deref(), Some("p2"));
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 4)).as_deref(), Some("rpn_score0"));
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 13)).as_deref(), Some("rpn_delta4"));
        assert!(infer::castor_infer_work_request_output_at(work, 14).is_null());
        let mut dims = [7u32; 8];
        let mut rank = 9u32;
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 3, &mut rank),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(dims, [7u32; 8]);
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 8, &mut rank),
            CASTOR_OK
        );
        assert_eq!(&dims[..4], &[1, 3, 800, 800]);
        assert_eq!(rank, 4);

        let mut input = vec![5.0f32; 3 * 800 * 800];
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len() - 1, input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len() - 1,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(input.iter().all(|&v| v == 5.0));
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_OK
        );
        assert_eq!(input[0], (rgb[0] as f32 - 123.675) / 58.395);
        assert_eq!(input[800 * 800], (rgb[1] as f32 - 116.28) / 57.12);
        assert_eq!(input[800 * 800 * 2], (rgb[2] as f32 - 103.53) / 57.375);
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INVALID_STATE
        );

        // Wrong shape count / tensor shape / non-finite values are rejected
        // without advancing the state.
        let mut views = feature_views(&p_answers, &score_answers, &delta_answers);
        assert_eq!(infer::castor_infer_face_features_finish(work, std::ptr::null(), 14), CASTOR_INVALID_ARGUMENT);
        assert_eq!(infer::castor_infer_face_features_finish(work, views.as_ptr(), 13), CASTOR_INVALID_ARGUMENT);
        views[0].dim2 = 199;
        assert_eq!(
            infer::castor_infer_face_features_finish(work, views.as_ptr(), views.len()),
            CASTOR_INVALID_ARGUMENT
        );
        views[0].dim2 = 200;
        delta_answers[0][0] = f32::NAN;
        let views = feature_views(&p_answers, &score_answers, &delta_answers);
        assert_eq!(
            infer::castor_infer_face_features_finish(work, views.as_ptr(), views.len()),
            CASTOR_INVALID_ARGUMENT
        );
        delta_answers[0][0] = 1.0e9;
        // All deltas huge -> every decoded proposal clamps to zero width ->
        // no face without running the box head or landmarks.
        let views = feature_views(&p_answers, &score_answers, &delta_answers);
        assert_eq!(
            infer::castor_infer_face_features_finish(work, views.as_ptr(), views.len()),
            infer::CASTOR_INFER_FACE_NONE
        );
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(infer::castor_infer_work_request_output_count(work), 0);
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 8, &mut rank),
            CASTOR_INVALID_STATE
        );
        let mut untouched_box = [3.0f32; 4];
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, views.as_ptr(), 4, untouched_box.as_mut_ptr(), untouched_box.len(),
            ),
            CASTOR_INVALID_STATE
        );
        assert_eq!(untouched_box, [3.0f32; 4]);
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, views.as_ptr(), 1, untouched_box.as_mut_ptr(), untouched_box.len(),
            ),
            CASTOR_INVALID_STATE
        );
        infer::castor_infer_work_destroy(work);

        // --- Pass 2: full success path ---
        for channel in 4..8 {
            delta_answers[0][candidate_delta_index(channel)] = 0.0;
        }
        // Deterministic non-zero P2 values where RoIAlign samples.
        for c in 0..8 {
            for y in 94..106 {
                for x in 94..106 {
                    p_answers[0][(c * 200 + y) * 200 + x] =
                        ((c * 17 + y * 3 + x * 5) % 19) as f32 * 0.125 - 1.0;
                }
            }
        }
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_OK);
        let mut input = vec![0.0f32; 3 * 800 * 800];
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_OK
        );
        let views = feature_views(&p_answers, &score_answers, &delta_answers);
        assert_eq!(
            infer::castor_infer_face_features_finish(work, views.as_ptr(), views.len()),
            CASTOR_OK
        );
        assert_eq!(name(infer::castor_infer_work_request_model(work)).as_deref(), Some("AnimeFaceBoxHead"));
        assert_eq!(name(infer::castor_infer_work_request_input(work)).as_deref(), Some("roi_features"));
        assert_eq!(infer::castor_infer_work_request_output_count(work), 2);
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 0)).as_deref(), Some("class_logits"));
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 1)).as_deref(), Some("box_deltas"));
        assert!(infer::castor_infer_work_request_output_at(work, 2).is_null());
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 8, &mut rank),
            CASTOR_OK
        );
        assert_eq!(&dims[..4], &[1, 256, 7, 7]);
        assert_eq!(rank, 4);

        let p_views: Vec<CastorInferTensorView> = (0..4)
            .map(|level| {
                let (h, w) = p_shapes[level];
                make_view(&p_answers[level], &[1, 256, h, w])
            })
            .collect();
        let mut box_input = vec![9.0f32; 256 * 7 * 7];
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, p_views.as_ptr(), 3, box_input.as_mut_ptr(), box_input.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(box_input.iter().all(|&v| v == 9.0));
        p_answers[0][0] = f32::NAN;
        let bad_p_views: Vec<CastorInferTensorView> = (0..4)
            .map(|level| {
                let (h, w) = p_shapes[level];
                make_view(&p_answers[level], &[1, 256, h, w])
            })
            .collect();
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, bad_p_views.as_ptr(), 4, box_input.as_mut_ptr(), box_input.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(box_input.iter().all(|&v| v == 9.0));
        p_answers[0][0] = 0.0;
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, p_views.as_ptr(), 4, box_input.as_mut_ptr(), box_input.len() - 1,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, p_views.as_ptr(), 4, box_input.as_mut_ptr(), box_input.len(),
            ),
            CASTOR_OK
        );
        // Channel 0 of RoI 0 matches the direct tap sum; channel 8 is zero.
        let roi = face::Box { x1: 384.0, y1: 384.0, x2: 416.0, y2: 416.0 };
        let bins = face::roi_align_taps(roi, 0.25, 200, 200, 7).unwrap();
        for (bin, taps) in bins.iter().enumerate() {
            let mut sum = 0.0f32;
            for tap in taps {
                sum += p_answers[0][tap.offset] * tap.weight;
            }
            assert_eq!(box_input[bin].to_bits(), sum.to_bits(), "bin {bin}");
            assert_eq!(box_input[8 * 49 + bin], 0.0);
        }

        let mut logits = vec![5.0f32, 0.0];
        let deltas = vec![0.0f32, 0.0, 0.0, 0.0];
        let box_views = |l: &[f32], d: &[f32]| -> Vec<CastorInferTensorView> {
            vec![make_view(l, &[1, 2]), make_view(d, &[1, 4])]
        };
        let views = box_views(&logits, &deltas);
        assert_eq!(
            infer::castor_infer_face_box_finish(work, views.as_ptr(), 1),
            CASTOR_INVALID_ARGUMENT
        );
        let bad_logits = [5.0f32, 0.0, 0.0];
        let bad_views = [make_view(&bad_logits, &[1, 3]), make_view(&deltas, &[1, 4])];
        assert_eq!(
            infer::castor_infer_face_box_finish(work, bad_views.as_ptr(), 2),
            CASTOR_INVALID_ARGUMENT
        );
        logits[0] = f32::NAN;
        let views = box_views(&logits, &deltas);
        assert_eq!(
            infer::castor_infer_face_box_finish(work, views.as_ptr(), 2),
            CASTOR_INVALID_ARGUMENT
        );
        logits[0] = 5.0;
        let views = box_views(&logits, &deltas);
        assert_eq!(infer::castor_infer_face_box_finish(work, views.as_ptr(), 2), CASTOR_OK);

        assert_eq!(name(infer::castor_infer_work_request_model(work)).as_deref(), Some("AnimeFaceLandmarks"));
        assert_eq!(name(infer::castor_infer_work_request_input(work)).as_deref(), Some("crop"));
        assert_eq!(infer::castor_infer_work_request_output_count(work), 1);
        assert_eq!(name(infer::castor_infer_work_request_output_at(work, 0)).as_deref(), Some("heatmaps"));
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 8, &mut rank),
            CASTOR_OK
        );
        assert_eq!(&dims[..4], &[1, 3, 256, 256]);
        assert_eq!(rank, 4);

        let mut crop = vec![4.0f32; 3 * 256 * 256];
        assert_eq!(
            infer::castor_infer_face_write_landmark_input(
                work, rgb.as_ptr(), rgb.len() - 1, crop.as_mut_ptr(), crop.len(),
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(crop.iter().all(|&v| v == 4.0));
        assert_eq!(
            infer::castor_infer_face_write_landmark_input(
                work, rgb.as_ptr(), rgb.len(), crop.as_mut_ptr(), crop.len(),
            ),
            CASTOR_OK
        );
        assert!(crop.iter().any(|&v| v != 4.0 && v.is_finite()));

        let heatmaps = vec![0.0f32; 28 * 64 * 64];
        let heatmap_views = |h: &[f32]| -> Vec<CastorInferTensorView> {
            vec![make_view(h, &[1, 28, 64, 64])]
        };
        let views = heatmap_views(&heatmaps);
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, views.as_ptr(), 1, box_input.as_mut_ptr(), 88,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        let bad_heat = vec![0.0f32; 28 * 64 * 63];
        let bad_dim_views = vec![make_view(&bad_heat, &[1, 28, 64, 63])];
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, bad_dim_views.as_ptr(), 1, box_input.as_mut_ptr(), 89,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        let mut nan_heat = heatmaps.clone();
        nan_heat[123] = f32::NAN;
        let nan_views = heatmap_views(&nan_heat);
        let mut untouched_result = [8.0f32; 89];
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, nan_views.as_ptr(), 1, untouched_result.as_mut_ptr(), 89,
            ),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(untouched_result, [8.0f32; 89]);
        let mut result = [6.0f32; 89];
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, views.as_ptr(), 1, result.as_mut_ptr(), 89,
            ),
            CASTOR_OK
        );
        // Box scaled by 1.1 about its centre with mmdet's +1 size.
        assert!((result[0] - 4.23).abs() < 1e-4, "x1 {}", result[0]);
        assert!((result[1] - 4.23).abs() < 1e-4, "y1 {}", result[1]);
        assert!((result[2] - 5.77).abs() < 1e-4, "x2 {}", result[2]);
        assert!((result[3] - 5.77).abs() < 1e-4, "y2 {}", result[3]);
        let expected_score = 1.0f32 / (1.0f32 + (-5.0f32).exp());
        assert!((result[4] - expected_score).abs() < 1e-6);
        // Zero heatmaps decode to (-1, -1, 0) and transform inside the crop.
        let side = (result[2] - result[0]) * 1.25;
        let expected_point = 5.0 - side * 0.5 - side / 64.0;
        for k in 0..28 {
            assert!((result[5 + 3 * k] - expected_point).abs() < 1e-4, "kp {k} x");
            assert!((result[6 + 3 * k] - expected_point).abs() < 1e-4, "kp {k} y");
            assert_eq!(result[7 + 3 * k], 0.0);
        }
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(
            infer::castor_infer_face_landmark_finish(
                work, views.as_ptr(), 1, result.as_mut_ptr(), 89,
            ),
            CASTOR_INVALID_STATE
        );
        infer::castor_infer_work_destroy(work);

        // --- Pass 3: box head yields no candidate -> no landmarks ---
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_OK);
        let mut input = vec![0.0f32; 3 * 800 * 800];
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_OK
        );
        let views = feature_views(&p_answers, &score_answers, &delta_answers);
        assert_eq!(
            infer::castor_infer_face_features_finish(work, views.as_ptr(), views.len()),
            CASTOR_OK
        );
        let p_views: Vec<CastorInferTensorView> = (0..4)
            .map(|level| {
                let (h, w) = p_shapes[level];
                make_view(&p_answers[level], &[1, 256, h, w])
            })
            .collect();
        let mut box_input = vec![0.0f32; 256 * 7 * 7];
        assert_eq!(
            infer::castor_infer_face_write_box_input(
                work, p_views.as_ptr(), 4, box_input.as_mut_ptr(), box_input.len(),
            ),
            CASTOR_OK
        );
        let background_logits = [-3.0f32, 3.0f32];
        let box_views = [make_view(&background_logits, &[1, 2]), make_view(&deltas, &[1, 4])];
        assert_eq!(
            infer::castor_infer_face_box_finish(work, box_views.as_ptr(), 2),
            infer::CASTOR_INFER_FACE_NONE
        );
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(
            infer::castor_infer_face_box_finish(work, box_views.as_ptr(), 2),
            CASTOR_INVALID_STATE
        );
        infer::castor_infer_work_destroy(work);
    }
}

#[test]
fn infer_face_poisoned_work_rejects_and_destroy_frees() {
    use castor_infer::face;
    unsafe {
        let plan = face::plan_image(10, 10).unwrap();
        let input_len = 3 * plan.pad_width * plan.pad_height;
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_OK);
        assert_eq!(castor_test_panic_on_infer_work(work), CASTOR_INTERNAL_ERROR);

        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert!(infer::castor_infer_work_request_input(work).is_null());
        assert!(infer::castor_infer_work_request_output(work).is_null());
        assert!(infer::castor_infer_work_request_output_at(work, 0).is_null());
        assert_eq!(infer::castor_infer_work_request_output_count(work), 0);
        let mut dims = [77u32; 8];
        let mut rank = 88u32;
        assert_eq!(
            infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 8, &mut rank),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(dims, [77u32; 8]);
        assert_eq!(rank, 88);
        let rgb = [1u8; 300];
        let mut input = vec![5.0f32; input_len];
        assert_eq!(
            infer::castor_infer_face_write_features_input(
                work, rgb.as_ptr(), rgb.len(), input.as_mut_ptr(), input.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(input[0], 5.0);
        assert_eq!(infer::castor_infer_face_features_finish(work, std::ptr::null(), 0), CASTOR_INTERNAL_ERROR);
        let mut out = [6.0f32; 89];
        assert_eq!(
            infer::castor_infer_face_write_landmark_input(
                work, rgb.as_ptr(), rgb.len(), out.as_mut_ptr(), out.len(),
            ),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(out, [6.0f32; 89]);
        assert_eq!(infer::castor_infer_face_begin(work, 10, 10), CASTOR_INTERNAL_ERROR);
        infer::castor_infer_work_destroy(work);
        // Fresh handle still works.
        let mut fresh: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut fresh), CASTOR_OK);
        assert_eq!(infer::castor_infer_face_begin(fresh, 10, 10), CASTOR_OK);
        infer::castor_infer_work_destroy(fresh);
    }
}

// ---------------------------------------------------- partDecompose ---

struct PartTestDescription {
    name: std::ffi::CString,
    version: std::ffi::CString,
    body_model: std::ffi::CString,
    body_input: std::ffi::CString,
    body_output: std::ffi::CString,
    body_tags: Vec<u8>,
    head_model: std::ffi::CString,
    head_input: std::ffi::CString,
    head_output: std::ffi::CString,
    head_tags: Vec<u8>,
    refiner_model: std::ffi::CString,
    refiner_input: std::ffi::CString,
    refiner_output: std::ffi::CString,
    draw_order: Vec<u8>,
}

const PART_BODY_TAGS: [&str; 13] = [
    "front hair", "back hair", "head", "neck", "neckwear", "topwear", "handwear", "bottomwear",
    "legwear", "footwear", "tail", "wings", "objects",
];
const PART_HEAD_TAGS: [&str; 11] = [
    "headwear", "face", "irides", "eyebrow", "eyewhite", "eyelash", "eyewear", "ears", "earwear",
    "nose", "mouth",
];
const PART_DRAW_ORDER: [&str; 24] = [
    "wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
    "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
    "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects",
];

fn part_tags(names: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for name in names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    bytes
}

impl PartTestDescription {
    fn new() -> Self {
        let c = |text: &str| std::ffi::CString::new(text).unwrap();
        Self {
            name: c("test"),
            version: c("0"),
            body_model: c("body.mlmodelc"),
            body_input: c("src"),
            body_output: c("layers"),
            body_tags: part_tags(&PART_BODY_TAGS),
            head_model: c("head.mlmodelc"),
            head_input: c("src"),
            head_output: c("layers"),
            head_tags: part_tags(&PART_HEAD_TAGS),
            refiner_model: c("refiner.mlmodelc"),
            refiner_input: c("tile_in"),
            refiner_output: c("rgba_out"),
            draw_order: part_tags(&PART_DRAW_ORDER),
        }
    }

    fn student(&self, model: &std::ffi::CString, input: &std::ffi::CString,
               output: &std::ffi::CString, tags: &Vec<u8>, tag_count: usize) -> infer::CastorInferStudentDescription {
        infer::CastorInferStudentDescription {
            model: model.as_ptr(),
            onnx: std::ptr::null(),
            input: input.as_ptr(),
            output: output.as_ptr(),
            tags: tags.as_ptr(),
            tags_length: tags.len(),
            height: 16,
            width: 16,
            tag_count: tag_count as u32,
            has_crop_threshold: 0,
            crop_threshold: 0.0,
        }
    }

    fn c(&self) -> infer::CastorInferPartDescription {
        infer::CastorInferPartDescription {
            format: 1,
            name: self.name.as_ptr(),
            version: self.version.as_ptr(),
            precision: std::ptr::null(),
            body: self.student(&self.body_model, &self.body_input, &self.body_output,
                               &self.body_tags, PART_BODY_TAGS.len()),
            head: self.student(&self.head_model, &self.head_input, &self.head_output,
                               &self.head_tags, PART_HEAD_TAGS.len()),
            refiner: infer::CastorInferRefinerDescription {
                model: self.refiner_model.as_ptr(),
                onnx: std::ptr::null(),
                input: self.refiner_input.as_ptr(),
                output: self.refiner_output.as_ptr(),
                tile: 64,
                overlap: 8,
                factor: 4.0,
                cull: 0.005,
            },
            draw_order: self.draw_order.as_ptr(),
            draw_order_length: self.draw_order.len(),
            canvas_long_side: 256,
            canvas_multiple: 64,
            draw_order_count: PART_DRAW_ORDER.len() as u32,
        }
    }
}

unsafe fn part_request_shape(work: *const infer::CastorInferWork) -> [u32; 4] {
    let mut dims = [0u32; 4];
    let mut rank = 0u32;
    assert_eq!(infer::castor_infer_work_request_shape(work, dims.as_mut_ptr(), 4, &mut rank), CASTOR_OK);
    assert_eq!(rank, 4);
    dims
}

unsafe fn part_request_name(pointer: *const u8) -> String {
    assert!(!pointer.is_null());
    std::ffi::CStr::from_ptr(pointer as *const std::ffi::c_char)
        .to_str()
        .unwrap()
        .to_owned()
}

fn part_picture(width: usize, height: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            rgba[i] = (x * 23 + y * 7) as u8;
            rgba[i + 1] = (x * 5 + y * 31) as u8;
            rgba[i + 2] = (x * 11 + y * 13) as u8;
            rgba[i + 3] = 255;
        }
    }
    rgba
}

fn part_body_answer(head_found: bool) -> Vec<f32> {
    let parts = PART_BODY_TAGS.len();
    let plane = 16 * 16;
    let mut values = vec![0.0f32; parts * 4 * plane];
    for k in 0..parts {
        for i in 0..plane {
            for c in 0..3 {
                values[(k * 4 + c) * plane + i] = 0.25 + 0.01 * c as f32;
            }
        }
    }
    if head_found {
        // Body part index 2 is "head"; a 4x4 centre patch marks the head.
        for y in 4..8 {
            for x in 6..10 {
                values[(2 * 4 + 3) * plane + y * 16 + x] = 1.0;
            }
        }
    }
    values
}

fn part_head_answer() -> Vec<f32> {
    let parts = PART_HEAD_TAGS.len();
    let plane = 16 * 16;
    let mut values = vec![0.0f32; parts * 4 * plane];
    for k in 0..parts {
        for i in 0..plane {
            for c in 0..3 {
                values[(k * 4 + c) * plane + i] = 0.5;
            }
            if k == 1 {
                values[(k * 4 + 3) * plane + i] = 0.75;
            }
        }
    }
    values
}

#[test]
fn part_decompose_ffi_full_handoff_checks_answers_and_returns_results() {
    unsafe {
        let description = PartTestDescription::new();
        let c_description = description.c();
        let rgba = part_picture(8, 16);
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                work, std::ptr::null(), rgba.as_ptr(), rgba.len(), 8, 16, 1, 2),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                work, &c_description, rgba.as_ptr(), rgba.len() - 1, 8, 16, 1, 2),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                work, &c_description, rgba.as_ptr(), rgba.len(), 8, 16, 1, 2),
            CASTOR_OK
        );
        // Body request.
        assert_eq!(part_request_name(infer::castor_infer_work_request_model(work)), "body.mlmodelc");
        assert_eq!(part_request_name(infer::castor_infer_work_request_input(work)), "src");
        assert_eq!(part_request_name(infer::castor_infer_work_request_output(work)), "layers");
        assert_eq!(infer::castor_infer_work_request_output_count(work), 1);
        assert_eq!(part_request_name(infer::castor_infer_work_request_output_at(work, 0)), "layers");
        assert!(infer::castor_infer_work_request_output_at(work, 1).is_null());
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 1);
        assert_eq!(part_request_shape(work), [1, 4, 16, 16]);

        // Answer before input is rejected.
        let body = part_body_answer(true);
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, body.as_ptr(), body.len()),
            CASTOR_INVALID_STATE
        );
        let mut body_input = vec![7.0f32; 4 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_decompose_write_body_input(work, body_input.as_mut_ptr(), body_input.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_decompose_write_body_input(work, body_input.as_mut_ptr(), body_input.len()),
            CASTOR_OK
        );
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(
            infer::castor_infer_part_decompose_write_body_input(work, body_input.as_mut_ptr(), body_input.len()),
            CASTOR_INVALID_STATE
        );
        // Wrong length and NaN answers are rejected and leave the state usable.
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, body.as_ptr(), body.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        let mut nan_body = body.clone();
        nan_body[17] = f32::NAN;
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, nan_body.as_ptr(), nan_body.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, body.as_ptr(), body.len()),
            CASTOR_OK
        );
        // Head request (head marked in the body answer).
        assert_eq!(part_request_name(infer::castor_infer_work_request_model(work)), "head.mlmodelc");
        assert_eq!(part_request_shape(work), [1, 4, 16, 16]);
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 1);
        let mut head_input = vec![3.0f32; 4 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_decompose_write_head_input(work, head_input.as_mut_ptr(), head_input.len()),
            CASTOR_OK
        );
        let head = part_head_answer();
        assert_eq!(
            infer::castor_infer_part_decompose_head_finish(work, head.as_ptr(), head.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        let mut nan_head = head.clone();
        nan_head[5] = f32::NAN;
        assert_eq!(
            infer::castor_infer_part_decompose_head_finish(work, nan_head.as_ptr(), nan_head.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_decompose_head_finish(work, head.as_ptr(), head.len()),
            CASTOR_OK
        );
        // Refiner batches: batch size at most 2, items written in order.
        let tile_values = 12 * 64 * 64;
        let answer_len = 4 * 64 * 64;
        let mut batches = 0usize;
        let mut tiles_seen = 0usize;
        for _ in 0..1000 {
            if infer::castor_infer_work_request_model(work).is_null() {
                break;
            }
            assert_eq!(part_request_name(infer::castor_infer_work_request_model(work)), "refiner.mlmodelc");
            assert_eq!(part_request_name(infer::castor_infer_work_request_input(work)), "tile_in");
            assert_eq!(part_request_name(infer::castor_infer_work_request_output(work)), "rgba_out");
            assert_eq!(part_request_shape(work), [1, 12, 64, 64]);
            let batch = infer::castor_infer_work_request_batch_count(work) as usize;
            assert!(batch >= 1 && batch <= 2, "batch {batch}");
            batches += 1;
            tiles_seen += batch;
            let mut inputs = Vec::new();
            for item in 0..batch {
                let mut values = vec![0.0f32; tile_values];
                assert_eq!(
                    infer::castor_infer_part_decompose_write_refiner_input(
                        work, (item + 1) as u32, values.as_mut_ptr(), values.len()),
                    CASTOR_INVALID_ARGUMENT
                );
                assert_eq!(
                    infer::castor_infer_part_decompose_write_refiner_input(
                        work, item as u32, values.as_mut_ptr(), values.len() - 1),
                    CASTOR_INVALID_ARGUMENT
                );
                assert_eq!(
                    infer::castor_infer_part_decompose_write_refiner_input(
                        work, item as u32, values.as_mut_ptr(), values.len()),
                    CASTOR_OK
                );
                inputs.push(values);
            }
            assert!(infer::castor_infer_work_request_model(work).is_null());
            let answers: Vec<Vec<f32>> = (0..batch)
                .map(|_| vec![0.4f32; answer_len])
                .collect();
            let pointers: Vec<*const f32> = answers.iter().map(|answer| answer.as_ptr()).collect();
            let lengths: Vec<usize> = answers.iter().map(|answer| answer.len()).collect();
            // Too many answers and NaN answers are rejected without advancing.
            let mut too_many = pointers.clone();
            too_many.push(answers[0].as_ptr());
            let mut too_many_lengths = lengths.clone();
            too_many_lengths.push(answer_len);
            assert_eq!(
                infer::castor_infer_part_decompose_refiner_finish(
                    work, too_many.as_ptr(), too_many_lengths.as_ptr(), batch + 1),
                CASTOR_INVALID_ARGUMENT
            );
            let mut nan_answers = answers.clone();
            nan_answers[0][11] = f32::NAN;
            let nan_pointers: Vec<*const f32> = nan_answers.iter().map(|answer| answer.as_ptr()).collect();
            assert_eq!(
                infer::castor_infer_part_decompose_refiner_finish(
                    work, nan_pointers.as_ptr(), lengths.as_ptr(), batch),
                CASTOR_INVALID_ARGUMENT
            );
            assert_eq!(
                infer::castor_infer_part_decompose_refiner_finish(
                    work, pointers.as_ptr(), lengths.as_ptr(), batch),
                CASTOR_OK
            );
        }
        assert!(batches >= 1 && tiles_seen >= 1, "batches {batches} tiles {tiles_seen}");

        let mut info = infer::CastorInferPartInfo::default();
        assert_eq!(infer::castor_infer_part_decompose_info(work, &mut info), CASTOR_OK);
        assert_eq!(info.part_count, 24);
        assert_eq!((info.canvas_width, info.canvas_height), (128, 256));
        assert_eq!(info.has_head_box, 1);
        assert!(info.head_box[2] > info.head_box[0] && info.head_box[3] > info.head_box[1]);
        assert_eq!(info.mapping.source_width, 8);
        assert_eq!(info.mapping.source_height, 16);
        assert_eq!(info.mapping.canvas_width, 128);
        assert_eq!(info.mapping.canvas_height, 256);
        assert_eq!(info.refiner_tiles as usize, tiles_seen);
        assert_eq!(info.has_depth_input, 1);
        assert_eq!((info.depth_frame_width, info.depth_frame_height), (16, 16));
        assert_eq!((info.depth_fitted_width, info.depth_fitted_height), (8, 16));
        assert_eq!(info.depth_offset_x, 4);

        let canvas_bytes = 128 * 256 * 4;
        for index in 0..24u32 {
            let mut layer = vec![0u8; canvas_bytes];
            assert_eq!(
                infer::castor_infer_part_decompose_take_layer(
                    work, index, layer.as_mut_ptr(), layer.len() - 1),
                CASTOR_INVALID_ARGUMENT
            );
            assert_eq!(
                infer::castor_infer_part_decompose_take_layer(
                    work, index, layer.as_mut_ptr(), layer.len()),
                CASTOR_OK
            );
            assert!(layer.iter().any(|&byte| byte != 0), "layer {index} empty");
            assert_eq!(
                infer::castor_infer_part_decompose_take_layer(
                    work, index, layer.as_mut_ptr(), layer.len()),
                CASTOR_INVALID_STATE
            );
        }
        assert_eq!(
            infer::castor_infer_part_decompose_take_layer(
                work, 24, vec![0u8; canvas_bytes].as_mut_ptr(), canvas_bytes),
            CASTOR_INVALID_ARGUMENT
        );
        let mut canvas = vec![0u8; canvas_bytes];
        assert_eq!(
            infer::castor_infer_part_decompose_take_canvas(work, canvas.as_mut_ptr(), canvas.len()),
            CASTOR_OK
        );
        assert_eq!(
            infer::castor_infer_part_decompose_take_canvas(work, canvas.as_mut_ptr(), canvas.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut picture = vec![0.0f32; 4 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_decompose_take_depth_picture(work, picture.as_mut_ptr(), picture.len()),
            CASTOR_OK
        );
        for index in 0..24u32 {
            let mut alpha = vec![0u8; 16 * 16];
            assert_eq!(
                infer::castor_infer_part_decompose_take_depth_alpha(
                    work, index, alpha.as_mut_ptr(), alpha.len()),
                CASTOR_OK
            );
            if index == 14 {
                assert!(alpha.iter().any(|&value| value != 0), "face depth alpha");
            }
        }
        assert_eq!(
            infer::castor_infer_part_decompose_take_depth_alpha(
                work, 0, vec![0u8; 16 * 16].as_mut_ptr(), 16 * 16),
            CASTOR_INVALID_STATE
        );
        assert_eq!(infer::castor_infer_work_destroy(work), ());
    }
}

#[test]
fn part_decompose_ffi_empty_and_no_head_states() {
    unsafe {
        let description = PartTestDescription::new();
        let c_description = description.c();
        let empty = vec![0u8; 8 * 16 * 4];
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                work, &c_description, empty.as_ptr(), empty.len(), 8, 16, 0, 2),
            infer::CASTOR_INFER_PART_EMPTY
        );
        // The failed begin leaves the handle empty and reusable.
        let rgba = part_picture(8, 16);
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                work, &c_description, rgba.as_ptr(), rgba.len(), 8, 16, 0, 0),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 1);
        let mut info = infer::CastorInferPartInfo::default();
        assert_eq!(infer::castor_infer_part_decompose_info(work, &mut info), CASTOR_INVALID_STATE);
        assert_eq!(
            infer::castor_infer_part_decompose_take_canvas(
                work, vec![0u8; 4].as_mut_ptr(), 4),
            CASTOR_INVALID_STATE
        );
        let plain = part_body_answer(false);
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, plain.as_ptr(), plain.len()),
            CASTOR_INVALID_STATE
        );
        let mut body_input = vec![0.0f32; 4 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_decompose_write_body_input(work, body_input.as_mut_ptr(), body_input.len()),
            CASTOR_OK
        );
        assert_eq!(
            infer::castor_infer_part_decompose_body_finish(work, plain.as_ptr(), plain.len()),
            CASTOR_OK
        );
        // No head: no head request, no refiner request (all alphas culled).
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(infer::castor_infer_part_decompose_info(work, &mut info), CASTOR_OK);
        assert_eq!(info.part_count, 24);
        assert_eq!(info.has_head_box, 0);
        assert_eq!(info.refiner_tiles, 0);
        assert_eq!(info.has_depth_input, 0);
        for index in 0..24u32 {
            let mut layer = vec![0u8; 128 * 256 * 4];
            assert_eq!(
                infer::castor_infer_part_decompose_take_layer(
                    work, index, layer.as_mut_ptr(), layer.len()),
                CASTOR_OK
            );
        }
        // Poisoned handles reject part calls until destroyed.
        let mut poisoned: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut poisoned), CASTOR_OK);
        assert_eq!(castor_test_panic_on_infer_work(poisoned), CASTOR_INTERNAL_ERROR);
        assert_eq!(
            infer::castor_infer_part_decompose_begin(
                poisoned, &c_description, rgba.as_ptr(), rgba.len(), 8, 16, 0, 2),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(infer::castor_infer_work_destroy(poisoned), ());
        assert_eq!(infer::castor_infer_work_destroy(work), ());
    }
}

fn part_repair_golden_source() -> Vec<u8> {
    let pixels: [[u8; 4]; 16] = [
        [200, 100, 50, 128], [255, 255, 255, 255], [10, 20, 30, 3], [0, 0, 0, 0],
        [128, 64, 32, 64], [250, 0, 0, 250], [1, 2, 3, 1], [90, 180, 240, 200],
        [7, 9, 11, 13], [255, 254, 253, 252], [0, 255, 128, 127], [64, 32, 16, 8],
        [33, 66, 99, 132], [17, 34, 51, 68], [5, 10, 15, 20], [1, 1, 1, 1],
    ];
    let mut source = vec![0u8; 4 * 4 * 4];
    for (i, pixel) in pixels.iter().enumerate() {
        source[i * 4..i * 4 + 4].copy_from_slice(pixel);
    }
    source
}

fn part_repair_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn part_repair_ffi_straight_matches_swift_goldens_and_checks_inputs() {
    unsafe {
        let source = part_repair_golden_source();
        let mut out = vec![0u8; source.len()];
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 4, 4,
                std::ptr::null(), 0, 0, 0, out.as_mut_ptr(), out.len()),
            CASTOR_OK
        );
        assert_eq!(
            part_repair_hex(&out),
            "ffc76480ffffffffffffff0300000000ffff8040ff0000faffffff0173e6ffc889b1d80dfffffffc00ffff7fffffff084080bf844080bf444080bf14ffffff01"
        );
        let mask: Vec<f32> = (0..16).map(|i| (i as f32 - 2.0) / 10.0).collect();
        let mut masked = vec![0u8; source.len()];
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 4, 4,
                mask.as_ptr(), mask.len(), 4, 4, masked.as_mut_ptr(), masked.len()),
            CASTOR_OK
        );
        assert_eq!(
            part_repair_hex(&masked),
            "ffc76400ffffff00ffffff0000000000ffff800dff00004bffffff0073e6ff6489b1d808ffffffb000ffff66ffffff074080bf844080bf444080bf14ffffff01"
        );
        // A mask of another size is ignored, matching Swift.
        let small = [0.0f32; 9];
        let mut ignored = vec![0u8; source.len()];
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 4, 4,
                small.as_ptr(), small.len(), 3, 3, ignored.as_mut_ptr(), ignored.len()),
            CASTOR_OK
        );
        assert_eq!(ignored, out);
        // NaN/Infinity mask values and bad lengths fail without touching the output.
        let mut sentinel = vec![7u8; source.len()];
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut mask = mask.clone();
            mask[5] = bad;
            assert_eq!(
                infer::castor_infer_part_repair_straight(
                    source.as_ptr(), source.len(), 4, 4,
                    mask.as_ptr(), mask.len(), 4, 4, sentinel.as_mut_ptr(), sentinel.len()),
                CASTOR_INVALID_ARGUMENT
            );
            assert!(sentinel.iter().all(|&byte| byte == 7));
        }
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len() - 1, 4, 4,
                std::ptr::null(), 0, 0, 0, sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 4, 4,
                mask.as_ptr(), mask.len() - 1, 4, 4, sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 0, 4,
                std::ptr::null(), 0, 0, 0, sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                source.as_ptr(), source.len(), 4, 4,
                std::ptr::null(), 0, 0, 0, sentinel.as_mut_ptr(), sentinel.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_straight(
                std::ptr::null(), source.len(), 4, 4,
                std::ptr::null(), 0, 0, 0, sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 7));
    }
}

#[test]
fn part_repair_ffi_repaired_matches_swift_goldens_and_checks_inputs() {
    unsafe {
        let mut source = vec![0u8; 4 * 4 * 4];
        for i in 0..16 {
            source[i * 4] = 100;
            source[i * 4 + 1] = 150;
            source[i * 4 + 2] = 200;
            source[i * 4 + 3] = 128;
        }
        let mut repair_mask = vec![0u8; 4 * 4 * 4];
        for i in 0..16 {
            repair_mask[i * 4] = if i % 2 == 0 { 255 } else { 127 };
        }
        let mut layer = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = (y * 8 + x) * 4;
                if x < 4 {
                    layer[i] = 200;
                    layer[i + 1] = 100;
                    layer[i + 2] = 50;
                    layer[i + 3] = 200;
                } else {
                    layer[i] = 20;
                    layer[i + 1] = 220;
                    layer[i + 2] = 120;
                    layer[i + 3] = ((x + y) * 10) as u8;
                }
            }
        }
        let mut mapping = infer::CastorInferPartMapping {
            source_width: 4, source_height: 4, crop_x: 0, crop_y: 0, pad_x: 0, pad_y: 0,
            padded_width: 8, padded_height: 8, canvas_width: 8, canvas_height: 8,
        };
        let layers = [layer.as_ptr(), layer.as_ptr()];
        let lengths = [layer.len(), layer.len()];
        let mut out = vec![0u8; source.len()];
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), lengths.as_ptr(), 2,
                out.as_mut_ptr(), out.len()),
            CASTOR_OK
        );
        let expected: String = (0..16).map(|i| if i % 2 == 0 { "c86432ff" } else { "c7ffffff" }).collect();
        assert_eq!(part_repair_hex(&out), expected);
        // No backing layers: every pixel is the opaque straight source colour.
        let mut none = vec![0u8; source.len()];
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, std::ptr::null(), std::ptr::null(), 0,
                none.as_mut_ptr(), none.len()),
            CASTOR_OK
        );
        assert_eq!(part_repair_hex(&none), "c7ffffff".repeat(16));
        // Bad layers, mapping, sizes and counts fail without touching bytes.
        let mut sentinel = vec![9u8; source.len()];
        let bad_lengths = [layer.len() - 1, layer.len()];
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), bad_lengths.as_ptr(), 2,
                sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let null_layers = [std::ptr::null::<u8>(), layer.as_ptr()];
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, null_layers.as_ptr(), lengths.as_ptr(), 2,
                sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        mapping.padded_width = 0;
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), lengths.as_ptr(), 2,
                sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        mapping.padded_width = 8;
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), lengths.as_ptr(), 2,
                sentinel.as_mut_ptr(), sentinel.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), lengths.as_ptr(), 2,
                std::ptr::null_mut(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_repair_repaired(
                source.as_ptr(), source.len(), 4, 4,
                repair_mask.as_ptr(), repair_mask.len(), 8, 8,
                &mapping, layers.as_ptr(), lengths.as_ptr(), 1025,
                sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 9));
    }
}

struct DepthTestDescription {
    model: std::ffi::CString,
    onnx: std::ffi::CString,
    input: std::ffi::CString,
    output: std::ffi::CString,
    input_tags: Vec<u8>,
    depth_tags: Vec<u8>,
    fallback: Vec<f32>,
}

impl DepthTestDescription {
    fn new() -> Self {
        Self {
            model: std::ffi::CString::new("depth.mlmodelc").unwrap(),
            onnx: std::ffi::CString::new("depth.onnx").unwrap(),
            input: std::ffi::CString::new("x").unwrap(),
            output: std::ffi::CString::new("depth").unwrap(),
            input_tags: part_tags(&["head", "face", "neck"]),
            depth_tags: part_tags(&["neck", "face"]),
            fallback: vec![0.6, 0.5],
        }
    }

    fn c(&self) -> infer::CastorInferDepthDescription {
        infer::CastorInferDepthDescription {
            format: 1,
            model: self.model.as_ptr(),
            onnx: self.onnx.as_ptr(),
            input: self.input.as_ptr(),
            output: self.output.as_ptr(),
            height: 16,
            width: 16,
            input_tags: self.input_tags.as_ptr(),
            input_tags_length: self.input_tags.len(),
            input_tag_count: 3,
            depth_tags: self.depth_tags.as_ptr(),
            depth_tags_length: self.depth_tags.len(),
            depth_tag_count: 2,
            fallback: self.fallback.as_ptr(),
            fallback_length: self.fallback.len(),
        }
    }
}

fn depth_picture() -> Vec<f32> {
    (0..4 * 16 * 16).map(|i| (i % 89) as f32 / 89.0).collect()
}

fn depth_alphas() -> Vec<Vec<u8>> {
    let plane = 16 * 16;
    vec![
        vec![255u8; plane],
        vec![127u8; plane],
        (0..plane).map(|i| (i % 256) as u8).collect(),
    ]
}

fn depth_answer() -> Vec<f32> {
    (0..2 * 16 * 16).map(|i| ((i * 13) % 251) as f32 / 251.0).collect()
}

#[test]
fn part_depth_ffi_full_handoff_writes_input_and_means_directly() {
    unsafe {
        let description = DepthTestDescription::new();
        let c_description = description.c();
        let picture = depth_picture();
        let alphas = depth_alphas();
        let pointers: Vec<*const u8> = alphas.iter().map(Vec::as_ptr).collect();
        let lengths: Vec<usize> = alphas.iter().map(Vec::len).collect();
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        // Null and bad-shape arguments are rejected before changing state.
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, std::ptr::null(), picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &c_description, picture.as_ptr(), picture.len() - 1,
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &c_description, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), 2),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &c_description, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 1);
        assert_eq!(part_request_name(infer::castor_infer_work_request_model(work)), "depth.mlmodelc");
        assert_eq!(part_request_name(infer::castor_infer_work_request_input(work)), "x");
        assert_eq!(part_request_name(infer::castor_infer_work_request_output(work)), "depth");
        assert_eq!(infer::castor_infer_work_request_output_count(work), 1);
        assert_eq!(part_request_name(infer::castor_infer_work_request_output_at(work, 0)), "depth");
        assert!(infer::castor_infer_work_request_output_at(work, 1).is_null());
        assert_eq!(part_request_shape(work), [1, 7, 16, 16]);
        // Calling begin twice or finishing before the model input is written fails.
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &c_description, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_STATE
        );
        let answer = depth_answer();
        let mut plane0 = vec![9.0f32; 256];
        let mut plane1 = vec![9.0f32; 256];
        let mut planes = [plane0.as_mut_ptr(), plane1.as_mut_ptr()];
        let plane_lengths = [256usize, 256usize];
        let mut means = vec![9.0f32; 2];
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_STATE
        );
        // Bad input lengths and non-finite picture values fail without writing.
        let mut input = vec![9.0f32; 7 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, picture.as_ptr(), picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        let mut bad_picture = picture.clone();
        bad_picture[3] = f32::NAN;
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, bad_picture.as_ptr(), bad_picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut bad_lengths = lengths.clone();
        bad_lengths[1] = 16 * 16 - 1;
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, picture.as_ptr(), picture.len(), pointers.as_ptr(), bad_lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(input.iter().all(|&value| value == 9.0));
        // The failed write left the request active.
        assert_eq!(part_request_name(infer::castor_infer_work_request_model(work)), "depth.mlmodelc");
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, picture.as_ptr(), picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_OK
        );
        assert_eq!(&input[..4 * 256], &picture[..]);
        for (k, alpha) in alphas.iter().enumerate() {
            for i in 0..256 {
                assert_eq!(input[(4 + k) * 256 + i].to_bits(), (alpha[i] as f32 / 255.0).to_bits());
            }
        }
        // The request is gone once the answer is expected.
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert_eq!(infer::castor_infer_work_request_output_count(work), 0);
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 0);
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, picture.as_ptr(), picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_INVALID_STATE
        );
        // Wrong answer lengths and NaN/Infinity are rejected without writing outputs.
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len() - 1, pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_ARGUMENT
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad_answer = answer.clone();
            bad_answer[17] = bad;
            assert_eq!(
                infer::castor_infer_part_depth_finish(
                    work, bad_answer.as_ptr(), bad_answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                    pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                    means.as_mut_ptr(), means.len()),
                CASTOR_INVALID_ARGUMENT
            );
        }
        let bad_plane_lengths = [255usize, 256usize];
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), bad_plane_lengths.as_ptr(), 2,
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut null_plane = [std::ptr::null_mut::<f32>(), plane1.as_mut_ptr()];
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), null_plane.as_mut_ptr(), plane_lengths.as_ptr(), 2,
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), bad_lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(plane0.iter().all(|&value| value == 9.0));
        assert!(plane1.iter().all(|&value| value == 9.0));
        assert!(means.iter().all(|&value| value == 9.0));
        // A rejected answer leaves the answer state intact; a valid answer succeeds.
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_OK
        );
        assert_eq!(&plane0[..], &answer[..256]);
        assert_eq!(&plane1[..], &answer[256..]);
        let neck = &alphas[2];
        let mut sum = 0.0f32;
        let mut weight = 0.0f32;
        for i in 0..256 {
            if neck[i] > 127 {
                sum += answer[i];
                weight += 1.0;
            }
        }
        assert!(weight > 0.0);
        assert_eq!(means[0].to_bits(), (sum / weight).to_bits());
        assert_eq!(means[1].to_bits(), 0.5f32.to_bits());
        // Finished: further calls are invalid state, and the next answer is refused.
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                work, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_INVALID_STATE
        );
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                work, picture.as_ptr(), picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_INVALID_STATE
        );
        assert_eq!(infer::castor_infer_work_destroy(work), ());
    }
}

#[test]
fn part_depth_ffi_rejects_bad_descriptions_and_poisoned_handles() {
    unsafe {
        let picture = depth_picture();
        let alphas = depth_alphas();
        let pointers: Vec<*const u8> = alphas.iter().map(Vec::as_ptr).collect();
        let lengths: Vec<usize> = alphas.iter().map(Vec::len).collect();
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        let base = DepthTestDescription::new();
        let check_bad = |mutate: &dyn Fn(&mut DepthTestDescription)| {
            let mut bad = DepthTestDescription::new();
            bad.fallback = base.fallback.clone();
            mutate(&mut bad);
            let c = bad.c();
            assert_eq!(
                infer::castor_infer_part_depth_begin(
                    work, &c, picture.as_ptr(), picture.len(),
                    pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
                CASTOR_INVALID_ARGUMENT
            );
        };
        check_bad(&|d| d.model = std::ffi::CString::new("../escape.mlmodelc").unwrap());
        check_bad(&|d| d.onnx = std::ffi::CString::new("a/b.onnx").unwrap());
        check_bad(&|d| d.input_tags = part_tags(&["head", "head", "neck"]));
        check_bad(&|d| d.depth_tags = part_tags(&["neck", "missing"]));
        check_bad(&|d| d.fallback = vec![f32::NAN, 0.5]);
        check_bad(&|d| d.fallback = vec![1.5, 0.5]);
        check_bad(&|d| d.fallback.clear());
        // Format and frame size are read from the struct fields.
        let mut bad_format = base.c();
        bad_format.format = 2;
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &bad_format, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut bad_height = base.c();
        bad_height.height = 15;
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &bad_height, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut null_fallback = base.c();
        null_fallback.fallback = std::ptr::null();
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &null_fallback, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INVALID_ARGUMENT
        );
        let mut null_alpha = pointers.clone();
        null_alpha[1] = std::ptr::null();
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &base.c(), picture.as_ptr(), picture.len(),
                null_alpha.as_ptr(), lengths.as_ptr(), null_alpha.len()),
            CASTOR_INVALID_ARGUMENT
        );
        // All failed begins left the handle empty and reusable.
        let c_description = base.c();
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                work, &c_description, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_work_destroy(work), ());
        // Poisoned handles reject depth calls until destroyed.
        let mut poisoned: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut poisoned), CASTOR_OK);
        assert_eq!(castor_test_panic_on_infer_work(poisoned), CASTOR_INTERNAL_ERROR);
        assert_eq!(
            infer::castor_infer_part_depth_begin(
                poisoned, &c_description, picture.as_ptr(), picture.len(),
                pointers.as_ptr(), lengths.as_ptr(), pointers.len()),
            CASTOR_INTERNAL_ERROR
        );
        let mut input = vec![0.0f32; 7 * 16 * 16];
        assert_eq!(
            infer::castor_infer_part_depth_write_input(
                poisoned, picture.as_ptr(), picture.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), input.as_mut_ptr(), input.len()),
            CASTOR_INTERNAL_ERROR
        );
        let answer = depth_answer();
        let mut plane0 = vec![0.0f32; 256];
        let mut plane1 = vec![0.0f32; 256];
        let mut planes = [plane0.as_mut_ptr(), plane1.as_mut_ptr()];
        let plane_lengths = [256usize, 256usize];
        let mut means = vec![0.0f32; 2];
        assert_eq!(
            infer::castor_infer_part_depth_finish(
                poisoned, answer.as_ptr(), answer.len(), pointers.as_ptr(), lengths.as_ptr(),
                pointers.len(), planes.as_mut_ptr(), plane_lengths.as_ptr(), plane_lengths.len(),
                means.as_mut_ptr(), means.len()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(infer::castor_infer_work_destroy(poisoned), ());
    }
}

// ------------------------------------------------ part parallax FFI ---

const PARALLAX_ORDER: [&str; 24] = [
    "wings", "back hair", "tail", "legwear", "footwear", "bottomwear", "topwear", "neck",
    "neckwear", "handwear", "head", "ears", "earwear", "face", "nose", "mouth", "eyewhite",
    "irides", "eyelash", "eyebrow", "eyewear", "front hair", "headwear", "objects",
];

fn parallax_nul_list(names: &[&str]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for name in names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    bytes
}

fn parallax_set(layer: &mut [u8], x: usize, y: usize, colour: [u8; 3], alpha: u8) {
    let i = (y * 16 + x) * 4;
    layer[i] = colour[0];
    layer[i + 1] = colour[1];
    layer[i + 2] = colour[2];
    layer[i + 3] = alpha;
}

fn parallax_fixture() -> (Vec<Vec<u8>>, Vec<u8>) {
    let colours: Vec<[u8; 3]> = (0..24)
        .map(|k| [(40 + k * 7) as u8, (80 + k * 3) as u8, (120 + k * 5) as u8])
        .collect();
    let mut layers: Vec<Vec<u8>> = (0..24).map(|_| vec![0u8; 16 * 16 * 4]).collect();
    for y in 0..16usize {
        for x in 0..16usize {
            let fx = x as f32 - 7.5;
            // back hair (index 1): ellipse
            let back_hair = (fx / 6.5).powi(2) + ((y as f32 - 6.0) / 6.0).powi(2) <= 1.0;
            if back_hair && !(x >= 6 && x < 10 && y >= 5 && y < 8) {
                parallax_set(&mut layers[1], x, y, colours[1], 255);
            }
            // face (index 13)
            if (fx / 4.2).powi(2) + ((y as f32 - 6.0) / 5.2).powi(2) <= 1.0 {
                parallax_set(&mut layers[13], x, y, colours[13], 255);
            }
            // front hair (index 21)
            if x >= 2 && x < 14 && y >= 1 && y < 8 {
                parallax_set(&mut layers[21], x, y, colours[21], if y == 7 { 170 } else { 225 });
            }
            // eyebrow (index 19)
            if y >= 4 && y < 6 && ((x >= 5 && x < 9) || (x >= 9 && x < 13)) {
                parallax_set(&mut layers[19], x, y, colours[19], 255);
            }
            // eyes, mouth, nose etc small shapes
            if y >= 5 && y < 7 && ((x >= 5 && x < 8) || (x >= 9 && x < 12)) {
                parallax_set(&mut layers[16], x, y, colours[16], 255);
                parallax_set(&mut layers[18], x, y, colours[18], 220);
                if x == 6 || x == 10 { parallax_set(&mut layers[17], x, y, colours[17], 255); }
            }
            if y == 8 && x >= 7 && x < 9 { parallax_set(&mut layers[15], x, y, colours[15], 255); }
            if x == 7 && y == 7 { parallax_set(&mut layers[14], x, y, colours[14], 255); }
            // neck (index 7)
            if x >= 7 && x < 9 && y >= 7 && y < 10 { parallax_set(&mut layers[7], x, y, colours[7], 255); }
            // topwear (index 6)
            if x >= 5 && x < 11 && y >= 9 && y < 12 { parallax_set(&mut layers[6], x, y, colours[6], 230); }
            // bottomwear (index 5)
            if x >= 4 && x < 12 && y >= 10 && y < 15 { parallax_set(&mut layers[5], x, y, colours[5], 220); }
            // legwear/footwear
            if y >= 12 && y < 16 && ((x >= 6 && x < 8) || (x >= 9 && x < 11)) {
                parallax_set(&mut layers[3], x, y, colours[3], 230);
            }
            if y >= 14 && ((x >= 6 && x < 8) || (x >= 9 && x < 11)) {
                parallax_set(&mut layers[4], x, y, colours[4], 255);
            }
            // handwear arms
            if y >= 8 && y < 15 && ((x >= 1 && x < 4) || (x >= 13 && x < 16)) {
                parallax_set(&mut layers[9], x, y, colours[9], 240);
            }
            // neckwear
            if x >= 7 && x < 9 && y >= 9 && y < 11 { parallax_set(&mut layers[8], x, y, colours[8], 255); }
            // wings (0), tail (2), objects (23)
            if ((fx - 13.0).powi(2) / 6.0 + ((y as f32 - 8.5) / 4.0).powi(2) <= 1.0)
                || ((fx + 13.0).powi(2) / 6.0 + ((y as f32 - 8.5) / 4.0).powi(2) <= 1.0)
            {
                parallax_set(&mut layers[0], x, y, colours[0], 200);
            }
            if x >= 12 && x < 16 && y >= 11 && y < 14 { parallax_set(&mut layers[2], x, y, colours[2], 220); }
            if x >= 10 && x < 12 && y >= 9 && y < 12 { parallax_set(&mut layers[23], x, y, colours[23], 230); }
            if x >= 1 && x < 3 && y >= 1 && y < 3 { parallax_set(&mut layers[0], x, y, colours[0], 255); }
            if x >= 10 && x < 13 && y >= 1 && y < 3 { parallax_set(&mut layers[22], x, y, colours[22], 200); }
            if x >= 3 && x < 5 && y >= 5 && y < 8 { parallax_set(&mut layers[11], x, y, colours[11], 200); }
            if x >= 11 && x < 13 && y >= 5 && y < 8 { parallax_set(&mut layers[12], x, y, colours[12], 200); }
        }
    }
    let mut source = vec![0u8; 16 * 16 * 4];
    for y in 0..16usize {
        for x in 0..16usize {
            let i = (y * 16 + x) * 4;
            source[i] = (30 + x * 12) as u8;
            source[i + 1] = (40 + y * 11) as u8;
            source[i + 2] = (50 + ((x + y) % 7) * 20) as u8;
            source[i + 3] = 255;
        }
    }
    (layers, source)
}

fn parallax_depth_tags() -> Vec<&'static str> {
    PARALLAX_ORDER.iter().copied().filter(|name| *name != "head").collect()
}

fn parallax_mapping() -> infer::CastorInferPartMapping {
    let mut mapping = infer::CastorInferPartMapping::default();
    mapping.source_width = 16;
    mapping.source_height = 16;
    mapping.crop_x = 0;
    mapping.crop_y = 0;
    mapping.pad_x = 0;
    mapping.pad_y = 0;
    mapping.padded_width = 16;
    mapping.padded_height = 16;
    mapping.canvas_width = 16;
    mapping.canvas_height = 16;
    mapping
}

fn parallax_ownership() -> infer::CastorInferParallaxOwnership {
    let rect = |x: f64, y: f64, width: f64, height: f64| infer::CastorInferRect { x, y, width, height };
    infer::CastorInferParallaxOwnership {
        has_ownership: 1,
        head: rect(3.0, 1.0, 10.0, 10.0),
        eye_left: rect(5.0, 5.0, 3.0, 2.0),
        eye_right: rect(9.0, 5.0, 3.0, 2.0),
        mouth: rect(7.0, 8.0, 2.0, 1.0),
    }
}

/// Calls `castor_infer_part_parallax_begin` with all fixture-owned buffers.
/// `mutate` can adjust the C structs (or pointed-to values) for bad-input
/// checks; the callback runs while every pointed-to buffer is alive.
unsafe fn parallax_begin_with(
    work: *mut infer::CastorInferWork,
    layers: &[Vec<u8>],
    order: &[&str],
    depth_tags: &[&str],
    means: &[f32],
    mutate: impl FnOnce(&mut infer::CastorInferParallaxParts,
                        &mut infer::CastorInferParallaxDepth,
                        &mut infer::CastorInferParallaxOwnership,
                        &mut [*const u8],
                        &mut [usize],
                        &mut [*const f32],
                        &mut [usize]),
) -> i32 {
    let tag_names: Vec<&str> = PARALLAX_ORDER.to_vec();
    let tags_bytes = parallax_nul_list(&tag_names);
    let order_bytes = parallax_nul_list(order);
    let depth_tag_bytes = parallax_nul_list(depth_tags);
    let mut layer_ptrs: Vec<*const u8> = layers.iter().map(Vec::as_ptr).collect();
    let mut layer_lengths: Vec<usize> = layers.iter().map(Vec::len).collect();
    let mut plane_ptrs: Vec<*const f32> = Vec::new();
    let mut plane_lengths: Vec<usize> = Vec::new();
    let mut parts = infer::CastorInferParallaxParts {
        width: 16,
        height: 16,
        mapping: parallax_mapping(),
        tags: tags_bytes.as_ptr(),
        tags_length: tags_bytes.len(),
        tag_count: tag_names.len() as u32,
        layers: layer_ptrs.as_ptr(),
        layer_lengths: layer_lengths.as_ptr(),
        layer_count: layers.len(),
        draw_order: order_bytes.as_ptr(),
        draw_order_length: order_bytes.len(),
        draw_order_count: order.len() as u32,
    };
    let mut depth = infer::CastorInferParallaxDepth {
        tags: depth_tag_bytes.as_ptr(),
        tags_length: depth_tag_bytes.len(),
        tag_count: depth_tags.len() as u32,
        means: means.as_ptr(),
        means_length: means.len(),
        has_frame: 0,
        has_planes: 0,
        frame: infer::CastorInferParallaxFrame::default(),
        planes: plane_ptrs.as_ptr(),
        plane_lengths: plane_lengths.as_ptr(),
        plane_count: 0,
    };
    let mut ownership = parallax_ownership();
    mutate(
        &mut parts,
        &mut depth,
        &mut ownership,
        &mut layer_ptrs,
        &mut layer_lengths,
        &mut plane_ptrs,
        &mut plane_lengths,
    );
    infer::castor_infer_part_parallax_begin(work, &parts, &depth, &ownership)
}

#[test]
fn part_parallax_ffi_full_handoff_and_layer_operations() {
    unsafe {
        let (layers, source) = parallax_fixture();
        let order = PARALLAX_ORDER.to_vec();
        let depth_tags = parallax_depth_tags();
        let means: Vec<f32> = (0..depth_tags.len()).map(|k| 0.15 + (k % 7) as f32 * 0.1).collect();
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, _, _, _, _, _, _| {}),
            CASTOR_OK
        );
        // The parallax state has no model request.
        assert!(infer::castor_infer_work_request_model(work).is_null());
        assert!(infer::castor_infer_work_request_input(work).is_null());
        assert!(infer::castor_infer_work_request_output(work).is_null());
        assert_eq!(infer::castor_infer_work_request_output_count(work), 0);
        assert_eq!(infer::castor_infer_work_request_batch_count(work), 0);
        // Starting over while active is an invalid state.
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, _, _, _, _, _, _| {}),
            CASTOR_INVALID_STATE
        );

        // layer(front) -> output_info -> take_output.
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 0, source.as_ptr(), source.len(), 16, 16),
            CASTOR_OK
        );
        let mut has = 9u32;
        let mut rect = [0i64; 4];
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_OK);
        assert_eq!(has, 1);
        assert!(rect[2] >= 4 && rect[3] >= 4);
        let width = rect[2] as usize;
        let height = rect[3] as usize;
        let bytes = width * height * 4;
        let mut out = vec![0u8; bytes];
        // Wrong length fails without clearing the pending output.
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, out.as_mut_ptr(), bytes - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, out.as_mut_ptr(), bytes),
            CASTOR_OK
        );
        assert!(out.iter().any(|&byte| byte != 0));
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, out.as_mut_ptr(), bytes),
            CASTOR_INVALID_STATE
        );
        // group 2 eyebrow -> pending; group 3 Rest -> nil is success.
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 2, source.as_ptr(), source.len(), 16, 16),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_OK);
        assert_eq!(has, 1);
        let mut take_bytes = vec![0u8; rect[2] as usize * rect[3] as usize * 4];
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, take_bytes.as_mut_ptr(), take_bytes.len()),
            CASTOR_OK
        );
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 3, source.as_ptr(), source.len(), 16, 16),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_OK);
        assert_eq!(has, 0);
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, take_bytes.as_mut_ptr(), take_bytes.len()),
            CASTOR_INVALID_STATE
        );
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 7, source.as_ptr(), source.len(), 16, 16),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 0, source.as_ptr(), source.len() - 1, 16, 16),
            CASTOR_INVALID_ARGUMENT
        );
        // Unsupported source dimensions are rejected.
        assert_eq!(
            infer::castor_infer_part_parallax_layer(
                work, 0, source.as_ptr(), source.len(), 8, 8),
            CASTOR_INVALID_ARGUMENT
        );

        // pulledLayer(bottomwear) and the left arm range.
        let bottomwear = std::ffi::CString::new("bottomwear").unwrap();
        assert_eq!(
            infer::castor_infer_part_parallax_pulled_layer(
                work, bottomwear.as_ptr(),
                source.as_ptr(), source.len(), 16, 16,
                source.as_ptr(), source.len(), 16, 16,
                0, 0, 0, 0.0, 0.0, 400.0),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_OK);
        assert_eq!(has, 1);
        let mut pulled = vec![0u8; rect[2] as usize * rect[3] as usize * 4];
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, pulled.as_mut_ptr(), pulled.len()),
            CASTOR_OK
        );
        assert!(pulled.iter().any(|&byte| byte != 0));
        let handwear = std::ffi::CString::new("handwear").unwrap();
        assert_eq!(
            infer::castor_infer_part_parallax_pulled_layer(
                work, handwear.as_ptr(),
                source.as_ptr(), source.len(), 16, 16,
                source.as_ptr(), source.len(), 16, 16,
                0, 0, 1, -1000.0, 8.0, 400.0),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_OK);
        assert_eq!(has, 1);
        let mut left = vec![0u8; rect[2] as usize * rect[3] as usize * 4];
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(work, left.as_mut_ptr(), left.len()),
            CASTOR_OK
        );
        // A bogus range or divisor fails without changing state.
        assert_eq!(
            infer::castor_infer_part_parallax_pulled_layer(
                work, bottomwear.as_ptr(),
                source.as_ptr(), source.len(), 16, 16,
                source.as_ptr(), source.len(), 16, 16,
                0, 0, 1, 8.0, 1.0, 400.0),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            infer::castor_infer_part_parallax_pulled_layer(
                work, bottomwear.as_ptr(),
                source.as_ptr(), source.len(), 16, 16,
                source.as_ptr(), source.len(), 16, 16,
                0, 0, 0, 0.0, 0.0, 0.0),
            CASTOR_INVALID_ARGUMENT
        );

        // limitingPulledVisibility (handwear to left columns).
        let ranges = [0.0f32, 8.0];
        assert_eq!(
            infer::castor_infer_part_parallax_limiting_pulled_visibility(
                work, handwear.as_ptr(), ranges.as_ptr(), 1),
            CASTOR_OK
        );
        let bad_ranges = [f32::NAN, 8.0];
        assert_eq!(
            infer::castor_infer_part_parallax_limiting_pulled_visibility(
                work, handwear.as_ptr(), bad_ranges.as_ptr(), 1),
            CASTOR_INVALID_ARGUMENT
        );

        // removingHair writes directly into out_pixels.
        let mut texture = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = (y * 8 + x) * 4;
                texture[i] = 200;
                texture[i + 1] = 120;
                texture[i + 2] = 60;
                texture[i + 3] = 255;
            }
        }
        let mut removed = vec![0u8; texture.len()];
        assert_eq!(
            infer::castor_infer_part_parallax_removing_hair(
                work, texture.as_ptr(), texture.len(), 8, 8, 3, 2,
                source.as_ptr(), source.len(), 16, 16, 1,
                1, 1, 1, removed.as_mut_ptr(), removed.len()),
            CASTOR_OK
        );
        assert_ne!(removed, texture);
        let mut untouched = vec![0u8; texture.len()];
        assert_eq!(
            infer::castor_infer_part_parallax_removing_hair(
                work, texture.as_ptr(), texture.len(), 8, 8, 3, 2,
                source.as_ptr(), source.len(), 16, 16, 0,
                0, 0, 0, untouched.as_mut_ptr(), untouched.len()),
            CASTOR_OK
        );
        assert_eq!(untouched, texture);
        let mut sentinel = vec![0x5Au8; texture.len()];
        assert_eq!(
            infer::castor_infer_part_parallax_removing_hair(
                work, texture.as_ptr(), texture.len(), 8, 8, 3, 2,
                source.as_ptr(), source.len(), 16, 16, 1,
                1, 1, 1, sentinel.as_mut_ptr(), sentinel.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 0x5A));
        assert_eq!(
            infer::castor_infer_part_parallax_removing_hair(
                work, texture.as_ptr(), texture.len(), 8, 8, 3, 2,
                source.as_ptr(), source.len(), 16, 16, 9,
                1, 1, 1, sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 0x5A));

        // removingPulled processes tags in PartParallax.pulledTags order:
        // reversed tag lists produce identical output.
        let mut body = vec![0u8; 16 * 16 * 4];
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) * 4;
                body[i] = 180;
                body[i + 1] = 150;
                body[i + 2] = 120;
                body[i + 3] = 255;
            }
        }
        let tags_forward = parallax_nul_list(&["bottomwear", "objects"]);
        let tags_reverse = parallax_nul_list(&["objects", "bottomwear"]);
        let mut out_a = vec![0u8; body.len()];
        let mut out_b = vec![0u8; body.len()];
        assert_eq!(
            infer::castor_infer_part_parallax_removing_pulled(
                work, body.as_ptr(), body.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16,
                tags_forward.as_ptr(), tags_forward.len(), 2,
                out_a.as_mut_ptr(), out_a.len()),
            CASTOR_OK
        );
        assert_eq!(
            infer::castor_infer_part_parallax_removing_pulled(
                work, body.as_ptr(), body.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16,
                tags_reverse.as_ptr(), tags_reverse.len(), 2,
                out_b.as_mut_ptr(), out_b.len()),
            CASTOR_OK
        );
        assert_eq!(out_a, out_b);
        let bad_tag = parallax_nul_list(&["unknown"]);
        let mut sentinel = vec![0x33u8; body.len()];
        assert_eq!(
            infer::castor_infer_part_parallax_removing_pulled(
                work, body.as_ptr(), body.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16,
                bad_tag.as_ptr(), bad_tag.len(), 1,
                sentinel.as_mut_ptr(), sentinel.len()),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 0x33));
        assert_eq!(
            infer::castor_infer_part_parallax_removing_pulled(
                work, body.as_ptr(), body.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16,
                tags_forward.as_ptr(), tags_forward.len(), 2,
                sentinel.as_mut_ptr(), sentinel.len() - 1),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(sentinel.iter().all(|&byte| byte == 0x33));

        // Batched depth: finite outputs, non-finite input rejected untouched.
        let points = [5.0f32, 5.0, 8.0, 10.0, 2.0, 3.0];
        let mut z = [7.0f32; 3];
        let mut weight = [8.0f32; 3];
        assert_eq!(
            infer::castor_infer_part_parallax_depth(
                work, 0, points.as_ptr(), 3, 2.0, z.as_mut_ptr(), weight.as_mut_ptr()),
            CASTOR_OK
        );
        assert!(z.iter().all(|value| value.is_finite()));
        assert!(weight.iter().all(|value| value.is_finite() && *value >= 0.0));
        assert_eq!(
            infer::castor_infer_part_parallax_depth(
                work, 9, points.as_ptr(), 3, 2.0, z.as_mut_ptr(), weight.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        let bad_points = [1.0f32, 1.0, 2.0, 2.0, 3.0, f32::NAN];
        let mut z_sentinel = [4.0f32; 3];
        let mut w_sentinel = [5.0f32; 3];
        assert_eq!(
            infer::castor_infer_part_parallax_depth(
                work, 0, bad_points.as_ptr(), 3, 2.0, z_sentinel.as_mut_ptr(), w_sentinel.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(z_sentinel, [4.0; 3]);
        assert_eq!(w_sentinel, [5.0; 3]);
        assert_eq!(
            infer::castor_infer_part_parallax_depth(
                work, 0, points.as_ptr(), 3, f32::INFINITY, z.as_mut_ptr(), weight.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );

        // Batched exposed-leg cover.
        let mut cover = [9.0f32; 3];
        assert_eq!(
            infer::castor_infer_part_parallax_exposed_leg_cover(
                work, points.as_ptr(), 3, cover.as_mut_ptr()),
            CASTOR_OK
        );
        assert!(cover.iter().all(|value| value.is_finite() && (0.0..=1.0).contains(value)));
        let mut cover_sentinel = [6.0f32; 2];
        let bad_cover_points = [1.0f32, 1.0, f32::NAN, 2.0];
        assert_eq!(
            infer::castor_infer_part_parallax_exposed_leg_cover(
                work, bad_cover_points.as_ptr(), 2, cover_sentinel.as_mut_ptr()),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(cover_sentinel, [6.0; 2]);
        assert_eq!(infer::castor_infer_part_parallax_exposed_leg_cover(work, points.as_ptr(), 0, std::ptr::null_mut()), CASTOR_OK);

        // A depth map with planes exercises the canvasPlane resampling path.
        let mut work2: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work2), CASTOR_OK);
        let plane_count = depth_tags.len();
        let mut frame_planes: Vec<Vec<f32>> = (0..plane_count)
            .map(|k| (0..(16 * 16)).map(|i| ((i * 7 + k * 11) % 31) as f32 / 31.0).collect())
            .collect();
        let mut frame_ptrs: Vec<*const f32> = frame_planes.iter().map(Vec::as_ptr).collect();
        let mut frame_lengths: Vec<usize> = frame_planes.iter().map(Vec::len).collect();
        let frame = infer::CastorInferParallaxFrame {
            width: 16,
            height: 16,
            offset_x: 1,
            offset_y: 1,
            fitted_width: 12,
            fitted_height: 12,
            canvas_width: 16,
            canvas_height: 16,
        };
        assert_eq!(
            parallax_begin_with(work2, &layers, &order, &depth_tags, &means, |_, depth, _, _, _, _, _| {
                depth.has_frame = 1;
                depth.has_planes = 1;
                depth.frame = frame;
                depth.planes = frame_ptrs.as_ptr();
                depth.plane_lengths = frame_lengths.as_ptr();
                depth.plane_count = plane_count;
            }),
            CASTOR_OK
        );
        let mut z2 = [0.0f32; 3];
        let mut w2 = [0.0f32; 3];
        assert_eq!(
            infer::castor_infer_part_parallax_depth(
                work2, 1, points.as_ptr(), 3, 2.0, z2.as_mut_ptr(), w2.as_mut_ptr()),
            CASTOR_OK
        );
        assert!(z2.iter().all(|value| value.is_finite()));
        assert_ne!(z, z2);
        assert_eq!(infer::castor_infer_work_destroy(work2), ());
        // Silence helper-only mutation warnings without changing test data.
        let _ = (&mut frame_ptrs, &mut frame_lengths, &mut frame_planes);

        assert_eq!(infer::castor_infer_work_destroy(work), ());
    }
}

#[test]
fn part_parallax_ffi_rejects_bad_inputs_and_poisoned_handles() {
    unsafe {
        let (layers, source) = parallax_fixture();
        let order = PARALLAX_ORDER.to_vec();
        let depth_tags = parallax_depth_tags();
        let means: Vec<f32> = (0..depth_tags.len()).map(|k| 0.1 + (k % 5) as f32 * 0.15).collect();
        let mut work: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut work), CASTOR_OK);

        // Calls before begin report the wrong state and leave state usable.
        let mut has = 0u32;
        let mut rect = [0i64; 4];
        assert_eq!(
            infer::castor_infer_part_parallax_layer(work, 0, source.as_ptr(), source.len(), 16, 16),
            CASTOR_INVALID_STATE
        );
        assert_eq!(infer::castor_infer_part_parallax_output_info(work, &mut has, rect.as_mut_ptr()), CASTOR_INVALID_STATE);
        let mut out = vec![0u8; 16];
        assert_eq!(infer::castor_infer_part_parallax_take_output(work, out.as_mut_ptr(), out.len()), CASTOR_INVALID_STATE);
        let bottomwear = std::ffi::CString::new("bottomwear").unwrap();
        assert_eq!(
            infer::castor_infer_part_parallax_pulled_layer(
                work, bottomwear.as_ptr(),
                source.as_ptr(), source.len(), 16, 16,
                source.as_ptr(), source.len(), 16, 16,
                0, 0, 0, 0.0, 0.0, 400.0),
            CASTOR_INVALID_STATE
        );
        assert_eq!(
            infer::castor_infer_part_parallax_removing_hair(
                work, source.as_ptr(), source.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16, 1, 1, 1, 1,
                out.as_mut_ptr(), out.len()),
            CASTOR_INVALID_STATE
        );
        let tag_bytes = parallax_nul_list(&["bottomwear"]);
        assert_eq!(
            infer::castor_infer_part_parallax_removing_pulled(
                work, source.as_ptr(), source.len(), 16, 16, 0, 0,
                source.as_ptr(), source.len(), 16, 16,
                tag_bytes.as_ptr(), tag_bytes.len(), 1,
                out.as_mut_ptr(), out.len()),
            CASTOR_INVALID_STATE
        );
        let ranges = [0.0f32, 8.0];
        assert_eq!(
            infer::castor_infer_part_parallax_limiting_pulled_visibility(
                work, bottomwear.as_ptr(), ranges.as_ptr(), 1),
            CASTOR_INVALID_STATE
        );
        let points = [1.0f32, 1.0];
        let mut z = [0.0f32; 1];
        let mut w = [0.0f32; 1];
        assert_eq!(
            infer::castor_infer_part_parallax_depth(work, 0, points.as_ptr(), 1, 1.0, z.as_mut_ptr(), w.as_mut_ptr()),
            CASTOR_INVALID_STATE
        );
        let mut cover = [0.0f32; 1];
        assert_eq!(
            infer::castor_infer_part_parallax_exposed_leg_cover(work, points.as_ptr(), 1, cover.as_mut_ptr()),
            CASTOR_INVALID_STATE
        );

        // Bad begins leave the handle empty and reusable.
        let check = |mutate: &dyn Fn(&mut infer::CastorInferParallaxParts,
                                     &mut infer::CastorInferParallaxDepth,
                                     &mut infer::CastorInferParallaxOwnership,
                                     &mut [*const u8],
                                     &mut [usize],
                                     &mut [*const f32],
                                     &mut [usize])| {
            let status = parallax_begin_with(work, &layers, &order, &depth_tags, &means,
                |parts, depth, ownership, layer_ptrs, layer_lens, plane_ptrs, plane_lens| {
                    mutate(parts, depth, ownership, layer_ptrs, layer_lens, plane_ptrs, plane_lens);
                });
            assert_eq!(status, CASTOR_INVALID_ARGUMENT);
        };
        check(&|parts, _, _, _, _, _, _| parts.width = 0);
        check(&|parts, _, _, _, _, _, _| parts.height = 65_536);
        check(&|_, _, _, layer_ptrs, _, _, _| layer_ptrs[0] = std::ptr::null());
        check(&|_, _, _, _, layer_lens, _, _| layer_lens[0] = 3);
        check(&|parts, _, _, _, _, _, _| parts.layer_count = 23);
        check(&|parts, _, _, _, _, _, _| parts.mapping.padded_width = 0);
        check(&|parts, _, _, _, _, _, _| parts.mapping.canvas_width = 0);
        check(&|parts, _, _, _, _, _, _| parts.draw_order_count = 25);
        check(&|_, depth, _, _, _, _, _| depth.means_length = 1);
        // Depth means NaN / infinity.
        for bad in [f32::NAN, f32::INFINITY] {
            let mut bad_means = means.clone();
            bad_means[3] = bad;
            assert_eq!(
                parallax_begin_with(work, &layers, &order, &depth_tags, &bad_means, |_, _, _, _, _, _, _| {}),
                CASTOR_INVALID_ARGUMENT
            );
        }
        // Missing frame for planes and bad plane counts/lengths/values.
        let bad_plane = vec![0.5f32; 16 * 16];
        let plane_ptrs: Vec<*const f32> = vec![bad_plane.as_ptr(); depth_tags.len()];
        let plane_lens: Vec<usize> = vec![bad_plane.len(); depth_tags.len()];
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, depth, _, _, _, _, _| {
                depth.has_planes = 1;
                depth.has_frame = 0;
                depth.planes = plane_ptrs.as_ptr();
                depth.plane_lengths = plane_lens.as_ptr();
                depth.plane_count = depth_tags.len();
            }),
            CASTOR_INVALID_ARGUMENT
        );
        let mut bad_plane_nan = bad_plane.clone();
        bad_plane_nan[7] = f32::NAN;
        let plane_ptrs_nan: Vec<*const f32> = vec![bad_plane_nan.as_ptr(); depth_tags.len()];
        let frame = infer::CastorInferParallaxFrame {
            width: 16,
            height: 16,
            offset_x: 0,
            offset_y: 0,
            fitted_width: 16,
            fitted_height: 16,
            canvas_width: 16,
            canvas_height: 16,
        };
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, depth, _, _, _, _, _| {
                depth.has_planes = 1;
                depth.has_frame = 1;
                depth.frame = frame;
                depth.planes = plane_ptrs_nan.as_ptr();
                depth.plane_lengths = plane_lens.as_ptr();
                depth.plane_count = depth_tags.len();
            }),
            CASTOR_INVALID_ARGUMENT
        );
        let mut short_lens = plane_lens.clone();
        short_lens[2] = 3;
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, depth, _, _, _, _, _| {
                depth.has_planes = 1;
                depth.has_frame = 1;
                depth.frame = frame;
                depth.planes = plane_ptrs.as_ptr();
                depth.plane_lengths = short_lens.as_ptr();
                depth.plane_count = depth_tags.len();
            }),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, depth, _, _, _, _, _| {
                depth.has_planes = 1;
                depth.has_frame = 1;
                depth.frame = frame;
                depth.planes = plane_ptrs.as_ptr();
                depth.plane_lengths = plane_lens.as_ptr();
                depth.plane_count = depth_tags.len() - 1;
            }),
            CASTOR_INVALID_ARGUMENT
        );
        // Non-finite ownership rectangle fails without creating a session.
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, _, ownership, _, _, _, _| {
                ownership.head.width = f64::NAN;
            }),
            CASTOR_INVALID_ARGUMENT
        );
        // Null parts/depth/ownership is rejected, NULL ownership is allowed.
        assert_eq!(
            infer::castor_infer_part_parallax_begin(work, std::ptr::null(), std::ptr::null(), std::ptr::null()),
            CASTOR_INVALID_ARGUMENT
        );
        // A valid begin still succeeds after all rejected attempts.
        assert_eq!(
            parallax_begin_with(work, &layers, &order, &depth_tags, &means, |_, _, _, _, _, _, _| {}),
            CASTOR_OK
        );
        assert_eq!(infer::castor_infer_work_destroy(work), ());

        // Poisoned handles reject every parallax call until destroyed.
        let mut poisoned: *mut infer::CastorInferWork = std::ptr::null_mut();
        assert_eq!(infer::castor_infer_work_create(&mut poisoned), CASTOR_OK);
        assert_eq!(castor_test_panic_on_infer_work(poisoned), CASTOR_INTERNAL_ERROR);
        assert_eq!(
            parallax_begin_with(poisoned, &layers, &order, &depth_tags, &means, |_, _, _, _, _, _, _| {}),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(
            infer::castor_infer_part_parallax_layer(poisoned, 0, source.as_ptr(), source.len(), 16, 16),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(
            infer::castor_infer_part_parallax_output_info(poisoned, &mut has, rect.as_mut_ptr()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(
            infer::castor_infer_part_parallax_take_output(poisoned, out.as_mut_ptr(), out.len()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(
            infer::castor_infer_part_parallax_depth(poisoned, 0, points.as_ptr(), 1, 1.0, z.as_mut_ptr(), w.as_mut_ptr()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(
            infer::castor_infer_part_parallax_exposed_leg_cover(poisoned, points.as_ptr(), 1, cover.as_mut_ptr()),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(infer::castor_infer_work_destroy(poisoned), ());
    }
}

// ------------------------------------------------- phase 5 scaffold ---

#[test]
fn phase5_limit_checks_return_status_codes() {
    assert_eq!(
        unsafe { conversation::castor_conversation_check_input(4 * 1024 * 1024) },
        CASTOR_OK
    );
    assert_eq!(
        unsafe { conversation::castor_conversation_check_input(4 * 1024 * 1024 + 1) },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(
        unsafe { conversation::castor_conversation_check_tokenizer(64 * 1024 * 1024) },
        CASTOR_OK
    );
    assert_eq!(
        unsafe { conversation::castor_conversation_check_tokenizer(64 * 1024 * 1024 + 1) },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(
        unsafe { install::castor_install_check_archive_size(2 * 1024 * 1024 * 1024) },
        CASTOR_OK
    );
    assert_eq!(
        unsafe { install::castor_install_check_archive_size(2 * 1024 * 1024 * 1024 + 1) },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(unsafe { install::castor_install_check_request_size(8192) }, CASTOR_OK);
    assert_eq!(unsafe { install::castor_install_check_request_size(8193) }, CASTOR_INVALID_ARGUMENT);
}

#[test]
fn phase5_handle_scaffolds_poison_and_keep_destroy_usable() {
    let talk = conversation::CastorConversationHandle::new_for_test();
    assert!(!talk.is_poisoned());
    let fallback = unsafe {
        crate::ffi_guard_handle_or(&talk, 7i32, || -> i32 {
            panic!("conversation handle probe");
        })
    };
    assert_eq!(fallback, 7);
    assert!(talk.is_poisoned());
    let rejected = unsafe { crate::ffi_guard_handle_or(&talk, 7i32, || 0) };
    assert_eq!(rejected, 7);

    let work = install::CastorInstallHandle::new_for_test();
    assert!(!work.is_poisoned());
    let fallback = unsafe {
        crate::ffi_guard_handle_or(&work, 9i32, || -> i32 {
            panic!("install handle probe");
        })
    };
    assert_eq!(fallback, 9);
    assert!(work.is_poisoned());
    let rejected = unsafe { crate::ffi_guard_handle_or(&work, 9i32, || 0) };
    assert_eq!(rejected, 9);
}

#[test]
fn phase5_json_validate_statuses() {
    let valid = br#"{"a":1,"a":2,}"#;
    assert_eq!(
        unsafe { format::castor_format_json_validate(valid.as_ptr(), valid.len()) },
        format::CASTOR_FORMAT_OK
    );
    let invalid = br#"{"a":1e999}"#;
    assert_eq!(
        unsafe { format::castor_format_json_validate(invalid.as_ptr(), invalid.len()) },
        format::CASTOR_FORMAT_MALFORMED
    );
    assert_eq!(
        unsafe { format::castor_format_json_validate(std::ptr::null(), 0) },
        format::CASTOR_FORMAT_INVALID_ARGUMENT
    );
    let empty = b"";
    assert_eq!(
        unsafe { format::castor_format_json_validate(empty.as_ptr(), 0) },
        format::CASTOR_FORMAT_MALFORMED
    );
}

// ------------------------------------------------- phase 5 A kernels ---

#[test]
fn conversation_wave_decode_statuses_and_blob_layout() {
    fn wav(audio: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&((36 + audio.len() + (audio.len() & 1)) as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&24000u32.to_le_bytes());
        bytes.extend_from_slice(&(24000u32 * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
        bytes.extend_from_slice(audio);
        if audio.len() & 1 == 1 {
            bytes.push(0);
        }
        bytes
    }
    let valid = wav(&[0, 128, 255, 127, 0, 0]);
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { conversation::castor_conversation_wave_decode(valid.as_ptr(), valid.len(), &mut blob, &mut length) },
        CASTOR_OK
    );
    assert_eq!(length, 24 + 6);
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CWAV");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 24000);
    assert_eq!(u64::from_le_bytes(bytes[16..24].try_into().unwrap()), 3);
    assert_eq!(i16::from_le_bytes(bytes[24..26].try_into().unwrap()), -32768);
    assert_eq!(i16::from_le_bytes(bytes[26..28].try_into().unwrap()), 32767);
    assert_eq!(i16::from_le_bytes(bytes[28..30].try_into().unwrap()), 0);
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let invalid = b"RIFFinvalid";
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_wave_decode(
                invalid.as_ptr(),
                invalid.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);

    let huge = vec![0u8; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_wave_decode(
                huge.as_ptr(),
                huge.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_wave_decode(
                std::ptr::null(),
                0,
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
    unsafe { conversation::castor_conversation_result_free(std::ptr::null_mut(), 0) };
}

#[test]
fn conversation_model_scale_statuses_and_blob_layout() {
    let text = b"model-7B-q4";
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { conversation::castor_conversation_model_scale(text.as_ptr(), text.len(), &mut blob, &mut length) },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CMDL");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(f64::from_bits(u64::from_le_bytes(bytes[12..20].try_into().unwrap())), 7.0);
    assert_eq!(u32::from_le_bytes(bytes[20..24].try_into().unwrap()), 2);
    assert_eq!(&bytes[24..26], b"7B");
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let none = b"qwen2.5:latest";
    let mut blob2: *mut u8 = std::ptr::null_mut();
    let mut length2 = 0usize;
    assert_eq!(
        unsafe { conversation::castor_conversation_model_scale(none.as_ptr(), none.len(), &mut blob2, &mut length2) },
        CASTOR_OK
    );
    let bytes2 = unsafe { std::slice::from_raw_parts(blob2, length2) };
    assert_eq!(length2, 24);
    assert_eq!(u32::from_le_bytes(bytes2[8..12].try_into().unwrap()), 0);
    unsafe { conversation::castor_conversation_result_free(blob2, length2) };

    let invalid = [0xFFu8, 0xFE];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_model_scale(
                invalid.as_ptr(),
                invalid.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);
    let huge = vec![b'a'; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_model_scale(
                huge.as_ptr(),
                huge.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_model_scale(
                std::ptr::null(),
                0,
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
}

#[test]
fn conversation_feeling_handle_load_encode_and_poison() {
    let json = r#"{
        "added_tokens": [{"id":1,"content":"<s>"},{"id":2,"content":"</s>"}],
        "model": {"type":"Unigram","unk_id":0,"vocab":[
            ["<unk>",0.0],["<s>",0.0],["</s>",0.0],["▁",-2.0],["あ",-3.0],["a",-1.0]
        ]}
    }"#;
    let mut handle: *mut conversation::CastorConversationHandle = std::ptr::null_mut();
    let mut begin_id = -1i32;
    let mut end_id = -1i32;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_feeling_load(
                json.as_ptr(),
                json.len(),
                &mut handle,
                &mut begin_id,
                &mut end_id,
            )
        },
        CASTOR_OK
    );
    assert!(!handle.is_null());
    assert_eq!((begin_id, end_id), (1, 2));

    let text = "a あ".as_bytes();
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_feeling_piece_ids(
                handle,
                text.as_ptr(),
                text.len(),
                &mut blob,
                &mut length,
            )
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CFTK");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 3);
    assert_eq!(i32::from_le_bytes(bytes[16..20].try_into().unwrap()), 5);
    assert_eq!(i32::from_le_bytes(bytes[20..24].try_into().unwrap()), 3);
    assert_eq!(i32::from_le_bytes(bytes[24..28].try_into().unwrap()), 4);
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let mut encoded_blob: *mut u8 = std::ptr::null_mut();
    let mut encoded_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_feeling_encode(
                handle,
                text.as_ptr(),
                text.len(),
                3,
                &mut encoded_blob,
                &mut encoded_length,
            )
        },
        CASTOR_OK
    );
    let encoded = unsafe { std::slice::from_raw_parts(encoded_blob, encoded_length) };
    assert_eq!(u64::from_le_bytes(encoded[8..16].try_into().unwrap()), 3);
    assert_eq!(i32::from_le_bytes(encoded[16..20].try_into().unwrap()), 1);
    assert_eq!(i32::from_le_bytes(encoded[20..24].try_into().unwrap()), 5);
    assert_eq!(i32::from_le_bytes(encoded[24..28].try_into().unwrap()), 2);
    unsafe { conversation::castor_conversation_result_free(encoded_blob, encoded_length) };

    // Invalid tokenizer leaves outputs untouched and returns MALFORMED.
    let bad = b"not json";
    let mut untouched_handle: *mut conversation::CastorConversationHandle = 0x1 as *mut _;
    let mut untouched_begin = 77i32;
    let mut untouched_end = 88i32;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_feeling_load(
                bad.as_ptr(),
                bad.len(),
                &mut untouched_handle,
                &mut untouched_begin,
                &mut untouched_end,
            )
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_handle as usize, 0x1);
    assert_eq!((untouched_begin, untouched_end), (77, 88));

    // Poisoning rejects further calls but still allows destruction.
    unsafe { (&*handle).poison() };
    let mut poisoned_blob: *mut u8 = 0x1 as *mut u8;
    let mut poisoned_length = 9usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_feeling_piece_ids(
                handle,
                text.as_ptr(),
                text.len(),
                &mut poisoned_blob,
                &mut poisoned_length,
            )
        },
        CASTOR_INTERNAL_ERROR
    );
    assert_eq!(poisoned_blob as usize, 0x1);
    assert_eq!(poisoned_length, 9);
    unsafe { conversation::castor_conversation_handle_free(handle) };
    unsafe { conversation::castor_conversation_handle_free(std::ptr::null_mut()) };
}

#[test]
fn conversation_agent_routing_statuses_and_blob_layout() {
    for (text, expected) in [("ファイルを開いて", 1u32), ("latest news", 0u32), ("", 0u32)] {
        let bytes_in = text.as_bytes();
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        assert_eq!(
            unsafe {
                conversation::castor_conversation_agent_routing(
                    bytes_in.as_ptr(),
                    bytes_in.len(),
                    &mut blob,
                    &mut length,
                )
            },
            CASTOR_OK
        );
        let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
        assert_eq!(length, 12);
        assert_eq!(&bytes[0..4], b"CAGT");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), expected, "{text}");
        unsafe { conversation::castor_conversation_result_free(blob, length) };
    }
    let invalid = [0xFFu8];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_agent_routing(
                invalid.as_ptr(),
                invalid.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);
    let huge = vec![b'a'; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_agent_routing(
                huge.as_ptr(),
                huge.len(),
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_agent_routing(
                std::ptr::null(),
                0,
                &mut untouched_blob,
                &mut untouched_length,
            )
        },
        CASTOR_INVALID_ARGUMENT
    );
}

#[test]
fn conversation_preferences_read_write_blob_and_errors() {
    let input = br#"{"personality":"hello","naturalFaceMotion2":false,"scale":1.5,"unknown":1}"#;
    for write in [false, true] {
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = unsafe {
            if write {
                conversation::castor_conversation_preferences_write(
                    input.as_ptr(), input.len(), &mut blob, &mut length)
            } else {
                conversation::castor_conversation_preferences_read(
                    input.as_ptr(), input.len(), &mut blob, &mut length)
            }
        };
        assert_eq!(status, CASTOR_OK);
        let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
        assert_eq!(&bytes[0..4], b"CPRF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
        let json_length = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(json_length + 12, length);
        let json = std::str::from_utf8(&bytes[12..]).unwrap();
        assert!(json.contains(r#""naturalFaceMotion2":false"#));
        assert!(!json.contains("naturalFaceMotion\""));
        assert!(!json.contains("unknown"));
        unsafe { conversation::castor_conversation_result_free(blob, length) };
    }

    let bad = br#"{"scale":9}"#;
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_preferences_read(
                bad.as_ptr(), bad.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_preferences_write(
                bad.as_ptr(), bad.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);

    let huge = vec![b' '; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_preferences_read(
                huge.as_ptr(), huge.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_preferences_read(
                std::ptr::null(), 0, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
}

#[test]
fn conversation_reply_parse_blob_layout_and_errors() {
    let input = br#"{"response":" Hello. ","motion_state":"thinking","tts":{"emotion":"happy","intensity":0.85,"speaking_rate":1.25,"performance_note":" note "}}"#;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                input.as_ptr(), input.len(), 0, &mut blob, &mut length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CRPY");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 1);
    assert_eq!(f64::from_bits(u64::from_le_bytes(bytes[16..24].try_into().unwrap())), 0.85);
    assert_eq!(f64::from_bits(u64::from_le_bytes(bytes[24..32].try_into().unwrap())), 1.25);
    assert_eq!(u32::from_le_bytes(bytes[32..36].try_into().unwrap()), 1);
    let text_length = u32::from_le_bytes(bytes[36..40].try_into().unwrap()) as usize;
    let note_length = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    assert_eq!(text_length + note_length + 44, length);
    assert_eq!(&bytes[44..44 + text_length], b"Hello.");
    assert_eq!(&bytes[44 + text_length..], b"note");
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    // Wrong shapes return a plain fallback result, not MALFORMED.
    let plain = b"not json";
    let mut plain_blob: *mut u8 = std::ptr::null_mut();
    let mut plain_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                plain.as_ptr(), plain.len(), 3, &mut plain_blob, &mut plain_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(plain_blob, plain_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 3);
    assert_eq!(u32::from_le_bytes(bytes[32..36].try_into().unwrap()), 0);
    assert_eq!(&bytes[44..], b"not json");
    unsafe { conversation::castor_conversation_result_free(plain_blob, plain_length) };

    // Invalid UTF-8 and out-of-range fallback motion are invalid arguments/malformed.
    let invalid = [0xFFu8];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                invalid.as_ptr(), invalid.len(), 0, &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                plain.as_ptr(), plain.len(), 4, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);
    let huge = vec![b'a'; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                huge.as_ptr(), huge.len(), 0, &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reply_parse(
                std::ptr::null(), 0, 0, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
}

#[test]
fn conversation_sentence_stream_state_blobs_and_limits() {
    let initial = b"Hi";
    let mut handle: *mut conversation::CastorConversationHandle = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_create(
                initial.as_ptr(), initial.len(), &mut handle)
        },
        CASTOR_OK
    );
    assert!(!handle.is_null());

    let delta = " there. Next".as_bytes();
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                handle, delta.as_ptr(), delta.len(), &mut blob, &mut length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CSST");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    let sentence_len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    assert_eq!(&bytes[20..20 + sentence_len], b"Hi there.");
    let pending_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(length, 20 + sentence_len + pending_len);
    assert_eq!(&bytes[20 + sentence_len..], b" Next");
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let mut flush_blob: *mut u8 = std::ptr::null_mut();
    let mut flush_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_flush(
                handle, &mut flush_blob, &mut flush_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(flush_blob, flush_length) };
    assert_eq!(&bytes[0..4], b"CSFL");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize, 4);
    assert_eq!(&bytes[16..], b"Next");
    unsafe { conversation::castor_conversation_result_free(flush_blob, flush_length) };

    // Empty flush yields present=0 and just the 16-byte header.
    let mut empty_blob: *mut u8 = std::ptr::null_mut();
    let mut empty_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_flush(
                handle, &mut empty_blob, &mut empty_length)
        },
        CASTOR_OK
    );
    assert_eq!(empty_length, 16);
    let bytes = unsafe { std::slice::from_raw_parts(empty_blob, empty_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 0);
    unsafe { conversation::castor_conversation_result_free(empty_blob, empty_length) };

    // Over-limit delta fails without touching outputs; UTF-8 errors are MALFORMED.
    let huge = vec![b'a'; 4 * 1024 * 1024 + 1];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                handle, huge.as_ptr(), huge.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    let invalid = [0xFFu8];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                handle, invalid.as_ptr(), invalid.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                std::ptr::null_mut(), delta.as_ptr(), delta.len(), &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);

    // A feeling-tokenizer handle is the wrong state for stream operations.
    let feeling = conversation::CastorConversationHandle::new_for_test();
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                &feeling as *const _ as *mut _, delta.as_ptr(), delta.len(),
                &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_STATE
    );
    assert!(feeling.sentence_stream.is_none());

    // Poisoning rejects further calls but destruction still frees.
    unsafe { (&*handle).poison() };
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_append(
                handle, delta.as_ptr(), delta.len(), &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INTERNAL_ERROR
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_sentence_stream_flush(
                handle, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INTERNAL_ERROR
    );
    unsafe { conversation::castor_conversation_handle_free(handle) };
}

#[test]
fn conversation_speech_segments_and_reader_blobs() {
    let text = "こんにちは。元気です。".as_bytes();
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_segments(
                text.as_ptr(), text.len(), 0, 0, 80, 0, &mut blob, &mut length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CSEG");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 2);
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let mut spoken_blob: *mut u8 = std::ptr::null_mut();
    let mut spoken_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_spoken(
                text.as_ptr(), text.len(), 1, &mut spoken_blob, &mut spoken_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(spoken_blob, spoken_length) };
    assert_eq!(&bytes[0..4], b"CSEG");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 2);
    unsafe { conversation::castor_conversation_result_free(spoken_blob, spoken_length) };

    let mut neural_blob: *mut u8 = std::ptr::null_mut();
    let mut neural_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_neural(
                text.as_ptr(), text.len(), &mut neural_blob, &mut neural_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(neural_blob, neural_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    unsafe { conversation::castor_conversation_result_free(neural_blob, neural_length) };

    let first = "Hello there.";
    let second = "How are you?";
    let mut join_blob: *mut u8 = std::ptr::null_mut();
    let mut join_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_neural_join(
                first.as_ptr(), first.len(), second.as_ptr(), second.len(),
                &mut join_blob, &mut join_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(join_blob, join_length) };
    assert_eq!(&bytes[0..4], b"CSJN");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(&bytes[16..16 + len], b"Hello there. How are you?");
    unsafe { conversation::castor_conversation_result_free(join_blob, join_length) };

    // Packed list input: count=2, then two strings.
    let mut packed = Vec::new();
    packed.extend_from_slice(&2u32.to_le_bytes());
    for part in ["こんにちは。", "元気です。"] {
        packed.extend_from_slice(&(part.len() as u32).to_le_bytes());
        packed.extend_from_slice(part.as_bytes());
    }
    let mut layout_blob: *mut u8 = std::ptr::null_mut();
    let mut layout_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reader_layout(
                packed.as_ptr(), packed.len(), &mut layout_blob, &mut layout_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(layout_blob, layout_length) };
    assert_eq!(&bytes[0..4], b"CLAY");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 2);
    let mut line = -1i64;
    let progress = 0.3f64.to_bits();
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reader_current_line(
                layout_blob, layout_length, 1, progress, &mut line)
        },
        CASTOR_OK
    );
    assert_eq!(line, 1);
    unsafe { conversation::castor_conversation_result_free(layout_blob, layout_length) };

    // Invalid UTF-8 and null pointers leave outputs untouched.
    let invalid = [0xFFu8];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_segments(
                invalid.as_ptr(), invalid.len(), 0, 0, 80, 0,
                &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_spoken(
                invalid.as_ptr(), invalid.len(), 0,
                &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);
    let mut untouched_line = 77i64;
    let bad_layout = b"bad";
    assert_eq!(
        unsafe {
            conversation::castor_conversation_reader_current_line(
                bad_layout.as_ptr(), bad_layout.len(), 0, 0, &mut untouched_line)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    assert_eq!(untouched_line, 77);

    let huge = vec![b'a'; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_neural(
                huge.as_ptr(), huge.len(), &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(
        unsafe {
            conversation::castor_conversation_speech_segments(
                std::ptr::null(), 0, 0, 0, 80, 0, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
}

#[test]
fn conversation_ai_alignment_parse_validate_and_request_blobs() {
    let valid = br#"{"operation":"POME_ARILS_FACE_LAYOUT_V1","head":{"x":0.2,"y":0.1,"width":0.6,"height":0.5},"eye_left":{"x":0.3,"y":0.25,"width":0.1,"height":0.1},"eye_right":{"x":0.6,"y":0.25,"width":0.1,"height":0.1},"mouth":{"x":0.4,"y":0.45,"width":0.2,"height":0.05},"confidence":0.8,"explanation":"Review this proposal"}"#;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                valid.as_ptr(), valid.len(), 100.0, 200.0, &mut blob, &mut length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CAIA");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0);
    let payload_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(length, 16 + payload_len);
    assert_eq!(f64::from_le_bytes(bytes[16..24].try_into().unwrap()), 20.0);
    assert_eq!(f64::from_le_bytes(bytes[24..32].try_into().unwrap()), 20.0);
    assert_eq!(f64::from_le_bytes(bytes[32..40].try_into().unwrap()), 60.0);
    assert_eq!(f64::from_le_bytes(bytes[40..48].try_into().unwrap()), 100.0);
    let layout_conf = f32::from_bits(u32::from_le_bytes(bytes[16 + 128..16 + 132].try_into().unwrap()));
    assert_eq!(layout_conf, 0.8f32);
    let conf = f64::from_bits(u64::from_le_bytes(bytes[16 + 132..16 + 140].try_into().unwrap()));
    assert_eq!(conf, 0.8);
    let expl_len = u32::from_le_bytes(bytes[16 + 140..16 + 144].try_into().unwrap()) as usize;
    assert_eq!(&bytes[16 + 144..16 + 144 + expl_len], b"Review this proposal");
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    // Wrong operation outcome.
    let wrong = std::str::from_utf8(valid).unwrap().replace("POME_ARILS_FACE_LAYOUT_V1", "OTHER");
    let mut wrong_blob: *mut u8 = std::ptr::null_mut();
    let mut wrong_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                wrong.as_ptr(), wrong.len(), 100.0, 200.0, &mut wrong_blob, &mut wrong_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(wrong_blob, wrong_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 2);
    assert_eq!(wrong_length, 16);
    unsafe { conversation::castor_conversation_result_free(wrong_blob, wrong_length) };

    // Invalid geometry returns outcome 3 with the exact reason.
    let bad = std::str::from_utf8(valid).unwrap().replace("\"x\":0.2", "\"x\":-0.2");
    let mut bad_blob: *mut u8 = std::ptr::null_mut();
    let mut bad_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                bad.as_ptr(), bad.len(), 100.0, 200.0, &mut bad_blob, &mut bad_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(bad_blob, bad_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 3);
    assert_eq!(&bytes[16..], b"head has invalid normalized coordinates.");
    unsafe { conversation::castor_conversation_result_free(bad_blob, bad_length) };

    // Over the 65,536-byte response limit is invalidResponse (outcome 1).
    let huge_response = vec![b' '; 65_537];
    let mut resp_blob: *mut u8 = std::ptr::null_mut();
    let mut resp_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                huge_response.as_ptr(), huge_response.len(), 100.0, 200.0, &mut resp_blob, &mut resp_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(resp_blob, resp_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(resp_length, 16);
    unsafe { conversation::castor_conversation_result_free(resp_blob, resp_length) };

    // Validate: valid and invalid layout blobs.
    let rects: [f64; 16] = [
        20.0, 20.0, 60.0, 100.0,
        30.0, 50.0, 10.0, 20.0,
        60.0, 50.0, 10.0, 20.0,
        40.0, 90.0, 20.0, 10.0,
    ];
    let mut v_blob: *mut u8 = std::ptr::null_mut();
    let mut v_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_validate(
                rects.as_ptr(), rects.len(), 100.0, 200.0, &mut v_blob, &mut v_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(v_blob, v_length) };
    assert_eq!(&bytes[0..4], b"CAIV");
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 0);
    unsafe { conversation::castor_conversation_result_free(v_blob, v_length) };
    let mut tiny = rects;
    tiny[14] = 1.0; // mouth height 1 pixel
    let mut t_blob: *mut u8 = std::ptr::null_mut();
    let mut t_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_validate(
                tiny.as_ptr(), tiny.len(), 100.0, 200.0, &mut t_blob, &mut t_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(t_blob, t_length) };
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0);
    let reason_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    assert_eq!(&bytes[16..16 + reason_len], b"mouth is outside the image bounds.");
    unsafe { conversation::castor_conversation_result_free(t_blob, t_length) };

    // Request markdown blob with one issue string.
    let issue = b"eyesMisaligned";
    let mut packed = Vec::new();
    packed.extend_from_slice(&1u32.to_le_bytes());
    packed.extend_from_slice(&(issue.len() as u32).to_le_bytes());
    packed.extend_from_slice(issue);
    let mut r_blob: *mut u8 = std::ptr::null_mut();
    let mut r_length = 0usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_request(
                100.0, 200.0, rects.as_ptr(), rects.len(), 0.5f32.to_bits(),
                packed.as_ptr(), packed.len(), &mut r_blob, &mut r_length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(r_blob, r_length) };
    assert_eq!(&bytes[0..4], b"CAIM");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    let markdown_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    assert_eq!(markdown_len + 12, r_length);
    let markdown = std::str::from_utf8(&bytes[12..]).unwrap();
    assert!(markdown.starts_with("# Castor Arils AI operation\n\nOperation: `POME_ARILS_FACE_LAYOUT_V1`\n"));
    assert!(markdown.contains("Image size: 100 x 200\nExisting review confidence: 0.5\nExisting geometric warnings: eyesMisaligned\n"));
    unsafe { conversation::castor_conversation_result_free(r_blob, r_length) };

    // Invalid UTF-8 and limit statuses leave outputs untouched.
    let invalid = [0xFFu8];
    let mut untouched_blob = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                invalid.as_ptr(), invalid.len(), 100.0, 200.0, &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_MALFORMED
    );
    let huge = vec![b' '; 4 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_parse(
                huge.as_ptr(), huge.len(), 100.0, 200.0, &mut untouched_blob, &mut untouched_length)
        },
        conversation::CASTOR_CONVERSATION_LIMIT
    );
    assert_eq!(untouched_blob as usize, 0x1);
    assert_eq!(untouched_length, 999);
    assert_eq!(
        unsafe {
            conversation::castor_conversation_ai_alignment_validate(
                std::ptr::null(), 16, 100.0, 200.0, &mut untouched_blob, &mut untouched_length)
        },
        CASTOR_INVALID_ARGUMENT
    );
}

// ------------------------------------------------- phase 5 B-1 packageCheck ---

fn ffi_stored_zip(names: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for name in names {
        let offset = out.len() as u32;
        let bytes = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(bytes);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&0x031eu16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(names.len() as u16).to_le_bytes());
    out.extend_from_slice(&(names.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn ffi_push_string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

#[test]
fn phase5_install_b1_ffi_statuses_and_blobs() {
    // SHA-256 data and blob format.
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { install::castor_install_sha256_data(b"abc".as_ptr(), 3, &mut blob, &mut length) },
        CASTOR_OK
    );
    assert!(!blob.is_null());
    assert_eq!(length, 72);
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[..8], b"CSHA\x01\x00\x00\x00");
    assert_eq!(
        std::str::from_utf8(&bytes[8..]).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    unsafe { install::castor_install_result_free(blob, length) };

    // Null output parameters and zero-length data.
    let mut untouched: *mut u8 = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    assert_eq!(
        unsafe { install::castor_install_sha256_data(std::ptr::null(), 0, &mut untouched, &mut untouched_length) },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(untouched, untouched_length) };
    assert_eq!(bytes.len(), 72);
    assert_eq!(&bytes[..4], b"CSHA");
    unsafe { install::castor_install_result_free(untouched, untouched_length) };
    assert_eq!(
        unsafe { install::castor_install_sha256_data(std::ptr::null(), 1, &mut untouched, &mut untouched_length) },
        CASTOR_INVALID_ARGUMENT
    );

    // SHA-256 file errors map to INVALID (Swift retries and throws its own error).
    let mut untouched = 0x1 as *mut u8;
    let mut untouched_length = 999usize;
    let missing = std::env::temp_dir().join(format!("castor-ffi-missing-{}.bin", std::process::id()));
    let text = missing.to_string_lossy();
    assert_eq!(
        unsafe {
            install::castor_install_sha256_file(text.as_ptr(), text.len(), &mut untouched, &mut untouched_length)
        },
        install::CASTOR_INSTALL_INVALID
    );
    assert_eq!(untouched as usize, 0x1);
    assert_eq!(untouched_length, 999);

    // ZIP validate: accepted, refused and delegated to Swift.
    let good = ffi_stored_zip(&["CastorPet.exe", "swiftCore.dll"]);
    assert_eq!(
        unsafe {
            install::castor_install_zip_validate(good.as_ptr(), good.len(), b"windows_x86_64".as_ptr(), 14, 0)
        },
        CASTOR_OK
    );
    let bad = ffi_stored_zip(&["CON.dll"]);
    assert_eq!(
        unsafe { install::castor_install_zip_validate(bad.as_ptr(), bad.len(), b"windows_x86_64".as_ptr(), 14, 0) },
        install::CASTOR_INSTALL_INVALID
    );
    let non_ascii = ffi_stored_zip(&["é.dll"]);
    assert_eq!(
        unsafe {
            install::castor_install_zip_validate(non_ascii.as_ptr(), non_ascii.len(), b"windows_x86_64".as_ptr(), 14, 0)
        },
        install::CASTOR_INSTALL_DELEGATE
    );
    assert_eq!(
        unsafe { install::castor_install_zip_validate(good.as_ptr(), good.len(), b"linux".as_ptr(), 5, 0) },
        install::CASTOR_INSTALL_INVALID
    );
    assert_eq!(
        unsafe { install::castor_install_zip_validate(good.as_ptr(), good.len(), std::ptr::null(), 0, 0) },
        install::CASTOR_INSTALL_INVALID
    );

    // Package check: malformed request, accepted release and refused manifest.
    assert_eq!(
        unsafe { install::castor_install_package_check(b"CPKG".as_ptr(), 4) },
        CASTOR_INVALID_ARGUMENT
    );
    let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let asset = "Castor-v1-windows_x86_64.zip";
    let url = "https://github.com/Methurcoder/Castor/releases/download/v1/Castor-v1-windows_x86_64.zip";
    let mut request = Vec::new();
    request.extend_from_slice(b"CPKG");
    request.extend_from_slice(&1u32.to_le_bytes());
    request.extend_from_slice(&[0u8, 1, 0, 0]);
    request.extend_from_slice(&1i64.to_le_bytes());
    request.extend_from_slice(&5000i64.to_le_bytes());
    request.extend_from_slice(&1u64.to_le_bytes());
    for text in ["v1", "windows_x86_64", "v1", asset, sha, ""] {
        ffi_push_string(&mut request, text);
    }
    ffi_push_string(&mut request, asset);
    ffi_push_string(&mut request, url);
    request.extend_from_slice(&5000i64.to_le_bytes());
    assert_eq!(
        unsafe { install::castor_install_package_check(request.as_ptr(), request.len()) },
        CASTOR_OK
    );
    let mut broken = request.clone();
    let url_position = broken.windows(4).position(|window| window == b"http").unwrap();
    broken[url_position..url_position + 4].copy_from_slice(b"HTTP");
    assert_eq!(
        unsafe { install::castor_install_package_check(broken.as_ptr(), broken.len()) },
        install::CASTOR_INSTALL_INVALID
    );
    let oversized = vec![0u8; 8 * 1024 * 1024 + 1];
    assert_eq!(
        unsafe { install::castor_install_package_check(oversized.as_ptr(), oversized.len()) },
        install::CASTOR_INSTALL_LIMIT
    );

    // Version comparison and display names.
    let mut newer = 7u8;
    let tag = b"1.1.1-a";
    let older = b"1.1.1";
    assert_eq!(
        unsafe {
            install::castor_install_version_newer(tag.as_ptr(), tag.len(), older.as_ptr(), older.len(), &mut newer)
        },
        CASTOR_OK
    );
    assert_eq!(newer, 1);
    let non_ascii_tag = "１.２".as_bytes();
    newer = 7;
    assert_eq!(
        unsafe {
            install::castor_install_version_newer(
                non_ascii_tag.as_ptr(), non_ascii_tag.len(), older.as_ptr(), older.len(), &mut newer)
        },
        install::CASTOR_INSTALL_DELEGATE
    );
    assert_eq!(newer, 7);
    assert_eq!(
        unsafe {
            install::castor_install_version_newer(tag.as_ptr(), tag.len(), older.as_ptr(), older.len(), std::ptr::null_mut())
        },
        CASTOR_INVALID_ARGUMENT
    );
    let name = b"v1.1.1-b";
    assert_eq!(
        unsafe {
            install::castor_install_version_display_name(name.as_ptr(), name.len(), &mut blob, &mut length)
        },
        CASTOR_OK
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[..8], b"CVSN\x01\x00\x00\x00");
    assert_eq!(&bytes[8..], b"v1.1.1 (b)");
    unsafe { install::castor_install_result_free(blob, length) };
    let mut untouched_now = 0x1 as *mut u8;
    let mut untouched_len = 999usize;
    let non_ascii_version = "1.1.1-é".as_bytes();
    assert_eq!(
        unsafe {
            install::castor_install_version_display_name(
                non_ascii_version.as_ptr(), non_ascii_version.len(), &mut untouched_now, &mut untouched_len)
        },
        install::CASTOR_INSTALL_DELEGATE
    );
    assert_eq!(untouched_now as usize, 0x1);
    assert_eq!(untouched_len, 999);
}


#[test]
fn phase5_install_b2_ffi_zip_extract_statuses_and_cleanup() {
    let base = std::env::temp_dir().join(format!(
        "castor-ffi-extract-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    let good = ffi_stored_zip(&["one.txt", "two.txt"]);
    let archive = base.join("good.zip");
    std::fs::write(&archive, &good).unwrap();
    let archive_text = archive.to_string_lossy().into_owned();
    let destination = base.join("out");
    let destination_text = destination.to_string_lossy().into_owned();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                archive_text.as_ptr(), archive_text.len(), destination_text.as_ptr(), destination_text.len())
        },
        CASTOR_OK
    );
    assert!(destination.join("one.txt").is_file());
    assert!(destination.join("two.txt").is_file());
    // A non-empty destination is refused without touching existing files.
    std::fs::write(destination.join("keep.txt"), b"keep").unwrap();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                archive_text.as_ptr(), archive_text.len(), destination_text.as_ptr(), destination_text.len())
        },
        CASTOR_INVALID_STATE
    );
    assert_eq!(std::fs::read(destination.join("keep.txt")).unwrap(), b"keep");
    assert!(destination.join("one.txt").is_file());

    // CRC mismatch: everything written is removed, an existing empty
    // destination stays empty and a missing one is removed again.
    let mut bad_crc = ffi_stored_zip(&["first.txt"]);
    let central = bad_crc.windows(4).position(|window| window == b"PK\x01\x02").unwrap();
    bad_crc[central + 16] = 1;
    let bad_archive = base.join("bad-crc.zip");
    std::fs::write(&bad_archive, &bad_crc).unwrap();
    let bad_text = bad_archive.to_string_lossy().into_owned();
    let empty_existing = base.join("empty-existing");
    std::fs::create_dir(&empty_existing).unwrap();
    let empty_text = empty_existing.to_string_lossy().into_owned();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                bad_text.as_ptr(), bad_text.len(), empty_text.as_ptr(), empty_text.len())
        },
        install::CASTOR_INSTALL_INVALID
    );
    assert!(empty_existing.read_dir().unwrap().next().is_none());
    let missing = base.join("missing-dest");
    let missing_text = missing.to_string_lossy().into_owned();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                bad_text.as_ptr(), bad_text.len(), missing_text.as_ptr(), missing_text.len())
        },
        install::CASTOR_INSTALL_INVALID
    );
    assert!(!missing.exists());

    // Non-ASCII names delegate without creating anything.
    let non_ascii = base.join("non-ascii.zip");
    std::fs::write(&non_ascii, ffi_stored_zip(&["é.txt"])).unwrap();
    let non_ascii_text = non_ascii.to_string_lossy().into_owned();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                non_ascii_text.as_ptr(), non_ascii_text.len(), missing_text.as_ptr(), missing_text.len())
        },
        install::CASTOR_INSTALL_DELEGATE
    );
    assert!(!missing.exists());

    // Missing archive and null arguments.
    let absent_text = base.join("absent.zip").to_string_lossy().into_owned();
    assert_eq!(
        unsafe {
            install::castor_install_zip_extract(
                absent_text.as_ptr(), absent_text.len(), missing_text.as_ptr(), missing_text.len())
        },
        install::CASTOR_INSTALL_INVALID
    );
    assert_eq!(
        unsafe { install::castor_install_zip_extract(std::ptr::null(), 1, missing_text.as_ptr(), missing_text.len()) },
        CASTOR_INVALID_ARGUMENT
    );
    std::fs::remove_dir_all(&base).unwrap();
}


#[test]
fn phase5_install_b3_flow_handle_lock_status_and_poison() {
    unsafe {
        let mut handle: *mut install::CastorInstallHandle = std::ptr::null_mut();
        assert_eq!(install::castor_install_handle_create(std::ptr::null_mut()), CASTOR_INVALID_ARGUMENT);
        assert_eq!(install::castor_install_handle_create(&mut handle), CASTOR_OK);
        assert!(!handle.is_null());

        let request = b"{}";
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        // The OS lock flag must be 1 (Swift's castor_install_lock held).
        assert_eq!(
            install::castor_install_flow_install(handle, 0, request.as_ptr(), request.len(), &mut blob, &mut length),
            CASTOR_INVALID_STATE
        );
        assert!(blob.is_null() && length == 0);
        // Malformed request is a kernel argument failure, outputs untouched.
        assert_eq!(
            install::castor_install_flow_install(handle, 1, request.as_ptr(), request.len(), &mut blob, &mut length),
            CASTOR_INVALID_ARGUMENT
        );
        assert!(blob.is_null() && length == 0);
        // Null outputs are rejected before anything runs.
        assert_eq!(
            install::castor_install_flow_install(handle, 1, request.as_ptr(), request.len(), std::ptr::null_mut(), &mut length),
            CASTOR_INVALID_ARGUMENT
        );
        // Resume without an active session reports invalid state.
        assert_eq!(
            install::castor_install_flow_resume(handle, 1, 0, &mut blob, &mut length),
            CASTOR_INVALID_STATE
        );
        // A panic poisons the handle; destroy still frees it.
        assert_eq!(castor_test_panic_on_install_flow(handle), CASTOR_INTERNAL_ERROR);
        assert_eq!(
            install::castor_install_flow_install(handle, 1, request.as_ptr(), request.len(), &mut blob, &mut length),
            CASTOR_INTERNAL_ERROR
        );
        assert_eq!(install::castor_install_flow_resume(handle, 0, 0, &mut blob, &mut length), CASTOR_INTERNAL_ERROR);
        install::castor_install_handle_free(handle);

        // A real start reaches the first action as a CACT v1 blob.
        assert_eq!(install::castor_install_handle_create(&mut handle), CASTOR_OK);
        let base = std::env::temp_dir().join(format!("castor-ffi-flow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let root_text = base.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
        let asset = "Castor-v1-windows_x86_64.zip";
        let url = format!("https://github.com/Methurcoder/Castor/releases/download/v1/{asset}");
        let request = format!(
            "{{\"root\":\"{}\",\"platform\":\"windows_x86_64\",\"component\":0,\"repair\":false,\"manifest_version\":\"v1\",\"package\":{{\"asset\":\"{}\",\"sha256\":\"{}\",\"bytes\":100,\"url\":null,\"inventory\":null,\"patch\":null}},\"release\":{{\"tag_name\":\"v1\",\"draft\":false,\"prerelease\":false,\"assets\":[{{\"name\":\"{}\",\"url\":\"{}\",\"size\":100}}]}},\"resolved_url\":\"{}\"}}",
            root_text,
            asset,
            "0".repeat(64),
            asset,
            url,
            url
        )
        .into_bytes();
        assert_eq!(
            install::castor_install_flow_install(handle, 1, request.as_ptr(), request.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        assert!(!blob.is_null() && length > 9);
        let action = std::slice::from_raw_parts(blob, length);
        assert_eq!(&action[0..4], b"CACT");
        assert_eq!(action[8], 9); // Download the full archive
        install::castor_install_result_free(blob, length);
        // Resume with lock flag 0 is refused while the session is active.
        let mut next: *mut u8 = std::ptr::null_mut();
        let mut next_length = 0usize;
        assert_eq!(
            install::castor_install_flow_resume(handle, 0, 0, &mut next, &mut next_length),
            CASTOR_INVALID_STATE
        );
        // Dropping the handle removes the stage created by the flow.
        install::castor_install_handle_free(handle);
        let leftovers: Vec<_> = std::fs::read_dir(&base)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".castor-stage-"))
            .collect();
        assert!(leftovers.is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }
}

#[test]
fn phase5_install_b4_inapp_ffi_blobs_statuses_and_symlinks() {
    let base = std::env::temp_dir().join(format!(
        "castor-ffi-inapp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join("Setup");
    let dir_text = dir.to_string_lossy().into_owned();
    let id = "12345678-1234-1234-1234-1234567890AB";
    let request = format!(
        "{{\"id\":\"{id}\",\"parentPID\":42,\"action\":\"install\",\"component\":\"SeeThrough\",\"createdAt\":800000000}}"
    );
    unsafe {
        assert_eq!(
            install::castor_install_inapp_submit(request.as_ptr(), request.len(), dir_text.as_ptr(), dir_text.len()),
            CASTOR_OK
        );
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        assert_eq!(
            install::castor_install_inapp_take_request(
                dir_text.as_ptr(), dir_text.len(), 800_000_010.0, &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(&bytes[0..4], b"CIRQ");
        assert_eq!(bytes[8], 1);
        let json_len = u32::from_le_bytes(bytes[9..13].try_into().unwrap()) as usize;
        assert_eq!(13 + json_len, length);
        let json = std::str::from_utf8(&bytes[13..]).unwrap();
        assert!(json.contains("\"parentPID\":42"));
        install::castor_install_result_free(blob, length);
        // Replay yields present = 0.
        let mut again: *mut u8 = std::ptr::null_mut();
        let mut again_length = 0usize;
        assert_eq!(
            install::castor_install_inapp_take_request(
                dir_text.as_ptr(), dir_text.len(), 800_000_010.0, &mut again, &mut again_length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(again, again_length);
        assert_eq!(&bytes[0..4], b"CIRQ");
        assert_eq!(bytes[8], 0);
        assert_eq!(again_length, 9);
        install::castor_install_result_free(again, again_length);
        // Status belongs to its request id.
        let status = format!(
            "{{\"id\":\"{id}\",\"phase\":\"finished\",\"received\":5,\"total\":5,\"failure\":\"offline\"}}"
        );
        assert_eq!(
            install::castor_install_inapp_report(status.as_ptr(), status.len(), dir_text.as_ptr(), dir_text.len()),
            CASTOR_OK
        );
        let mut status_blob: *mut u8 = std::ptr::null_mut();
        let mut status_length = 0usize;
        assert_eq!(
            install::castor_install_inapp_status(
                id.as_ptr(), id.len(), dir_text.as_ptr(), dir_text.len(), &mut status_blob, &mut status_length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(status_blob, status_length);
        assert_eq!(&bytes[0..4], b"CIRS");
        assert_eq!(bytes[8], 1);
        install::castor_install_result_free(status_blob, status_length);
        let mut cancelled: u8 = 0;
        assert_eq!(
            install::castor_install_inapp_cancel(id.as_ptr(), id.len(), dir_text.as_ptr(), dir_text.len()),
            CASTOR_OK
        );
        assert_eq!(
            install::castor_install_inapp_is_cancelled(
                id.as_ptr(), id.len(), dir_text.as_ptr(), dir_text.len(), &mut cancelled),
            CASTOR_OK
        );
        assert_eq!(cancelled, 1);
        assert_eq!(
            install::castor_install_inapp_clear_cancel(id.as_ptr(), id.len(), dir_text.as_ptr(), dir_text.len()),
            CASTOR_OK
        );
        assert_eq!(
            install::castor_install_inapp_is_cancelled(
                id.as_ptr(), id.len(), dir_text.as_ptr(), dir_text.len(), &mut cancelled),
            CASTOR_OK
        );
        assert_eq!(cancelled, 0);
        // Malformed records are invalid input (4); outputs stay untouched.
        let broken = b"{}";
        assert_eq!(
            install::castor_install_inapp_submit(broken.as_ptr(), broken.len(), dir_text.as_ptr(), dir_text.len()),
            install::CASTOR_INSTALL_INVALID
        );
        // Symlinked folder is refused with status 7 and writes nothing.
        #[cfg(unix)]
        {
            let real = base.join("Real");
            std::fs::create_dir_all(&real).unwrap();
            let link = base.join("Link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let link_text = link.to_string_lossy().into_owned();
            assert_eq!(
                install::castor_install_inapp_submit(
                    request.as_ptr(), request.len(), link_text.as_ptr(), link_text.len()),
                install::CASTOR_INSTALL_LINK_REFUSED
            );
            assert!(std::fs::read_dir(&real).unwrap().next().is_none());
        }
        // Null outputs/arguments.
        assert_eq!(
            install::castor_install_inapp_take_request(
                dir_text.as_ptr(), dir_text.len(), 0.0, std::ptr::null_mut(), &mut status_length),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            install::castor_install_inapp_status(id.as_ptr(), id.len(), std::ptr::null(), 1, &mut status_blob, &mut status_length),
            CASTOR_INVALID_ARGUMENT
        );
    }
    std::fs::remove_dir_all(&base).unwrap();
}

/// A path as it appears inside a JSON string (Windows separators are escaped).
fn json_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
}

#[test]
fn phase5_install_b5_layout_ffi_links_selection_and_retire() {
    let base = std::env::temp_dir().join(format!(
        "castor-ffi-layout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let root = base.join("Versions");
    let legacy = base.join("Applications");
    let launch = base.join("Launch");
    std::fs::create_dir_all(root.join("Castor-v1-macos_arm64/Castor.app")).unwrap();
    std::fs::create_dir_all(root.join(".CastorInstaller")).unwrap();
    std::fs::create_dir_all(&launch).unwrap();
    let record = "{\"version\":\"v1\",\"platform\":\"macos_arm64\",\"folder\":\"Castor-v1-macos_arm64\",\"files\":{\"Castor.app/Contents/MacOS/Castor\":\"0000000000000000000000000000000000000000000000000000000000000000\"}}";
    std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), record).unwrap();
    let req = format!(
        "{{\"app\":{{\"folder\":\"Castor-v1-macos_arm64\",\"component\":0}},\"root\":\"{}\",\"launch_folder\":\"{}\",\"legacy_roots\":[\"{}\"]}}",
        json_path(&root), json_path(&launch), json_path(&legacy)
    );
    unsafe {
        // The launch entry is a symbolic link only on Unix; Windows uses shortcuts.
        #[cfg(unix)]
        let link = launch.join("Castor.app");
        #[cfg(unix)]
        {
            assert_eq!(
                install::castor_install_layout_link(req.as_ptr(), req.len()),
                CASTOR_OK
            );
            assert_eq!(
                std::fs::read_link(&link).unwrap(),
                root.join("Castor-v1-macos_arm64/Castor.app")
            );
        }
        // selected_root: new root wins.
        let root_text = root.to_string_lossy().into_owned();
        let legacy_text = legacy.to_string_lossy().into_owned();
        let mut use_legacy: u8 = 9;
        assert_eq!(
            install::castor_install_layout_selected_root(
                root_text.as_ptr(), root_text.len(), legacy_text.as_ptr(), legacy_text.len(), &mut use_legacy),
            CASTOR_OK
        );
        assert_eq!(use_legacy, 0);
        // With the new selection removed, a legacy selection with its folder wins.
        std::fs::remove_file(root.join(".CastorInstaller/CurrentInstall.json")).unwrap();
        std::fs::create_dir_all(legacy.join("Castor-v1-macos_arm64/.CastorInstaller")).unwrap();
        std::fs::write(legacy.join("CurrentInstall.json"), record).unwrap();
        assert_eq!(
            install::castor_install_layout_selected_root(
                root_text.as_ptr(), root_text.len(), legacy_text.as_ptr(), legacy_text.len(), &mut use_legacy),
            CASTOR_OK
        );
        assert_eq!(use_legacy, 1);
        // Not selected (no new selection) -> status 8.
        assert_eq!(
            install::castor_install_layout_link(req.as_ptr(), req.len()),
            install::CASTOR_INSTALL_LAYOUT_NOT_SELECTED
        );
        #[cfg(unix)]
        {
            // Remove matching link; non-matching target stays.
            assert_eq!(
                install::castor_install_layout_remove(req.as_ptr(), req.len()),
                CASTOR_OK
            );
            assert!(std::fs::symlink_metadata(&link).is_err());
        }
        std::fs::write(root.join(".CastorInstaller/CurrentInstall.json"), record).unwrap();
        #[cfg(unix)]
        {
            // Occupied by a real file -> status 9 and content untouched.
            std::fs::write(&link, b"keep").unwrap();
            assert_eq!(
                install::castor_install_layout_link(req.as_ptr(), req.len()),
                install::CASTOR_INSTALL_LAYOUT_OCCUPIED
            );
            assert_eq!(std::fs::read(&link).unwrap(), b"keep");
        }
        // Retire flow requires lock held and starts with a Trash action.
        let retire_req = format!(
            "{{\"legacy_root\":\"{}\",\"root\":\"{}\",\"component\":0,\"empty_folders\":[]}}",
            json_path(&legacy), json_path(&root)
        );
        let mut handle: *mut install::CastorInstallHandle = std::ptr::null_mut();
        assert_eq!(install::castor_install_handle_create(&mut handle), CASTOR_OK);
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        assert_eq!(
            install::castor_install_flow_retire(
                handle, 0, retire_req.as_ptr(), retire_req.len(), &mut blob, &mut length),
            CASTOR_INVALID_STATE
        );
        assert_eq!(
            install::castor_install_flow_retire(
                handle, 1, retire_req.as_ptr(), retire_req.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        let action = std::slice::from_raw_parts(blob, length);
        assert_eq!(&action[0..4], b"CACT");
        assert_eq!(action[8], 14); // Trash legacy version folder (or receipt/meta)
        install::castor_install_result_free(blob, length);
        install::castor_install_handle_free(handle);
        // Layout request parsing errors are invalid arguments.
        let broken = b"{}";
        assert_eq!(
            install::castor_install_layout_link(broken.as_ptr(), broken.len()),
            CASTOR_INVALID_ARGUMENT
        );
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn phase5_install_b6_model_files_ffi_validate_and_locate() {
    let base = std::env::temp_dir().join(format!(
        "castor-ffi-models-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let good = base.join("good");
    let bad = base.join("bad");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::create_dir_all(&bad).unwrap();
    let parts = r#"{
      "format": 1, "name": "p", "version": "1",
      "canvasLongSide": 1024, "canvasMultiple": 64,
      "body": {"model":"Body.mlmodelc","onnx":"Body.onnx","input":"i","output":"o","height":256,"width":256,"tags":["head","face"]},
      "head": {"model":"Head.mlmodelc","onnx":"Head.onnx","input":"i","output":"o","height":256,"width":256,"tags":["hair"]},
      "refiner": {"model":"Refiner.mlmodelc","onnx":"Refiner.onnx","input":"i","output":"o","tile":64,"overlap":8,"factor":1.5,"cull":0.1},
      "drawOrder": ["head","face","hair"]
    }"#;
    std::fs::write(good.join("parts.json"), parts).unwrap();
    for name in ["Body.mlmodelc", "Head.mlmodelc", "Refiner.mlmodelc"] {
        std::fs::create_dir_all(good.join(name)).unwrap();
    }
    let depth = r#"{
      "format": 1, "name": "d", "version": "1", "model": "Depth.mlmodelc", "onnx": "Depth.onnx",
      "input": "i", "output": "o", "height": 256, "width": 256,
      "inputTags": ["head","face"], "depthTags": ["face"]
    }"#;
    std::fs::write(good.join("depth.json"), depth).unwrap();
    std::fs::create_dir_all(good.join("Depth.mlmodelc")).unwrap();
    std::fs::write(good.join("feelings.json"), br#"{"feelings":["neutral","happy"],"max_tokens":64}"#).unwrap();
    std::fs::write(bad.join("parts.json"), parts.replace("\"format\": 1", "\"format\": 2")).unwrap();
    std::fs::write(bad.join("feelings.json"), br#"{"feelings":["nope"]}"#).unwrap();
    std::fs::write(bad.join("depth.json"), b"{").unwrap();
    let good_text = good.to_string_lossy().into_owned();
    let bad_text = bad.to_string_lossy().into_owned();
    unsafe {
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        // Validate good parts -> CMDV valid.
        assert_eq!(
            install::castor_install_models_validate(0, good_text.as_ptr(), good_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(&bytes[0..4], b"CMDV");
        assert_eq!(bytes[8], 0);
        install::castor_install_result_free(blob, length);
        // Invalid parts carries the Swift reason text.
        assert_eq!(
            install::castor_install_models_validate(0, bad_text.as_ptr(), bad_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(bytes[8], 1);
        let reason_len = u32::from_le_bytes(bytes[9..13].try_into().unwrap()) as usize;
        assert_eq!(&bytes[13..13 + reason_len], b"format 2");
        install::castor_install_result_free(blob, length);
        // Malformed depth JSON delegates.
        assert_eq!(
            install::castor_install_models_validate(1, bad_text.as_ptr(), bad_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(bytes[8], 2);
        install::castor_install_result_free(blob, length);
        // Good depth and feelings validate.
        assert_eq!(
            install::castor_install_models_validate(1, good_text.as_ptr(), good_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        assert_eq!(std::slice::from_raw_parts(blob, length)[8], 0);
        install::castor_install_result_free(blob, length);
        assert_eq!(
            install::castor_install_models_validate(2, good_text.as_ptr(), good_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        assert_eq!(std::slice::from_raw_parts(blob, length)[8], 0);
        install::castor_install_result_free(blob, length);
        assert_eq!(
            install::castor_install_models_validate(2, bad_text.as_ptr(), bad_text.len(), &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(bytes[8], 1);
        install::castor_install_result_free(blob, length);
        // Locate skips the invalid first candidate, then finds good.
        let candidates = format!("[\"{}\",\"{}\"]", json_path(&bad), json_path(&good));
        assert_eq!(
            install::castor_install_models_locate(0, candidates.as_ptr(), candidates.len(), 0, &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(&bytes[0..4], b"CMLC");
        assert_eq!(bytes[8], 1);
        assert_eq!(u32::from_le_bytes(bytes[9..13].try_into().unwrap()), 1);
        install::castor_install_result_free(blob, length);
        // ONNX runtime has no model files in good -> none.
        assert_eq!(
            install::castor_install_models_locate(0, candidates.as_ptr(), candidates.len(), 1, &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(bytes[8], 0);
        install::castor_install_result_free(blob, length);
        // Feelings locate skips invalid feelings.
        assert_eq!(
            install::castor_install_models_locate(2, candidates.as_ptr(), candidates.len(), 0, &mut blob, &mut length),
            CASTOR_OK
        );
        let bytes = std::slice::from_raw_parts(blob, length);
        assert_eq!(bytes[8], 1);
        assert_eq!(u32::from_le_bytes(bytes[9..13].try_into().unwrap()), 1);
        install::castor_install_result_free(blob, length);
        // Bad kind / candidates / null outputs are invalid arguments.
        assert_eq!(
            install::castor_install_models_validate(9, good_text.as_ptr(), good_text.len(), &mut blob, &mut length),
            CASTOR_INVALID_ARGUMENT
        );
        let broken = b"{}";
        assert_eq!(
            install::castor_install_models_locate(0, broken.as_ptr(), broken.len(), 0, &mut blob, &mut length),
            CASTOR_INVALID_ARGUMENT
        );
        assert_eq!(
            install::castor_install_models_validate(0, good_text.as_ptr(), good_text.len(), std::ptr::null_mut(), &mut length),
            CASTOR_INVALID_ARGUMENT
        );
    }
    std::fs::remove_dir_all(&base).unwrap();
}

// ------------------------------------------------- phase 5 C HTTP ABI ---

fn net_pack_headers(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut packed = Vec::new();
    packed.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
    for (name, value) in pairs {
        packed.extend_from_slice(&(name.len() as u32).to_le_bytes());
        packed.extend_from_slice(name.as_bytes());
        packed.extend_from_slice(&(value.len() as u32).to_le_bytes());
        packed.extend_from_slice(value.as_bytes());
    }
    packed
}

fn net_read_request(socket: &mut std::net::TcpStream) -> Vec<u8> {
    use std::io::Read;
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut seen = Vec::new();
    let mut buffer = [0u8; 4096];
    while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
        match socket.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => seen.extend_from_slice(&buffer[..read]),
        }
    }
    let header_end = seen
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
        .unwrap_or(seen.len());
    let headers = String::from_utf8_lossy(&seen[..header_end]).to_ascii_lowercase();
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    while seen.len() < header_end + length {
        match socket.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => seen.extend_from_slice(&buffer[..read]),
        }
    }
    seen
}

#[test]
fn net_ffi_request_returns_response_blob_and_single_clean_request() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = net_read_request(&mut socket);
        let body = "{\"ok\":true}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            body.len(), body
        );
        socket.write_all(response.as_bytes()).unwrap();
        request
    });
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    assert!(!cancel.is_null());
    let host = b"127.0.0.1";
    let method = b"POST";
    let path = b"/api/chat";
    let headers = net_pack_headers(&[("Content-Type", "application/json")]);
    let body = b"{\"model\":\"m\"}";
    let mut sent: u8 = 9;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let status = unsafe {
        conversation_net::castor_conversation_http_request(
            cancel, host.as_ptr(), host.len(), port, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            headers.as_ptr(), headers.len(), body.as_ptr(), body.len(),
            5000, 65536, &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(sent, 1);
    assert!(!blob.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CHTR");
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 200);
    assert_eq!(u64::from_le_bytes(bytes[12..20].try_into().unwrap()), 11);
    assert_eq!(&bytes[20..], b"{\"ok\":true}");
    unsafe { conversation::castor_conversation_result_free(blob, length) };
    let request = String::from_utf8_lossy(&server.join().unwrap()).to_string();
    let lower = request.to_ascii_lowercase();
    assert!(request.starts_with("POST /api/chat HTTP/1.1\r\n"));
    assert!(lower.contains("host: 127.0.0.1:"));
    assert!(lower.contains("connection: close\r\n"));
    assert!(lower.contains("content-type: application/json\r\n"));
    assert!(lower.contains("content-length: 13\r\n"));
    assert!(!lower.contains("accept-encoding"));
    assert!(!lower.contains("cookie"));
    assert!(!lower.contains("authorization"));
    assert!(request.ends_with("{\"model\":\"m\"}"));
    // The listener accepted exactly one connection; a second connect would
    // fail after the server thread dropped it (the request had Connection:
    // close), so this also checks one request per call.
    unsafe { conversation_net::castor_conversation_net_cancel_free(cancel) };
}

#[test]
fn net_ffi_rejects_non_loopback_and_unsupported_shapes_before_sending() {
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let host = b"127.0.0.1";
    let method = b"GET";
    let path = b"/";
    let empty = net_pack_headers(&[]);
    let mut sent: u8 = 9;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    for bad in [
        &b"localhost.evil.com"[..],
        &b"127.0.0.1@evil.com"[..],
        &b"[::ffff:127.0.0.1]"[..],
        &b"127.0.0.2"[..],
        &b"example.com"[..],
    ] {
        let status = unsafe {
            conversation_net::castor_conversation_http_request(
                cancel, bad.as_ptr(), bad.len(), 9, 0,
                method.as_ptr(), method.len(), path.as_ptr(), path.len(),
                empty.as_ptr(), empty.len(), std::ptr::null(), 0,
                1000, 1024, &mut sent, &mut blob, &mut length,
            )
        };
        assert_eq!(status, 1, "{}", String::from_utf8_lossy(bad));
        assert_eq!(sent, 0);
    }
    // https is not handled in Rust: UNSUPPORTED, never sent.
    sent = 9;
    let status = unsafe {
        conversation_net::castor_conversation_http_request(
            cancel, host.as_ptr(), host.len(), 9, 1,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            empty.as_ptr(), empty.len(), std::ptr::null(), 0,
            1000, 1024, &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, conversation_net::CASTOR_CONVERSATION_NET_UNSUPPORTED);
    assert_eq!(sent, 0);
    // Over-limit request body before sending: LIMIT with sent = 0.
    sent = 9;
    let dummy = [0u8; 1];
    let status = unsafe {
        conversation_net::castor_conversation_http_request(
            cancel, host.as_ptr(), host.len(), 9, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            empty.as_ptr(), empty.len(), dummy.as_ptr(), 64 * 1024 * 1024 + 1,
            1000, 1024, &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, conversation_net::CASTOR_CONVERSATION_LIMIT);
    assert_eq!(sent, 0);
    assert!(blob.is_null());
    assert_eq!(length, 0);
    unsafe { conversation_net::castor_conversation_net_cancel_free(cancel) };
}

#[test]
fn net_ffi_maps_cannot_connect_timeout_parse_lost_and_limit() {
    // Cannot connect: bind an ephemeral port and close it again.
    let closed_port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let host = b"127.0.0.1";
    let method = b"GET";
    let path = b"/";
    let empty = net_pack_headers(&[]);
    let mut sent: u8 = 0;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let status = unsafe {
        conversation_net::castor_conversation_http_request(
            cancel, host.as_ptr(), host.len(), closed_port, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            empty.as_ptr(), empty.len(), std::ptr::null(), 0,
            // Windows retries a refused loopback port for about two seconds.
            5000, 1024, &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, conversation_net::CASTOR_CONVERSATION_NET_CANNOT_CONNECT);
    assert_eq!(sent, 0);

    // Each server case: malformed response, short Content-Length, timeout,
    // body limit after send.
    let cases: Vec<(&str, Box<dyn Fn(std::net::TcpStream) + Send>, u32, usize, i32)> = vec![
        (
            "parse",
            Box::new(|mut socket| {
                use std::io::Write;
                let _ = net_read_request(&mut socket);
                let _ = socket.write_all(b"not http at all\r\n\r\n");
            }),
            1000,
            1024,
            conversation_net::CASTOR_CONVERSATION_NET_CANNOT_PARSE,
        ),
        (
            "short",
            Box::new(|mut socket| {
                use std::io::Write;
                let _ = net_read_request(&mut socket);
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort");
            }),
            1000,
            1024,
            conversation_net::CASTOR_CONVERSATION_NET_CONNECTION_LOST,
        ),
        (
            "timeout",
            Box::new(|mut socket| {
                let _ = net_read_request(&mut socket);
                std::thread::sleep(std::time::Duration::from_millis(400));
            }),
            80,
            1024,
            conversation_net::CASTOR_CONVERSATION_NET_TIMED_OUT,
        ),
        (
            "limit",
            Box::new(|mut socket| {
                use std::io::Write;
                let _ = net_read_request(&mut socket);
                let body = vec![b'x'; 64];
                let mut response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                response.extend_from_slice(&body);
                let _ = socket.write_all(&response);
            }),
            1000,
            8,
            conversation_net::CASTOR_CONVERSATION_LIMIT,
        ),
    ];
    for (name, respond, timeout_ms, max_body, expected) in cases {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            respond(socket);
        });
        sent = 0;
        length = 0;
        let started = std::time::Instant::now();
        let status = unsafe {
            conversation_net::castor_conversation_http_request(
                cancel, host.as_ptr(), host.len(), port, 0,
                method.as_ptr(), method.len(), path.as_ptr(), path.len(),
                empty.as_ptr(), empty.len(), std::ptr::null(), 0,
                timeout_ms, max_body, &mut sent, &mut blob, &mut length,
            )
        };
        assert_eq!(status, expected, "{name}");
        if name != "timeout" || sent == 1 {
            // The request bytes were written before every one of these errors.
            assert_eq!(sent, 1, "{name}");
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{name}");
        server.join().unwrap();
    }
    unsafe { conversation_net::castor_conversation_net_cancel_free(cancel) };
}

#[test]
fn net_ffi_cancellation_returns_within_one_second_and_marks_sent() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = net_read_request(&mut socket);
        // Wait until the client closes after cancellation.
        use std::io::Read;
        let mut buffer = [0u8; 16];
        let closed = matches!(socket.read(&mut buffer), Ok(0) | Err(_));
        (request, closed)
    });
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let trigger_cancel = unsafe { (*cancel).token() };
    let trigger = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        trigger_cancel.cancel();
    });
    let host = b"127.0.0.1";
    let method = b"POST";
    let path = b"/v1/chat/completions";
    let headers = net_pack_headers(&[("Content-Type", "application/json")]);
    let body = b"{\"wait\":true}";
    let mut sent: u8 = 0;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let started = std::time::Instant::now();
    let status = unsafe {
        conversation_net::castor_conversation_http_request(
            cancel, host.as_ptr(), host.len(), port, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            headers.as_ptr(), headers.len(), body.as_ptr(), body.len(),
            10000, 1024, &mut sent, &mut blob, &mut length,
        )
    };
    let elapsed = started.elapsed();
    assert_eq!(status, conversation_net::CASTOR_CONVERSATION_NET_CANCELLED);
    assert_eq!(sent, 1);
    assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");
    assert!(blob.is_null());
    trigger.join().unwrap();
    let (request, closed) = server.join().unwrap();
    assert!(String::from_utf8_lossy(&request).starts_with("POST /v1/chat/completions "));
    assert!(closed, "cancelled request must close the connection");
    unsafe { conversation_net::castor_conversation_net_cancel_free(cancel) };
}

#[test]
fn net_ffi_stream_delivers_lines_and_eof() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = net_read_request(&mut socket);
        let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
        for chunk in [
            &b"da"[..],
            &b"ta: \xe3\x81\x82\n"[..],
            &b"\n"[..],
            &b"data: second\r\n"[..],
        ] {
            raw.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
            raw.extend_from_slice(chunk);
            raw.extend_from_slice(b"\r\n");
        }
        raw.extend_from_slice(b"0\r\n\r\n");
        // Send one byte at a time to exercise line assembly.
        for byte in raw {
            if socket.write_all(&[byte]).is_err() {
                break;
            }
        }
    });
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let host = b"127.0.0.1";
    let method = b"GET";
    let path = b"/stream";
    let empty = net_pack_headers(&[]);
    let mut sent: u8 = 0;
    let mut http_status: u16 = 0;
    let mut stream: *mut conversation_net::CastorConversationHttpStream = std::ptr::null_mut();
    let status = unsafe {
        conversation_net::castor_conversation_http_stream_open(
            cancel, host.as_ptr(), host.len(), port, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            empty.as_ptr(), empty.len(), std::ptr::null(), 0,
            5000, 65536, &mut sent, &mut http_status, &mut stream,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(sent, 1);
    assert_eq!(http_status, 200);
    assert!(!stream.is_null());
    let mut lines = Vec::new();
    loop {
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = unsafe {
            conversation_net::castor_conversation_http_stream_next(stream, &mut blob, &mut length)
        };
        if status == conversation_net::CASTOR_CONVERSATION_NET_EOF {
            break;
        }
        assert_eq!(status, 0);
        let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
        assert_eq!(&bytes[0..4], b"CHLN");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
        lines.push(String::from_utf8(bytes[8..].to_vec()).unwrap());
        unsafe { conversation::castor_conversation_result_free(blob, length) };
    }
    assert_eq!(lines, vec!["data: あ", "", "data: second"]);
    unsafe {
        conversation_net::castor_conversation_http_stream_free(stream);
        conversation_net::castor_conversation_net_cancel_free(cancel);
    }
    server.join().unwrap();
}

#[test]
fn net_ffi_stream_cancel_returns_within_one_second() {
    use std::io::Write;
    // First: cancel while waiting for the response head (open blocks).
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = net_read_request(&mut socket);
        std::thread::sleep(std::time::Duration::from_millis(400));
    });
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let token = unsafe { (*cancel).token() };
    let trigger = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        token.cancel();
    });
    let host = b"127.0.0.1";
    let method = b"POST";
    let path = b"/wait";
    let headers = net_pack_headers(&[("Content-Type", "application/json")]);
    let body = b"{}";
    let mut sent: u8 = 0;
    let mut http_status: u16 = 0;
    let mut stream: *mut conversation_net::CastorConversationHttpStream = std::ptr::null_mut();
    let started = std::time::Instant::now();
    let status = unsafe {
        conversation_net::castor_conversation_http_stream_open(
            cancel, host.as_ptr(), host.len(), port, 0,
            method.as_ptr(), method.len(), path.as_ptr(), path.len(),
            headers.as_ptr(), headers.len(), body.as_ptr(), body.len(),
            10000, 65536, &mut sent, &mut http_status, &mut stream,
        )
    };
    assert_eq!(status, conversation_net::CASTOR_CONVERSATION_NET_CANCELLED);
    assert_eq!(sent, 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert!(stream.is_null());
    trigger.join().unwrap();
    server.join().unwrap();
    unsafe { conversation_net::castor_conversation_net_cancel_free(cancel) };

    // Second: cancel while waiting for a body line after the head arrived.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = net_read_request(&mut socket);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nline\n\r\n");
        // Leave the stream open without the next chunk.
        std::thread::sleep(std::time::Duration::from_millis(400));
    });
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let mut sent = 0u8;
    let mut http_status = 0u16;
    let mut stream: *mut conversation_net::CastorConversationHttpStream = std::ptr::null_mut();
    let status = unsafe {
        conversation_net::castor_conversation_http_stream_open(
            cancel, host.as_ptr(), host.len(), port, 0,
            method.as_ptr(), method.len(), b"/".as_ptr(), 1,
            headers.as_ptr(), headers.len(), body.as_ptr(), body.len(),
            10000, 65536, &mut sent, &mut http_status, &mut stream,
        )
    };
    assert_eq!(status, 0);
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { conversation_net::castor_conversation_http_stream_next(stream, &mut blob, &mut length) },
        0
    );
    assert_eq!(unsafe { std::slice::from_raw_parts(blob, length) }[8..], *b"line");
    unsafe { conversation::castor_conversation_result_free(blob, length) };
    let token = unsafe { (*cancel).token() };
    let trigger = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        token.cancel();
    });
    let started = std::time::Instant::now();
    let status = unsafe {
        conversation_net::castor_conversation_http_stream_next(stream, &mut blob, &mut length)
    };
    assert_eq!(
        status,
        conversation_net::CASTOR_CONVERSATION_NET_CANCELLED,
        "elapsed {:?}",
        started.elapsed()
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    trigger.join().unwrap();
    unsafe {
        conversation_net::castor_conversation_http_stream_free(stream);
        conversation_net::castor_conversation_net_cancel_free(cancel);
    }
    server.join().unwrap();
}

// ------------------------------------------- phase 5 C-3 claudeBridge ---

fn ffi_u32(bytes: &[u8], offset: &mut usize) -> u32 {
    let value = u32::from_le_bytes(bytes[*offset..*offset + 4].try_into().unwrap());
    *offset += 4;
    value
}

fn ffi_u64(bytes: &[u8], offset: &mut usize) -> u64 {
    let value = u64::from_le_bytes(bytes[*offset..*offset + 8].try_into().unwrap());
    *offset += 8;
    value
}

fn ffi_text(bytes: &[u8], offset: &mut usize) -> String {
    let length = ffi_u32(bytes, offset) as usize;
    let text = String::from_utf8(bytes[*offset..*offset + length].to_vec()).unwrap();
    *offset += length;
    text
}

#[test]
fn claude_ffi_rejects_non_loopback_before_connecting_and_mismatched_approval_is_noop() {
    let handle = unsafe { conversation_claude::castor_conversation_claude_create() };
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    assert!(!handle.is_null());
    assert!(!cancel.is_null());
    let turn = b"turn-1";
    let base = b"http://127.0.0.1:9";
    let prompt = b"hello";
    let workspace = b"/tmp";
    let personality = b"p";
    for bad in [&b"localhost.evil.com"[..], &b"127.0.0.1.evil.com"[..], &b"[::ffff:127.0.0.1]"[..], &b"127.0.0.2"[..]] {
        let mut sent: u8 = 7;
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 9usize;
        let status = unsafe {
            conversation_claude::castor_conversation_claude_turn_open(
                handle, cancel,
                bad.as_ptr(), bad.len(), 9,
                base.as_ptr(), base.len(),
                turn.as_ptr(), turn.len(),
                prompt.as_ptr(), prompt.len(),
                workspace.as_ptr(), workspace.len(),
                personality.as_ptr(), personality.len(),
                &mut sent, &mut blob, &mut length,
            )
        };
        assert_eq!(status, 1, "{}", String::from_utf8_lossy(bad));
        assert_eq!(sent, 0);
        assert!(blob.is_null());
        assert_eq!(length, 9);
    }
    // No pending approval: a resolve call is a noOp blob and sends nothing.
    let mut sent: u8 = 7;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let status = unsafe {
        conversation_claude::castor_conversation_claude_resolve_approval(
            handle, cancel,
            b"a1".as_ptr(), 2, turn.as_ptr(), turn.len(), 1,
            &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(sent, 0);
    assert!(!blob.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CLAP");
    let mut offset = 4;
    assert_eq!(ffi_u32(bytes, &mut offset), 1);
    assert_eq!(ffi_u32(bytes, &mut offset), 0); // noOp
    assert_eq!(ffi_u32(bytes, &mut offset), 0); // no actions
    assert_eq!(offset, bytes.len());
    unsafe { conversation::castor_conversation_result_free(blob, length) };
    let mut cleared: u8 = 7;
    assert_eq!(
        unsafe { conversation_claude::castor_conversation_claude_disconnect(handle, &mut cleared) },
        0
    );
    assert_eq!(cleared, 0);
    assert_eq!(
        unsafe {
            conversation_claude::castor_conversation_claude_note_resolved(
                handle, b"a1".as_ptr(), 2, turn.as_ptr(), turn.len(),
            )
        },
        0
    );
    unsafe {
        conversation_claude::castor_conversation_claude_free(handle);
        conversation_net::castor_conversation_net_cancel_free(cancel);
    }
}

#[test]
fn claude_ffi_turn_open_and_next_return_blobs_for_local_fake_server() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for index in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = net_read_request(&mut socket);
            if index == 0 {
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            } else {
                let body = "{\"type\":\"status\",\"message\":\"working\"}\n{\"type\":\"result\",\"text\":\"done\"}\n";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                    body.len(), body
                );
                let _ = socket.write_all(response.as_bytes());
            }
        }
    });
    let handle = unsafe { conversation_claude::castor_conversation_claude_create() };
    let cancel = unsafe { conversation_net::castor_conversation_net_cancel_create() };
    let host = b"127.0.0.1";
    let base = format!("http://127.0.0.1:{port}");
    let turn = b"turn-ffi";
    let prompt = b"hello";
    let workspace = b"/tmp";
    let personality = b"p";
    let mut sent: u8 = 0;
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let status = unsafe {
        conversation_claude::castor_conversation_claude_turn_open(
            handle, cancel,
            host.as_ptr(), host.len(), port,
            base.as_ptr(), base.len(),
            turn.as_ptr(), turn.len(),
            prompt.as_ptr(), prompt.len(),
            workspace.as_ptr(), workspace.len(),
            personality.as_ptr(), personality.len(),
            &mut sent, &mut blob, &mut length,
        )
    };
    assert_eq!(status, 0);
    assert_eq!(sent, 1);
    assert!(!blob.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CLTO");
    let mut offset = 4;
    assert_eq!(ffi_u32(bytes, &mut offset), 1);
    assert_eq!(ffi_u32(bytes, &mut offset), 0); // streamReady
    let generation = ffi_u64(bytes, &mut offset);
    assert_eq!(ffi_u32(bytes, &mut offset), 1); // one action
    assert_eq!(bytes[offset], 0); // status
    offset += 1;
    assert_eq!(ffi_text(bytes, &mut offset), "Connecting to Claude Code bridge...");
    assert_eq!(offset, bytes.len());
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    let mut saw_status = false;
    let mut final_text = None;
    for _ in 0..4 {
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 0usize;
        let status = unsafe {
            conversation_claude::castor_conversation_claude_turn_next(
                handle, generation, cancel, &mut blob, &mut length,
            )
        };
        assert_eq!(status, 0);
        let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
        assert_eq!(&bytes[0..4], b"CLNX");
        let mut offset = 4;
        assert_eq!(ffi_u32(bytes, &mut offset), 1);
        let outcome = ffi_u32(bytes, &mut offset);
        match outcome {
            0 => {
                let count = ffi_u32(bytes, &mut offset);
                assert_eq!(count, 1);
                let tag = bytes[offset];
                assert!(tag == 0 || tag == 1);
                offset += 1;
                let text = ffi_text(bytes, &mut offset);
                if tag == 0 && text == "working" { saw_status = true; }
            }
            1 => {
                final_text = Some(ffi_text(bytes, &mut offset));
                assert_eq!(ffi_u32(bytes, &mut offset), 0);
                assert_eq!(offset, bytes.len());
                unsafe { conversation::castor_conversation_result_free(blob, length) };
                break;
            }
            other => panic!("unexpected outcome {other}"),
        }
        unsafe { conversation::castor_conversation_result_free(blob, length) };
    }
    assert!(saw_status);
    assert_eq!(final_text.as_deref(), Some("done"));
    unsafe {
        conversation_claude::castor_conversation_claude_free(handle);
        conversation_net::castor_conversation_net_cancel_free(cancel);
    }
    server.join().unwrap();
}

// -------------------------------------------- phase 5 C-4 codexServer ---

#[test]
fn codex_ffi_state_helpers_and_non_loopback_connect_rejection() {
    let handle = unsafe { conversation_codex::castor_conversation_codex_create() };
    assert!(!handle.is_null());
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_next_request_id(handle) }, 1);
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_next_request_id(handle) }, 2);
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_next_request_id(handle) }, 3);
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_begin_turn(handle, 0) }, 1);
    let mut armed: u8 = 0;
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_arm_turn(handle, 1, &mut armed) }, 0);
    assert_eq!(armed, 1);
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { conversation_codex::castor_conversation_codex_fail_turn_start(handle, 1, &mut blob, &mut length) },
        0
    );
    assert!(!blob.is_null());
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    assert_eq!(&bytes[0..4], b"CDXF");
    let mut offset = 4;
    assert_eq!(ffi_u32(bytes, &mut offset), 1);
    assert_eq!(ffi_u32(bytes, &mut offset), 1);
    assert_eq!(offset, bytes.len());
    unsafe { conversation::castor_conversation_result_free(blob, length) };
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    assert_eq!(
        unsafe { conversation_codex::castor_conversation_codex_fail_turn_start(handle, 1, &mut blob, &mut length) },
        0
    );
    let bytes = unsafe { std::slice::from_raw_parts(blob, length) };
    let mut offset = 4;
    assert_eq!(ffi_u32(bytes, &mut offset), 1);
    assert_eq!(ffi_u32(bytes, &mut offset), 0);
    unsafe { conversation::castor_conversation_result_free(blob, length) };

    // Non-loopback hosts are rejected before any connection attempt.
    for bad in [&b"localhost.evil.com"[..], &b"127.0.0.1@evil.com"[..], &b"[::ffff:127.0.0.1]"[..], &b"example.com"[..]] {
        let mut sent: u8 = 7;
        let mut blob: *mut u8 = std::ptr::null_mut();
        let mut length = 9usize;
        let status = unsafe {
            conversation_codex::castor_conversation_codex_connect(
                handle, bad.as_ptr(), bad.len(), 9,
                b"/".as_ptr(), 1, b"ws://x".as_ptr(), 7,
                &mut sent, &mut blob, &mut length,
            )
        };
        assert_eq!(status, 1, "{}", String::from_utf8_lossy(bad));
        assert_eq!(sent, 0);
        assert!(blob.is_null());
        assert_eq!(length, 9);
    }

    // No generated image yet: OK with a null blob and zero length.
    let mut blob: *mut u8 = std::ptr::null_mut();
    let mut length = 5usize;
    assert_eq!(
        unsafe { conversation_codex::castor_conversation_codex_generated_image(handle, &mut blob, &mut length) },
        0
    );
    assert!(blob.is_null());
    assert_eq!(length, 0);

    // Close after arming the second turn reports the armed turn once.
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_begin_turn(handle, 1) }, 2);
    assert_eq!(unsafe { conversation_codex::castor_conversation_codex_arm_turn(handle, 2, &mut armed) }, 0);
    assert_eq!(armed, 1);
    let mut closed_armed: u8 = 0;
    assert_eq!(
        unsafe { conversation_codex::castor_conversation_codex_close(handle, &mut closed_armed) },
        0
    );
    assert_eq!(closed_armed, 1);
    assert_eq!(
        unsafe { conversation_codex::castor_conversation_codex_close(handle, &mut closed_armed) },
        0
    );
    assert_eq!(closed_armed, 0);
    unsafe {
        conversation_codex::castor_conversation_codex_cancel(handle);
        conversation_codex::castor_conversation_codex_free(handle);
    }
}
