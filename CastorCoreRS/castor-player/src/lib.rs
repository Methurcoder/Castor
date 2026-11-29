//! Rig deformation shared by macOS and Windows: ports of ArilsPlayer's
//! `DeformationEvaluator` and `DeformationEvaluator3D`.

pub mod evaluator;
pub mod math;
pub mod rig;

pub use evaluator::Evaluator;
pub use rig::{BlobError, Rig};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Rect;
    use crate::rig::{Mesh, Op, Part, PartKind};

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
}
