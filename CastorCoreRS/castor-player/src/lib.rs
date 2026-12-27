//! Rig deformation shared by macOS and Windows: ports of ArilsPlayer's
//! `DeformationEvaluator` and `DeformationEvaluator3D`.

pub mod blink_fade;
pub mod cloth_grip;
pub mod evaluator;
pub mod math;
pub mod rig;
pub mod surface;
pub mod surface_motion;
pub mod surface_patch;
pub mod surface_rig;
#[cfg(test)]
mod surface_tests;

pub use evaluator::Evaluator;
pub use rig::{BlobError, Rig};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Rect;
    use crate::rig::{Axis3, ClothPinch, Mesh, Op, Part, PartKind, SwayAxis, SwayProfile, WarpKey};

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_i32(out: &mut Vec<u8>, value: i32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_i64(out: &mut Vec<u8>, value: i64) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_f32(out: &mut Vec<u8>, value: f32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn push_f64(out: &mut Vec<u8>, value: f64) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    /// Mirrors the version-2 writer in `RustDeformation.swift` (test only).
    fn blob_of(rig: &Rig) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"CRIG");
        push_u32(&mut out, 2);
        push_u32(&mut out, rig.defaults.len() as u32);
        for &value in &rig.defaults {
            push_f32(&mut out, value);
        }
        push_i32(&mut out, rig.angle_y.map_or(-1, |index| index as i32));
        push_u32(&mut out, rig.parts.len() as u32);
        for part in &rig.parts {
            out.push(match part.kind {
                PartKind::Body => 0,
                PartKind::Head => 1,
                PartKind::HairBack => 2,
                PartKind::HairFront => 3,
                PartKind::EyeLeft => 4,
                PartKind::EyeRight => 5,
                PartKind::Mouth => 6,
                PartKind::Accessory => 7,
            });
            push_i32(&mut out, part.parent.map_or(-1, |index| index as i32));
            for value in [part.rect.x, part.rect.y, part.rect.w, part.rect.h] {
                push_f64(&mut out, value);
            }
            push_f32(&mut out, part.pivot[0]);
            push_f32(&mut out, part.pivot[1]);
            push_u32(&mut out, part.mesh.vertices.len() as u32);
            for vertex in &part.mesh.vertices {
                push_f32(&mut out, vertex[0]);
                push_f32(&mut out, vertex[1]);
            }
            for &depth in &part.mesh.depths {
                push_f32(&mut out, depth);
            }
            push_i64(&mut out, part.mesh.columns);
            push_i64(&mut out, part.mesh.rows);
            push_u32(&mut out, part.ops.len() as u32);
            for op in &part.ops {
                match op {
                    Op::Translate { parameter, gain_x, gain_y } => {
                        out.push(0);
                        push_u32(&mut out, *parameter as u32);
                        push_f32(&mut out, *gain_x);
                        push_f32(&mut out, *gain_y);
                    }
                    Op::Rotate { parameter, pivot, degrees_per_unit } => {
                        out.push(1);
                        push_u32(&mut out, *parameter as u32);
                        push_f32(&mut out, pivot[0]);
                        push_f32(&mut out, pivot[1]);
                        push_f32(&mut out, *degrees_per_unit);
                    }
                    Op::Rotate3D { parameter, axis, pivot, degrees_per_unit } => {
                        out.push(2);
                        push_u32(&mut out, *parameter as u32);
                        out.push(match axis {
                            Axis3::X => 0,
                            Axis3::Y => 1,
                            Axis3::Z => 2,
                        });
                        for &value in pivot {
                            push_f32(&mut out, value);
                        }
                        push_f32(&mut out, *degrees_per_unit);
                    }
                    Op::Scale { parameter, pivot, gain_x, gain_y } => {
                        out.push(3);
                        push_u32(&mut out, *parameter as u32);
                        push_f32(&mut out, pivot[0]);
                        push_f32(&mut out, pivot[1]);
                        push_f32(&mut out, *gain_x);
                        push_f32(&mut out, *gain_y);
                    }
                    Op::PerspectiveShift { parameter_x, parameter_y, strength } => {
                        out.push(4);
                        push_u32(&mut out, *parameter_x as u32);
                        push_u32(&mut out, *parameter_y as u32);
                        push_f32(&mut out, *strength);
                    }
                    Op::RegionSway { parameter, region, axis, profile, gain } => {
                        out.push(5);
                        push_u32(&mut out, *parameter as u32);
                        for value in [region.x, region.y, region.w, region.h] {
                            push_f64(&mut out, value);
                        }
                        out.push(match axis {
                            SwayAxis::Horizontal => 0,
                            SwayAxis::Vertical => 1,
                        });
                        out.push(match profile {
                            SwayProfile::RampDown => 0,
                            SwayProfile::RampUp => 1,
                            SwayProfile::Bell => 2,
                        });
                        push_f32(&mut out, *gain);
                    }
                    Op::WarpKeyform { parameter_x, parameter_y, keys } => {
                        out.push(6);
                        push_u32(&mut out, *parameter_x as u32);
                        push_u32(&mut out, *parameter_y as u32);
                        push_u32(&mut out, keys.len() as u32);
                        for key in keys {
                            push_f32(&mut out, key.x_value);
                            push_f32(&mut out, key.y_value);
                            push_u32(&mut out, key.offsets.len() as u32);
                            for offset in &key.offsets {
                                push_f32(&mut out, offset[0]);
                                push_f32(&mut out, offset[1]);
                            }
                        }
                    }
                    Op::ClothPinch(pinch) => {
                        out.push(7);
                        for index in [pinch.held_x, pinch.held_y, pinch.pull, pinch.lean_x, pinch.lean_y] {
                            push_u32(&mut out, index as u32);
                        }
                        push_f32(&mut out, pinch.radius);
                        for value in [pinch.gather[0], pinch.gather[1], pinch.reach[0], pinch.reach[1]] {
                            push_f32(&mut out, value);
                        }
                        push_u32(&mut out, pinch.freedom.len() as u32);
                        for &value in &pinch.freedom {
                            push_f32(&mut out, value);
                        }
                    }
                }
            }
        }
        out
    }

    fn grid(rect: Rect, columns: i64, rows: i64) -> Mesh {
        let mut vertices = Vec::new();
        for row in 0..=rows {
            for column in 0..=columns {
                let u = column as f32 / columns as f32;
                let v = row as f32 / rows as f32;
                vertices.push([rect.x as f32 + u * rect.w as f32, rect.y as f32 + v * rect.h as f32]);
            }
        }
        let depths = vec![0.0; vertices.len()];
        Mesh { vertices, depths, columns, rows }
    }

    #[test]
    fn translation_moves_a_part_and_its_child() {
        let body = Rect { x: 10.0, y: 10.0, w: 100.0, h: 100.0 };
        let eye = Rect { x: 40.0, y: 30.0, w: 10.0, h: 10.0 };
        let rig = Rig {
            defaults: vec![0.0],
            angle_y: None,
            parts: vec![
                Part { kind: PartKind::Body, parent: None, rect: body, pivot: [0.5, 0.5], mesh: grid(body, 2, 2),
                       ops: vec![Op::Translate { parameter: 0, gain_x: 0.1, gain_y: 0.0 }] },
                Part { kind: PartKind::EyeLeft, parent: Some(0), rect: eye, pivot: [0.5, 0.5], mesh: grid(eye, 1, 1), ops: vec![] },
            ],
        };
        let evaluator = Evaluator::new(rig);
        let out = evaluator.evaluate(&[2.0]);
        assert_eq!(out[0][0], [30.0, 10.0, 0.0]);
        assert_eq!(out[1][0], [60.0, 30.0, 0.0]);
        let rest = evaluator.evaluate(&[f32::NAN]);
        assert_eq!(rest[1][0], [40.0, 30.0, 0.0]);
    }

    #[test]
    fn rejects_truncated_blobs() {
        assert!(Rig::from_blob(b"CRIG").is_err());
        assert!(Rig::from_blob(b"XXXX\x01\0\0\0").is_err());
    }

    #[test]
    fn rejects_version_one_blobs() {
        let rig = Rig { defaults: vec![], angle_y: None, parts: vec![] };
        let mut blob = blob_of(&rig);
        assert_eq!(Rig::from_blob(&blob), Ok(rig));
        assert_eq!(blob[4..8], 2u32.to_le_bytes());
        blob[4..8].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(Rig::from_blob(&blob), Err(BlobError::Invalid));
        // A valid v1 header must not be mistaken for the current format either.
        assert!(Rig::from_blob(b"CRIG\x01\0\0\0\0\0\0\0\xff\xff\xff\xff\0\0\0\0").is_err());
    }

    #[test]
    fn blob_v2_round_trips_all_ops_including_cloth_pinch() {
        let rect = Rect { x: 1.0, y: 2.0, w: 100.0, h: 80.0 };
        let eye_rect = Rect { x: 10.0, y: 12.0, w: 20.0, h: 16.0 };
        let key = WarpKey { x_value: -1.5, y_value: 0.25, offsets: vec![[0.5, -0.25], [1.0, 2.0]] };
        let pinch = ClothPinch {
            held_x: 0,
            held_y: 1,
            pull: 2,
            lean_x: 3,
            lean_y: 4,
            radius: 12.5,
            gather: [0.5, 0.25],
            reach: [2.0, -1.0],
            freedom: vec![0.0, 0.5, 1.0],
        };
        let rig = Rig {
            defaults: vec![0.0, 0.25, -0.5, 1.0, 2.0],
            angle_y: Some(1),
            parts: vec![
                Part {
                    kind: PartKind::Body,
                    parent: None,
                    rect,
                    pivot: [0.25, 0.75],
                    mesh: grid(rect, 1, 1),
                    ops: vec![
                        Op::Translate { parameter: 0, gain_x: 0.1, gain_y: -0.2 },
                        Op::Rotate { parameter: 1, pivot: [0.5, 0.5], degrees_per_unit: 3.0 },
                        Op::Rotate3D {
                            parameter: 2,
                            axis: Axis3::Y,
                            pivot: [0.5, 0.5, 4.0],
                            degrees_per_unit: -2.0,
                        },
                        Op::Scale { parameter: 3, pivot: [0.25, 0.75], gain_x: 0.5, gain_y: 0.25 },
                        Op::PerspectiveShift { parameter_x: 0, parameter_y: 1, strength: 0.05 },
                        Op::RegionSway {
                            parameter: 4,
                            region: Rect { x: 0.0, y: 0.25, w: 1.0, h: 0.5 },
                            axis: SwayAxis::Vertical,
                            profile: SwayProfile::Bell,
                            gain: 0.03,
                        },
                        Op::WarpKeyform { parameter_x: 0, parameter_y: 1, keys: vec![key] },
                        Op::ClothPinch(pinch),
                    ],
                },
                Part {
                    kind: PartKind::EyeLeft,
                    parent: Some(0),
                    rect: eye_rect,
                    pivot: [0.5, 0.6],
                    mesh: grid(eye_rect, 1, 1),
                    ops: vec![Op::Translate { parameter: 0, gain_x: 0.0, gain_y: 0.5 }],
                },
            ],
        };
        let blob = blob_of(&rig);
        assert_eq!(Rig::from_blob(&blob), Ok(rig));
    }

    #[test]
    fn cloth_pinch_matches_swift_displacement_and_is_not_inherited() {
        let body_rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let child_rect = Rect { x: 40.0, y: 40.0, w: 20.0, h: 20.0 };
        let pinch = ClothPinch {
            held_x: 0,
            held_y: 1,
            pull: 2,
            lean_x: 3,
            lean_y: 4,
            radius: 10.0,
            gather: [0.5, 0.25],
            reach: [2.0, 1.0],
            freedom: vec![1.0, 0.5, f32::NAN, 0.0],
        };
        let rig = Rig {
            defaults: vec![0.5, 0.5, 1.0, 0.0, 0.0],
            angle_y: None,
            parts: vec![
                Part {
                    kind: PartKind::Body,
                    parent: None,
                    rect: body_rect,
                    pivot: [0.5, 0.5],
                    mesh: grid(body_rect, 2, 2),
                    ops: vec![Op::ClothPinch(pinch)],
                },
                Part {
                    kind: PartKind::EyeLeft,
                    parent: Some(0),
                    rect: child_rect,
                    pivot: [0.5, 0.5],
                    mesh: grid(child_rect, 1, 1),
                    ops: vec![],
                },
            ],
        };
        let evaluator = Evaluator::new(rig);
        let out = evaluator.evaluate(&[0.5, 0.5, 1.0, 0.0, 0.0]);

        // held = (50, 50). Vertex 0 is rest (0, 0), freedom 1.
        let falloff0 = (-50.0f32).exp();
        let expected0 = [falloff0 * 25.0, falloff0 * 12.5];
        assert_eq!(out[0][0], [expected0[0], expected0[1], 0.0]);
        // Vertex 1 is rest (50, 0), freedom 0.5.
        let scale1 = 0.5f32 * (-25.0f32).exp();
        let expected1 = [50.0, scale1 * 12.5];
        assert_eq!(out[0][1], [expected1[0], expected1[1], 0.0]);
        // NaN freedom, zero freedom and indices past the shorter array stay put.
        assert_eq!(out[0][2], [100.0, 0.0, 0.0]);
        assert_eq!(out[0][3], [0.0, 50.0, 0.0]);
        for index in 4..9 {
            let rest = evaluator.rig().parts[0].mesh.vertices[index];
            assert_eq!(out[0][index], [rest[0], rest[1], 0.0]);
        }
        // Children inherit warp fields only, never the parent's cloth pinch.
        for (index, rest) in evaluator.rig().parts[1].mesh.vertices.iter().enumerate() {
            assert_eq!(out[1][index], [rest[0], rest[1], 0.0]);
        }
    }

    #[test]
    fn cloth_pinch_is_added_after_all_keyforms() {
        let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let mesh = Mesh { vertices: vec![[0.0, 0.0]], depths: vec![0.0], columns: 0, rows: 0 };
        let tiny_key = 2.0f32.powi(-23);
        let pinch_dx = 2.0f32.powi(-24);
        let keyform = |dx: f32| Op::WarpKeyform {
            parameter_x: 0,
            parameter_y: 0,
            keys: vec![WarpKey { x_value: 0.0, y_value: 0.0, offsets: vec![[dx, 0.0]] }],
        };
        let pinch = Op::ClothPinch(ClothPinch {
            held_x: 0,
            held_y: 0,
            pull: 1,
            lean_x: 2,
            lean_y: 3,
            radius: 10.0,
            gather: [0.0, 0.0],
            reach: [pinch_dx, 0.0],
            freedom: vec![1.0],
        });
        let rig = Rig {
            defaults: vec![0.0; 4],
            angle_y: None,
            parts: vec![Part {
                kind: PartKind::Body,
                parent: None,
                rect,
                pivot: [0.0, 0.0],
                mesh,
                // The pinch is listed between the keyforms; Swift still adds
                // both keyforms first, then the pinch.
                ops: vec![keyform(1.0), pinch, keyform(tiny_key)],
            }],
        };
        let evaluator = Evaluator::new(rig);
        let out = evaluator.evaluate(&[0.0, 1.0, 1.0, 0.0]);
        let expected_x = (1.0f32 + tiny_key) + pinch_dx;
        assert_eq!(out[0][0][0].to_bits(), expected_x.to_bits());
        assert_ne!((1.0f32 + pinch_dx) + tiny_key, expected_x);
    }
}
