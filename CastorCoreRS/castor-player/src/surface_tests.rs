//! Unit tests for the Rust surface primitives (`surfaceGrip`,
//! `surfacePatch`, `surfaceMotion`, `ClothGrip.grab`).

use std::collections::HashMap;

use crate::cloth_grip;
use crate::math::{Rect, V2};
use crate::rig::{ClothPinch, Op, PartKind};
use crate::surface::{self, Grip, Pose, Response};
use crate::surface_motion::{self, Interaction, PoseChange, POSTURE_SLOT_COUNT};
use crate::surface_patch::{self, Patch, Projection};
use crate::surface_rig::{SurfaceMesh, SurfaceParameter, SurfacePart, SurfaceRig, V3Slice};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

fn grid_mesh(rect: Rect, columns: usize, rows: usize) -> SurfaceMesh {
    let mut vertices = Vec::new();
    let mut uvs = Vec::new();
    for row in 0..=rows {
        let v = row as f32 / rows as f32;
        for column in 0..=columns {
            let u = column as f32 / columns as f32;
            vertices.push([
                rect.min_x() as f32 + u * rect.width() as f32,
                rect.min_y() as f32 + v * rect.height() as f32,
            ]);
            uvs.push([u, v]);
        }
    }
    let mut indices = Vec::new();
    let stride = columns + 1;
    for row in 0..rows {
        for column in 0..columns {
            let top_left = (row * stride + column) as u32;
            let top_right = top_left + 1;
            let bottom_left = top_left + stride as u32;
            let bottom_right = bottom_left + 1;
            indices.extend_from_slice(&[top_left, bottom_left, top_right, top_right, bottom_left, bottom_right]);
        }
    }
    let depths = vec![0.0; vertices.len()];
    SurfaceMesh { vertices, depths, uvs, indices }
}

fn parameter_rig() -> SurfaceRig {
    let body_rect = rect(0.0, 0.0, 200.0, 300.0);
    let head_rect = rect(50.0, 10.0, 100.0, 80.0);
    let eye_rect = rect(70.0, 35.0, 20.0, 14.0);
    let body = SurfacePart {
        id: "body".into(),
        kind: PartKind::Body,
        rect: body_rect,
        z_order: 0,
        opacity: 1.0,
        mesh: grid_mesh(body_rect, 4, 6),
        ops: vec![],
    };
    let head = SurfacePart {
        id: "head".into(),
        kind: PartKind::Head,
        rect: head_rect,
        z_order: 5,
        opacity: 1.0,
        mesh: grid_mesh(head_rect, 4, 4),
        ops: vec![],
    };
    let eye = SurfacePart {
        id: "eyeLeft".into(),
        kind: PartKind::EyeLeft,
        rect: eye_rect,
        z_order: 6,
        opacity: 1.0,
        mesh: grid_mesh(eye_rect, 2, 2),
        ops: vec![Op::Scale { parameter: 0, pivot: [0.5, 0.5], gain_x: 0.0, gain_y: 1.0 }],
    };
    let tired = SurfacePart {
        id: "hemParts".into(),
        kind: PartKind::Accessory,
        rect: rect(20.0, 220.0, 160.0, 70.0),
        z_order: 2,
        opacity: 1.0,
        mesh: grid_mesh(rect(20.0, 220.0, 160.0, 70.0), 4, 3),
        ops: vec![],
    };
    SurfaceRig {
        image_width: 200,
        image_height: 300,
        parameters: vec![SurfaceParameter { id: "eyeLeftOpen".into() }],
        parts: vec![body, head, eye, tired],
    }
}

fn flat_vertices(rig: &SurfaceRig) -> HashMap<String, Vec<f32>> {
    let mut map = HashMap::new();
    for part in &rig.parts {
        let mut values = Vec::new();
        for (index, v) in part.mesh.vertices.iter().enumerate() {
            values.push(v[0]);
            values.push(v[1]);
            let depth = part.mesh.depths.get(index).copied().unwrap_or(0.0);
            values.push(if part.kind == PartKind::Body { depth } else { 12.0 });
        }
        map.insert(part.id.clone(), values);
    }
    map
}

