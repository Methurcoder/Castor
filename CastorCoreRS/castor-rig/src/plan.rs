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
    /// Bit 0 left eye hidden, bit 1 right eye hidden.
    pub hidden: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct PartPlan {
    pub subject: Rect,
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
    pub collar_height: f64,
    pub hidden: u8,
}

pub fn part_plan(layout: &Layout, mask: &FloatPlane, image_width: i64, image_height: i64) -> PartPlan {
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
    // Collar height is decided before the crown extension below.
    let collar_height = head.height() * 0.14;
    let crown_search = dmin(head.min_y(), head.height() * 0.3);
    if crown_search >= 1.0 && mask.width > 1 && mask.height > 1 {
        let base = head;
        let row_has_subject = |y: f64| -> bool {
            let v = y as f32 / std::cmp::max(1, image_height - 1) as f32;
            for i in 0..=24 {
                let x = base.min_x() + base.width() * (0.2 + (0.6 * i as f64) / 24.0);
                let u = x as f32 / std::cmp::max(1, image_width - 1) as f32;
                if mask.sample(u, v) > 0.5 {
                    return true;
                }
            }
            false
        };
        let mut top = base.min_y();
        while top - 1.0 >= base.min_y() - crown_search && row_has_subject(top - 1.0) {
            top -= 1.0;
        }
        head = Rect { x: base.min_x(), y: top, w: base.width(), h: base.max_y() - top };
    }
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
    let mut mouth = padded(&layout.mouth, 0.3, 0.35, template_mouth);
    let mouth_limit = head.width() * 0.25;
    if mouth.width() > mouth_limit || mouth.height() > mouth_limit * 0.7 {
        let width = dmin(mouth.width(), mouth_limit);
        let height = dmin(mouth.height(), mouth_limit * 0.7);
        let shrunk = Rect { x: mouth.mid_x() - width / 2.0, y: mouth.mid_y() - height / 2.0, w: width, h: height }
            .intersection(&feature_bounds);
        if !shrunk.is_null() && shrunk.width() >= 2.0 && shrunk.height() >= 2.0 {
            mouth = shrunk;
        }
    }
    PartPlan { subject, head, eye_left, eye_right, mouth, collar_height, hidden: layout.hidden & 3 }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn min_max_axis(vertices: &[[f32; 2]], axis: usize) -> (f32, f32) {
    let mut min = vertices.first().map(|v| v[axis]).unwrap_or(0.0);
    let mut max = min;
    for v in vertices {
        let value = v[axis];
        if value < min {
            min = value;
        }
        if max < value {
            max = value;
        }
    }
    (min, max)
}

/// `LayerFactory.mouthWarpKeyforms`: offsets for the four keys
/// (open, form) = (0,-1), (0,1), (1,-1), (1,1), in that order.
pub fn mouth_warp_keyforms(vertices: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    let (min_x, max_x) = min_max_axis(vertices, 0);
    let (min_y, max_y) = min_max_axis(vertices, 1);
    let height = smax(1.0, max_y - min_y);
    let center_x = (min_x + max_x) * 0.5;
    let lip_line = min_y + height * 0.5;
    let offsets = |open: f32, form: f32| -> Vec<[f32; 2]> {
        let scale_x = 1.0 + form * 0.08 - open * 0.04;
        let mut result = alloc_with_capacity(vertices.len());
        for v in vertices {
            let below = smoothstep(lip_line, lip_line + height * 0.2, v[1]);
            let dx = (v[0] - center_x) * (scale_x - 1.0);
            let dy = open * height * 0.55 * below;
            result.push([dx, dy]);
        }
        result
    };
    let mut keys = alloc_with_capacity(4);
    keys.push(offsets(0.0, -1.0));
    keys.push(offsets(0.0, 1.0));
    keys.push(offsets(1.0, -1.0));
    keys.push(offsets(1.0, 1.0));
    keys
}

/// `LayerFactory.mouthCavityKeyforms`: four keys in the same order.
pub fn mouth_cavity_keyforms(vertices: &[[f32; 2]]) -> Vec<Vec<[f32; 2]>> {
    let (min_x, max_x) = min_max_axis(vertices, 0);
    let (min_y, _) = min_max_axis(vertices, 1);
    let center_x = (min_x + max_x) * 0.5;
    let offsets = |open: f32, form: f32| -> Vec<[f32; 2]> {
        let scale_x = 1.0 + form * 0.15;
        let mut result = alloc_with_capacity(vertices.len());
        for v in vertices {
            let x = center_x + (v[0] - center_x) * scale_x;
            let y = min_y + (v[1] - min_y) * open;
            result.push([x - v[0], y - v[1]]);
        }
        result
    };
    let mut keys = alloc_with_capacity(4);
    keys.push(offsets(0.0, -1.0));
    keys.push(offsets(0.0, 1.0));
    keys.push(offsets(1.0, -1.0));
    keys.push(offsets(1.0, 1.0));
    keys
}

/// `LayerFactory.mouthCavityRect`: `CGFloat(Float)` conversion of the two
/// mouth constants is kept in the arithmetic.
pub fn mouth_cavity_rect(mouth: &Rect) -> Rect {
    let lip_line = 0.5f32 as f64;
    let depth = 0.55f32 as f64;
    Rect {
        x: mouth.mid_x() - mouth.width() * 0.32,
        y: mouth.min_y() + mouth.height() * lip_line,
        w: mouth.width() * 0.64,
        h: dmax(2.0, mouth.height() * depth),
    }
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
