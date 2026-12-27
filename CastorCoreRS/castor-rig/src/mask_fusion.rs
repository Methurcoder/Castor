//! Ports of `SubjectMaskFusion` and `SubjectCandidates`
//! (ArilsRigPortable/SubjectMaskFusion.swift, SubjectCandidates.swift).

use crate::image::{alloc_filled, alloc_with_capacity, smax, smin, FloatPlane};

#[derive(Clone, Copy, Debug)]
pub struct FusionOptions {
    pub margin_fraction: f32,
    pub minimum_agreement: f32,
    pub probability_floor: f32,
    pub probability_ceiling: f32,
    pub maximum_addition_half_thickness: f32,
}

impl Default for FusionOptions {
    fn default() -> Self {
        Self { margin_fraction: 0.03, minimum_agreement: 0.6, probability_floor: 0.3, probability_ceiling: 0.6, maximum_addition_half_thickness: 0.008 }
    }
}

fn four_neighbors(index: usize, width: usize, height: usize) -> [Option<usize>; 4] {
    let (x, y) = (index % width, index / width);
    [
        (x > 0).then(|| index - 1),
        (x < width - 1).then(|| index + 1),
        (y > 0).then(|| index - width),
        (y < height - 1).then(|| index + width),
    ]
}

fn probability(value: f32, o: &FusionOptions) -> f32 {
    let p = smin(smax((value - o.probability_floor) / (o.probability_ceiling - o.probability_floor), 0.0), 1.0);
    p * p * (3.0 - 2.0 * p)
}

/// (mask, agreement) or None.
pub fn fuse(vision: &FloatPlane, model: &FloatPlane, o: &FusionOptions) -> Option<(FloatPlane, f32)> {
    let (width, height) = (vision.width, vision.height);
    if !(width > 0 && height > 0 && model.width == width && model.height == height) {
        return None;
    }
    let count = width * height;
    let (mut region, mut agreeing) = (0usize, 0usize);
    let mut distance = alloc_filled(count, i32::MAX);
    let mut queue: Vec<usize> = alloc_with_capacity(count / 4);
    for i in 0..count {
        if vision.values[i] >= 0.5 {
            region += 1;
            if model.values[i] >= 0.5 {
                agreeing += 1;
            }
            distance[i] = 0;
            queue.push(i);
        }
    }
    if region == 0 {
        return None;
    }
    let agreement = agreeing as f32 / region as f32;
    if !(agreement >= o.minimum_agreement) {
        return None;
    }
    let diagonal = ((width * width + height * height) as f32).sqrt();
    let margin = 2i64.max((o.margin_fraction * diagonal) as i64) as i32;
    let mut cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        cursor += 1;
        let next = distance[i] + 1;
        if !(next <= margin) {
            continue;
        }
        for n in four_neighbors(i, width, height).into_iter().flatten() {
            if distance[n] > next {
                distance[n] = next;
                queue.push(n);
            }
        }
    }
    let mut fused = FloatPlane::filled(width, height, 0.0);
    let fade_start = margin as f32 * 0.5;
    for i in 0..count {
        if distance[i] == i32::MAX {
            continue;
        }
        let d = distance[i] as f32;
        let t = smin(smax((d - fade_start) / smax(1.0, margin as f32 - fade_start), 0.0), 1.0);
        let allowance = 1.0 - t * t * (3.0 - 2.0 * t);
        let p = smin(smax((model.values[i] - o.probability_floor) / (o.probability_ceiling - o.probability_floor), 0.0), 1.0);
        fused.values[i] = p * p * (3.0 - 2.0 * p) * allowance;
    }
    let limit = 2i64.max((o.maximum_addition_half_thickness * diagonal) as i64) as i32;
    remove_thick_additions(&mut fused, |i| distance[i] > 0, limit);
    Some((fused, agreement))
}

pub fn remove_thick_additions(mask: &mut FloatPlane, outside_region: impl Fn(usize) -> bool, limit: i32) {
    let (width, height) = (mask.width, mask.height);
    let count = width * height;
    let mut is_addition: Vec<bool> = alloc_filled(count, false);
    for (i, value) in is_addition.iter_mut().enumerate() {
        *value = mask.values[i] >= 0.5 && outside_region(i);
    }
    let mut depth = alloc_filled(count, i32::MAX);
    let mut queue: Vec<usize> = alloc_with_capacity(count);
    for i in 0..count {
        if !is_addition[i] {
            continue;
        }
        let (x, y) = (i % width, i / width);
        let on_edge = x == 0 || y == 0 || x == width - 1 || y == height - 1
            || !is_addition[i - 1] || !is_addition[i + 1] || !is_addition[i - width] || !is_addition[i + width];
        if on_edge {
            depth[i] = 1;
            queue.push(i);
        }
    }
    let mut cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        cursor += 1;
        let next = depth[i] + 1;
        for n in four_neighbors(i, width, height).into_iter().flatten() {
            if is_addition[n] && depth[n] > next {
                depth[n] = next;
                queue.push(n);
            }
        }
    }
    let mut visited = alloc_filled(count, false);
    for start in 0..count {
        if !is_addition[start] || visited[start] {
            continue;
        }
        let mut component = { let mut v = alloc_with_capacity(1); v.push(start); v };
        visited[start] = true;
        let mut head = 0;
        let mut thick = false;
        while head < component.len() {
            let i = component[head];
            head += 1;
            if depth[i] > limit {
                thick = true;
            }
            for n in four_neighbors(i, width, height).into_iter().flatten() {
                if is_addition[n] && !visited[n] {
                    visited[n] = true;
                    component.push(n);
                }
            }
        }
        if thick {
            for &i in &component {
                mask.values[i] = 0.0;
            }
        }
    }
}