fn hit_with<'a>(
    rig: &SurfaceRig,
    flat: &'a HashMap<String, Vec<f32>>,
    parameters: &[Option<f32>],
    pose: Option<&Pose>,
    point: V2,
    alpha: impl FnMut(&str, V2) -> f32,
) -> Option<Grip> {
    let mut lookup = |id: &str| -> Option<V3Slice<'a>> {
        let values = flat.get(id)?;
        V3Slice::new(values.as_slice())
    };
    surface::hit(rig, &mut lookup, parameters, pose, point, alpha).expect("no allocation failure")
}

#[test]
fn surface_rig_blob_rejects_bad_headers_and_round_trips_empty_rig() {
    assert!(SurfaceRig::from_blob(b"CSUR").is_err());
    assert!(SurfaceRig::from_blob(b"XXXX\x01\0\0\0").is_err());
    let mut blob = Vec::new();
    blob.extend_from_slice(b"CSUR");
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&0i64.to_le_bytes());
    blob.extend_from_slice(&0i64.to_le_bytes());
    blob.extend_from_slice(&0u32.to_le_bytes());
    blob.extend_from_slice(&0u32.to_le_bytes());
    let rig = SurfaceRig::from_blob(&blob).expect("valid empty rig");
    assert_eq!(rig.image_width, 0);
    assert!(rig.parts.is_empty());
    blob.push(0);
    assert!(SurfaceRig::from_blob(&blob).is_err());
    let mut wrong_version = blob.clone();
    wrong_version.truncate(blob.len() - 1);
    wrong_version[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert!(SurfaceRig::from_blob(&wrong_version).is_err());
}

#[test]
fn hit_classifies_body_head_eye_and_rejects_empty_pixels() {
    let rig = parameter_rig();
    let flat = flat_vertices(&rig);
    let body = hit_with(&rig, &flat, &[Some(1.0)], None, [185.0, 250.0], |_, _| 1.0).expect("body hit");
    assert_eq!(body.part_id, "body");
    assert_eq!(body.response, Response::Fabric);
    assert!(!body.separated);
    assert_eq!(body.triangle.iter().all(|&i| i >= 0), true);
    let head = hit_with(&rig, &flat, &[Some(1.0)], None, [100.0, 50.0], |_, _| 1.0).expect("head hit");
    assert_eq!(head.part_id, "head");
    assert_eq!(head.response, Response::Head);
    let eye = hit_with(&rig, &flat, &[Some(1.0)], None, [80.0, 42.0], |_, _| 1.0).expect("eye hit");
    assert_eq!(eye.part_id, "eyeLeft");
    assert_eq!(eye.response, Response::Head);
    assert!(hit_with(&rig, &flat, &[Some(1.0)], None, [80.0, 42.0], |_, _| 0.0).is_none());
    assert!(hit_with(&rig, &flat, &[Some(1.0)], None, [f32::NAN, 42.0], |_, _| 1.0).is_none());
    assert!(hit_with(&rig, &flat, &[Some(1.0)], None, [300.0, 10.0], |_, _| 1.0).is_none());
}

#[test]
fn hit_blink_fade_skips_an_almost_closed_low_alpha_eye() {
    let rig = parameter_rig();
    let flat = flat_vertices(&rig);
    let open = hit_with(&rig, &flat, &[Some(1.0)], None, [80.0, 42.0], |_, _| 0.06).expect("open eye");
    assert_eq!(open.part_id, "eyeLeft");
    let closed = hit_with(&rig, &flat, &[Some(0.0)], None, [80.0, 42.0], |_, _| 0.06).expect("head behind");
    assert_ne!(closed.part_id, "eyeLeft", "0.06 * 0.4 <= 0.03");
    let absent = hit_with(&rig, &flat, &[None], None, [80.0, 42.0], |_, _| 0.06).expect("absent = open");
    assert_eq!(absent.part_id, "eyeLeft");
    let nan = hit_with(&rig, &flat, &[Some(f32::NAN)], None, [80.0, 42.0], |_, _| 0.06).expect("nan = open");
    assert_eq!(nan.part_id, "eyeLeft");
}

fn fabric_pose(rig: &SurfaceRig, flat: &HashMap<String, Vec<f32>>) -> (Pose, Patch<'static>) {
    // Leak a small owned pose for convenience inside tests.
    let grip = hit_with(rig, flat, &[Some(1.0)], None, [185.0, 250.0], |_, _| 1.0).expect("body hit");
    let pose = Box::leak(Box::new(Pose {
        grip,
        translation: [0.25, -0.12],
        depth: 0.18,
        drape: [0.04, 0.09],
    }));
    let projection = Projection::from_rig_dimensions(rig.image_width, rig.image_height);
    let patch = Patch { center: [170.0, 240.0], radius: 42.0, pose, projection };
    (pose.clone(), patch)
}

