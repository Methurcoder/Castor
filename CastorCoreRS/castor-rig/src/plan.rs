//! Ports of `PartPlanner.plan`, `LayerFactory.mouthWarpKeyforms` and the depth
//! sampling of `BindingSynthesizer.makeDepthRig`.

use crate::image::{alloc_with_capacity, dmax, dmin, smax, smin, FloatPlane, Rect};

/// The face layout fields the planner reads.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
}

/// (subject, head, left eye, right eye, mouth, collar height)
pub fn part_plan(layout: &Layout, mask: &FloatPlane, image_width: i64, image_height: i64) -> (Rect, Rect, Rect, Rect, Rect, f64) {
    let image = Rect { x: 0.0, y: 0.0, w: image_width as f64, h: image_height as f64 };
    let (mut min_u, mut min_v, mut max_u, mut max_v) = (1f32, 1f32, 0f32, 0f32);
    let mut found = false;
    for y in 0..mask.height {
        for x in 0..mask.width {
            if !(mask.values[y * mask.width + x] > 0.5) {
                continue;
            }
            let u = x as f32 / (mask.width as i64 - 1).max(1) as f32;
            let v = y as f32 / (mask.height as i64 - 1).max(1) as f32;
            min_u = smin(min_u, u);
            max_u = smax(max_u, u);
            min_v = smin(min_v, v);
            max_v = smax(max_v, v);
            found = true;
        }
    }
    let subject = if found {
        Rect {
            x: min_u as f64 * image_width as f64,
            y: min_v as f64 * image_height as f64,
            w: (max_u - min_u) as f64 * image_width as f64,
            h: (max_v - min_v) as f64 * image_height as f64,
        }
        .intersection(&image)
    } else {
        image
    };
    let mut head = layout.head.intersection(&image);
    if head.is_null() || head.width() < 8.0 || head.height() < 8.0 {
        head = Rect { x: subject.min_x() + subject.width() * 0.2, y: subject.min_y(), w: subject.width() * 0.6, h: subject.height() * 0.45 };
    }
    let eye_y = (layout.eye_left.mid_y() + layout.eye_right.mid_y()) / 2.0;
    let eye_axis_x = (layout.eye_left.mid_x() + layout.eye_right.mid_x()) / 2.0;
    let eye_separation = (layout.eye_right.mid_x() - layout.eye_left.mid_x()).abs();
    let eye_to_mouth = dmax(2.0, layout.mouth.mid_y() - eye_y);
    let max_x_extension = head.width() * 0.10;
    let max_y_extension = head.height() * 0.14;
    let desired_half_width = dmax(eye_separation * 1.05, layout.mouth.width() * 2.0);
    let desired_top = eye_y - dmax(eye_to_mouth * 1.65, eye_separation * 0.62);
    let desired_bottom = layout.mouth.max_y() + dmax(eye_to_mouth * 0.68, head.height() * 0.06);
    let expanded_x = dmin(head.min_x(), dmax(head.min_x() - max_x_extension, eye_axis_x - desired_half_width));
    let expanded_y = dmin(head.min_y(), dmax(head.min_y() - max_y_extension, desired_top));
    let expanded_max_x = dmax(head.max_x(), dmin(head.max_x() + max_x_extension, eye_axis_x + desired_half_width));
    let expanded_max_y = dmax(head.max_y(), dmin(head.max_y() + max_y_extension, desired_bottom));
    head = Rect { x: expanded_x, y: expanded_y, w: expanded_max_x - expanded_x, h: expanded_max_y - expanded_y }.intersection(&image);
    let feature_bounds = head.inset(head.width() * 0.02, head.height() * 0.02);
    let padded = |rect: &Rect, x: f64, y: f64, fallback: Rect| {
        let clamped = rect.inset(-rect.width() * x, -rect.height() * y).intersection(&feature_bounds);
        if clamped.is_null() || clamped.width() < 2.0 || clamped.height() < 2.0 {
            return fallback.intersection(&image);
        }
        clamped
    };
    let template_eye = |offset: f64| Rect {
        x: head.mid_x() + offset * head.width() - head.width() * 0.11,
        y: head.min_y() + head.height() * 0.52,
        w: head.width() * 0.22,
        h: head.height() * 0.13,
    };
    let template_mouth = Rect { x: head.mid_x() - head.width() * 0.10, y: head.min_y() + head.height() * 0.80, w: head.width() * 0.20, h: head.height() * 0.09 };
    let eye_left = padded(&layout.eye_left, 0.18, 0.22, template_eye(-0.19));
    let eye_right = padded(&layout.eye_right, 0.18, 0.22, template_eye(0.19));
    let mouth = padded(&layout.mouth, 0.3, 0.35, template_mouth);
    (subject, head, eye_left, eye_right, mouth, head.height() * 0.14)
}

/// `LayerFactory.mouthWarpKeyforms`: offsets for the keys
/// (open, form) = (0,-1), (0,1), (1,-1), (1,1), (0.5,0), in that order.
pub fn mouth_warp_offsets(vertices: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    let first = |k: usize, fallback: f32, less: bool| {
        let mut it = vertices.iter().map(|v| v[k]);
        match it.next() {
            None => fallback,
            Some(mut best) => {
                for v in it {
                    if (less && v < best) || (!less && best < v) {
                        best = v;
                    }
                }
                best
            }
        }
    };
    let min_x = first(0, 0.0, true);
    let max_x = if vertices.is_empty() { min_x } else { first(0, 0.0, false) };
    let min_y = first(1, 0.0, true);
    let max_y = if vertices.is_empty() { min_y } else { first(1, 0.0, false) };
    let height = smax(1.0, max_y - min_y);
    let center_x = (min_x + max_x) * 0.5;
    let pivot_y = min_y + height * 0.32;
    let offsets = |open: f32, form: f32| -> Vec<[f32; 2]> {
        let form = smin(smax(form, -1.0), 1.0);
        let open = smin(smax(open, 0.0), 1.0);
        let closed_scale_x = 0.94 + form * 0.20;
        let open_scale_x = 0.92 + form * 0.22;
        let scale_x = closed_scale_x + (open_scale_x - closed_scale_x) * open;
        let open_scale_y = 1.15 - form * 0.12;
        let scale_y = 0.16 + (open_scale_y - 0.16) * open;
        let downward = open * height * 0.06;
        let mut result = alloc_with_capacity(vertices.len());
        for v in vertices {
            let target = [center_x + (v[0] - center_x) * scale_x, pivot_y + (v[1] - pivot_y) * scale_y + downward];
            result.push([target[0] - v[0], target[1] - v[1]]);
        }
        result
    };
    let mut keys = alloc_with_capacity(5);
    keys.push(offsets(0.0, -1.0));
    keys.push(offsets(0.0, 1.0));
    keys.push(offsets(1.0, -1.0));
    keys.push(offsets(1.0, 1.0));
    keys.push(offsets(0.5, 0.0));
    keys
}

/// The per-vertex depths `makeDepthRig` samples; `cap` None = uncapped.
pub fn sampled_depths(vertices: &[[f32; 2]], image_width: i64, image_height: i64, depth: &FloatPlane, scale: f32, cap: Option<f32>) -> Vec<f32> {
    let mut result = alloc_with_capacity(vertices.len());
    for v in vertices {
        let u = v[0] / image_width.max(1) as f32;
        let w = v[1] / image_height.max(1) as f32;
        let sampled = depth.sample(u, w) * scale;
        result.push(match cap {
            Some(c) => smin(sampled, c),
            None => sampled,
        });
    }
    result
}