pub fn model_only(model: &FloatPlane, o: &FusionOptions) -> Option<FloatPlane> {
    if model.values.is_empty() {
        return None;
    }
    let covered = model.values.iter().filter(|&&v| v >= 0.5).count();
    let coverage = covered as f32 / model.values.len() as f32;
    if !(coverage >= 0.02 && coverage <= 0.9) {
        return None;
    }
    let mut mask = model.clone();
    for (i, v) in mask.values.iter_mut().enumerate() {
        *v = probability(model.values[i], o);
    }
    Some(mask)
}

// ------------------------------------------------------------ candidates ---

const THRESHOLD: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Component {
    pub id: usize,
    pub pixel_count: usize,
    pub min_x: usize,
    pub min_y: usize,
    pub max_x: usize,
    pub max_y: usize,
}

/// 8-connected components at or above 0.25, with each pixel's label.
pub fn detect(mask: &FloatPlane) -> (Vec<Component>, Vec<i64>) {
    let (w, h) = (mask.width, mask.height);
    if w == 0 || h == 0 {
        return (Vec::new(), Vec::new());
    }
    let count = w * h;
    let mut labels = alloc_filled(count, -1i64);
    let mut components = Vec::new();
    for start in 0..count {
        if labels[start] != -1 || !(mask.values[start] >= THRESHOLD) {
            continue;
        }
        let id = components.len();
        let mut queue = { let mut v = alloc_with_capacity(count); v.push(start); v };
        labels[start] = id as i64;
        let mut c = Component { id, pixel_count: 0, min_x: start % w, min_y: start / w, max_x: start % w, max_y: start / w };
        let mut cursor = 0;
        while cursor < queue.len() {
            let i = queue[cursor];
            cursor += 1;
            let (x, y) = (i % w, i / w);
            c.pixel_count += 1;
            c.min_x = c.min_x.min(x);
            c.min_y = c.min_y.min(y);
            c.max_x = c.max_x.max(x);
            c.max_y = c.max_y.max(y);
            for oy in -1i64..=1 {
                for ox in -1i64..=1 {
                    if ox == 0 && oy == 0 {
                        continue;
                    }
                    let (nx, ny) = (x as i64 + ox, y as i64 + oy);
                    if nx < 0 || nx >= w as i64 || ny < 0 || ny >= h as i64 {
                        continue;
                    }
                    let n = ny as usize * w + nx as usize;
                    if labels[n] != -1 || !(mask.values[n] >= THRESHOLD) {
                        continue;
                    }
                    labels[n] = id as i64;
                    queue.push(n);
                }
            }
        }
        components.push(c);
    }
    (components, labels)
}

/// `SubjectCandidates.mask(in:selecting:)`.
pub fn select(source: &FloatPlane, candidate: usize) -> Option<FloatPlane> {
    let (components, labels) = detect(source);
    if !components.iter().any(|c| c.id == candidate) {
        return None;
    }
    let mut result = FloatPlane::filled(source.width, source.height, 0.0);
    for i in 0..source.values.len() {
        if labels[i] == candidate as i64 {
            result.values[i] = source.values[i];
        }
    }
    Some(result)
}

/// `SubjectCandidates.extractionMask(_:supportedBy:)`.
pub fn extraction_mask(extraction: &FloatPlane, selected: &FloatPlane) -> FloatPlane {
    if extraction.width == 0 || extraction.height == 0 || selected.width == 0 || selected.height == 0 {
        return FloatPlane::filled(extraction.width, extraction.height, 0.0);
    }
    let mut support = FloatPlane::filled(selected.width, selected.height, 0.0);
    for y in 0..selected.height as i64 {
        for x in 0..selected.width as i64 {
            if !(selected.get(x, y) > 0.001) {
                continue;
            }
            for oy in -1..=1 {
                for ox in -1..=1 {
                    support.set(x + ox, y + oy, 1.0);
                }
            }
        }
    }
    let mut result = FloatPlane::filled(extraction.width, extraction.height, 0.0);
    for y in 0..extraction.height as i64 {
        let v = if extraction.height > 1 { y as f32 / (extraction.height - 1) as f32 } else { 0.0 };
        let sy = (v * (selected.height - 1) as f32).round() as i64;
        for x in 0..extraction.width as i64 {
            let u = if extraction.width > 1 { x as f32 / (extraction.width - 1) as f32 } else { 0.0 };
            let sx = (u * (selected.width - 1) as f32).round() as i64;
            if support.get(sx, sy) > 0.0 {
                result.set(x, y, extraction.get(x, y));
            }
        }
    }
    result
}