#[test]
fn patch_motion_height_and_deform_refine_like_the_swift_algorithm() {
    let rig = parameter_rig();
    let flat = flat_vertices(&rig);
    let (pose, patch) = fabric_pose(&rig, &flat);
    assert_eq!(patch.motion([1.0, 0.0]), [0.0, 0.0]);
    assert_eq!(patch.motion([0.8, 0.8]), [0.0, 0.0]);
    assert_eq!(patch.height([1.5, 0.0]), 0.0);
    assert!(patch.height([0.0, 0.0]) > 0.0);
    assert!(patch.shade([0.0, 0.0]) >= 0.68);
    let moved = patch.motion([0.1, 0.2]);
    assert!(moved[0].is_finite() && moved[1].is_finite());

    // Unproject is a bounded fixed point: re-projecting lands near the input.
    let point = [171.0, 238.0];
    let unprojected = patch.unproject(point);
    let q = [
        (unprojected[0] - patch.center[0]) / patch.radius,
        (unprojected[1] - patch.center[1]) / patch.radius,
    ];
    let remotion = patch.motion(q);
    let reprojected = [
        patch.center[0] + (q[0] + remotion[0]) * patch.radius,
        patch.center[1] + (q[1] + remotion[1]) * patch.radius,
    ];
    assert!((reprojected[0] - point[0]).abs() < 0.2 && (reprojected[1] - point[1]).abs() < 0.2);

    let body = &rig.parts[0];
    let vertices: Vec<[f32; 3]> = flat["body"]
        .chunks_exact(3)
        .map(|c| [c[0], c[1], c[2]])
        .collect();
    let uvs: Vec<V2> = body.mesh.uvs.clone();
    let indices = body.mesh.indices.clone();
    let mesh = patch
        .deform(&vertices, "body", &uvs, &indices)
        .expect("no allocation failure")
        .expect("patch mesh");
    assert!(mesh.positions.len() > vertices.len());
    assert_eq!(mesh.uvs.len(), mesh.positions.len());
    assert_eq!(mesh.light.len(), mesh.positions.len());
    assert_eq!(mesh.indices.len() % 3, 0);
    assert!(mesh.light.iter().any(|&l| l < 1.0) && mesh.light.iter().any(|&l| l > 1.0));
    assert!(mesh.positions.iter().any(|v| v[2] > 0.0));
    // Other parts and mismatched arrays produce no mesh.
    assert!(patch.deform(&vertices, "head", &uvs, &indices).unwrap().is_none());
    assert!(patch.deform(&vertices, "body", &uvs[..4], &indices).unwrap().is_none());
    assert!(patch.deform(&[], "body", &[], &indices).unwrap().is_none());
    assert_eq!(pose.grip.response, Response::Fabric);
    assert!(patch.affects("body"));
    assert!(!patch.affects("head"));
}

#[test]
fn patch_center_validates_uses_patch_vertices_and_projection() {
    let rig = parameter_rig();
    let flat = flat_vertices(&rig);
    let grip = hit_with(&rig, &flat, &[Some(1.0)], None, [185.0, 250.0], |_, _| 1.0).expect("body hit");
    let pose = Pose { grip: grip.clone(), translation: [0.2, 0.1], depth: 0.1, drape: [0.0, 0.05] };
    let projection = Projection::from_rig_dimensions(rig.image_width, rig.image_height);
    let values = flat["body"].clone();
    let slice = V3Slice::new(values.as_slice()).unwrap();
    let center = surface_patch::patch_center(&pose, &projection, |_| Some(slice)).expect("center");
    assert!(center[0].is_finite() && center[1].is_finite());
    let mut support = pose.clone();
    support.grip.response = Response::Support;
    assert!(surface_patch::patch_center(&support, &projection, |_| Some(slice)).is_none());
    let zero_projection = Projection::from_image_size([200.0, 0.0]);
    assert!(surface_patch::patch_center(&pose, &zero_projection, |_| Some(slice)).is_none());
    assert!(surface_patch::patch_center(&pose, &projection, |_| None).is_none());
    let mut bad = values.clone();
    bad[0] = f32::NAN;
    let bad_slice = V3Slice::new(bad.as_slice()).unwrap();
    let mut head_only = pose.clone();
    head_only.grip.triangle = [0, 0, 0];
    assert!(surface_patch::patch_center(&head_only, &projection, |_| Some(bad_slice)).is_none());
}

#[test]
fn interaction_pull_release_and_stop_rules_match_expected_state() {
    let rig = parameter_rig();
    let flat = flat_vertices(&rig);
    let grip = hit_with(&rig, &flat, &[Some(1.0)], None, [185.0, 250.0], |_, _| 1.0).expect("hit");
    let motion = surface_motion::MotionGrip {
        response: grip.response,
        separated: grip.separated,
        start: grip.start,
        edge: grip.edge,
        radius: grip.radius,
    };
    let mut interaction = Interaction::new();
    interaction.begin(Some(motion));
    interaction.move_to([225.0, 230.0]);
    let mut now = 0.0;
    let mut saw_pose = false;
    for _ in 0..40 {
        now += 1.0 / 60.0;
        let outcome = interaction.update(now);
        if let PoseChange::Set { translation, depth, drape } = outcome.pose {
            saw_pose = true;
            assert!(translation[0] > 0.0);
            assert!(depth >= 0.0 && depth <= 0.4);
            assert!(drape[1] >= 0.0);
        }
    }
    assert!(saw_pose);
    interaction.end();
    assert!(!interaction.has_held);
    let mut stopped_at = None;
    for step in 0..600 {
        now += 1.0 / 60.0;
        let outcome = interaction.update(now);
        if matches!(outcome.pose, PoseChange::Clear) && outcome.grip_cleared {
            stopped_at = Some(step);
            break;
        }
    }
    assert!(stopped_at.is_some());
    assert!(interaction.grip.is_none());
    // A non-finite update leaves the stored time and pose untouched.
    let before = interaction.time;
    let outcome = interaction.update(f64::NAN);
    assert!(matches!(outcome.pose, PoseChange::Keep));
    assert_eq!(interaction.time, before);
}

#[test]
fn springs_settle_and_long_frames_substep() {
    let mut spring = surface_motion::Spring1::new(0.0, 4.0, 1.0);
    for _ in 0..300 {
        spring.step(1.0, 1.0 / 60.0);
    }
    assert!((spring.value - 1.0).abs() < 1e-3);
    let mut a = surface_motion::Spring1::new(0.2, 3.0, 0.4);
    let mut b = a;
    a.step(1.0, 5.0);
    b.step(1.0, 1.0);
    assert_eq!(a.value.to_bits(), b.value.to_bits());
    let mut two = surface_motion::Spring2::new([0.1, -0.2], 1.3, 0.7);
    let mut x = surface_motion::Spring1::new(0.1, 1.3, 0.7);
    let mut y = surface_motion::Spring1::new(-0.2, 1.3, 0.7);
    for i in 0..80 {
        let dt = 0.005 + i as f32 * 0.003;
        two.step([0.9, 0.3], dt);
        x.step(0.9, dt);
        y.step(0.3, dt);
    }
    assert_eq!(two.value[0].to_bits(), x.value.to_bits());
    assert_eq!(two.value[1].to_bits(), y.value.to_bits());
}

#[test]
fn posture_updates_clamp_per_response_and_respect_absence() {
    let mut values = [0.0f32; POSTURE_SLOT_COUNT];
    let mut present = [0u8; POSTURE_SLOT_COUNT];
    surface_motion::apply_posture(Response::Head, "head", [2.0, -1.0], &mut values, &mut present);
    assert_eq!(present[0], 1);
    assert_eq!(values[2], 30.0); // angleZ clamped to 30
    assert_eq!(values[1], 16.0); // angleY = 16
    assert_eq!(values[0], 30.0); // angleX 36 clamped to 30
    assert_eq!(values[4], 10.0); // bodyAngleZ 10
    assert_eq!(values[5], 0.65);

    let mut values = [0.0f32; POSTURE_SLOT_COUNT];
    let mut present = [0u8; POSTURE_SLOT_COUNT];
    surface_motion::apply_posture(Response::LimbRight, "armRightParts", [1.0, -1.0], &mut values, &mut present);
    assert_eq!(values[8], -15.0); // outward limit for the right arm
    assert_eq!(values[4], 8.0);
    assert_eq!(values[6], 0.6);

    let mut values = [-99.0f32; POSTURE_SLOT_COUNT];
    let mut present = [0u8; POSTURE_SLOT_COUNT];
    surface_motion::apply_posture(Response::Fabric, "armLeftParts", [0.5, 0.25], &mut values, &mut present);
    assert_eq!(present, [0, 0, 0, 0, 1, 0, 0, 1, 0]);
    assert_eq!(values[4].to_bits(), 1.6f32.to_bits());
    assert_eq!(values[7], -6.0); // fabric arm clamp (-6...15)
    assert_eq!(values[0], -99.0);
    surface_motion::apply_posture(Response::Hair, "hairBack", [4.0, 0.0], &mut values, &mut present);
    assert_eq!(values[2], 30.0);
    assert_eq!(values[4], 10.0);
    surface_motion::apply_posture(Response::Support, "neckSeam", [1.0, 0.0], &mut values, &mut present);
    assert_eq!(present[3], 1);
    assert_eq!(values[3], 6.0);
}

fn cloth_rig() -> SurfaceRig {
    let hem_rect = rect(10.0, 40.0, 80.0, 50.0);
    let mesh = grid_mesh(hem_rect, 6, 4);
    let freedom = mesh
        .vertices
        .iter()
        .map(|v| {
            let t = (v[1] - 40.0) / 50.0;
            if t < 0.2 {
                0.0
            } else {
                0.9
            }
        })
        .collect();
    let pinch = ClothPinch {
        held_x: 0,
        held_y: 1,
        pull: 2,
        lean_x: 3,
        lean_y: 4,
        radius: 12.0,
        gather: [0.5, 0.3],
        reach: [9.0, 7.0],
        freedom,
    };
    let hem = SurfacePart {
        id: "hemParts".into(),
        kind: PartKind::Accessory,
        rect: hem_rect,
        z_order: 4,
        opacity: 1.0,
        mesh,
        ops: vec![Op::ClothPinch(pinch)],
    };
    let body = SurfacePart {
        id: "body".into(),
        kind: PartKind::Body,
        rect: rect(0.0, 0.0, 100.0, 120.0),
        z_order: 0,
        opacity: 1.0,
        mesh: grid_mesh(rect(0.0, 0.0, 100.0, 120.0), 2, 2),
        ops: vec![],
    };
    SurfaceRig {
        image_width: 100,
        image_height: 120,
        parameters: (0..5).map(|i| SurfaceParameter { id: format!("p{i}") }).collect(),
        parts: vec![body, hem],
    }
}

#[test]
fn cloth_grip_grab_offset_and_pullable_cases() {
    let rig = cloth_rig();
    let hem = &rig.parts[1];
    assert!(cloth_grip::is_pullable(hem));
    assert!(!cloth_grip::is_pullable(&rig.parts[0]));
    let grip = cloth_grip::grab(&rig, [50.0, 80.0], |_, _| true)
        .expect("no allocation failure")
        .expect("hem grabbed");
    assert_eq!(grip.part_index, 1);
    assert_eq!((grip.grab, grip.grab_y, grip.pull, grip.pull_x, grip.pull_y), (0, 1, 2, 3, 4));
    assert_eq!(grip.start, [50.0, 80.0]);
    assert!(grip.reach[0] >= 1.0 && grip.reach[1] >= 1.0);
    let held = grip.grab_value;
    assert!((held[0] - 0.5).abs() < 0.02 && (held[1] - 0.8).abs() < 0.02);
    let offset = grip.offset([50.0 + grip.reach[0], 80.0 - grip.reach[1] * 0.5]);
    assert!((offset[0] - 1.0).abs() < 1e-5 && (offset[1] + 0.5).abs() < 1e-5);
    // Fixed waist, rejected covers and invalid points do not grab.
    assert!(cloth_grip::grab(&rig, [50.0, 41.0], |_, _| true).unwrap().is_none());
    assert!(cloth_grip::grab(&rig, [50.0, 80.0], |_, _| false).unwrap().is_none());
    assert!(cloth_grip::grab(&rig, [f32::NAN, 80.0], |_, _| true).unwrap().is_none());
    assert!(cloth_grip::grab(&rig, [99.0, 119.0], |_, _| true).unwrap().is_none());
}
