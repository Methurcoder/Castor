//! Port of `SubjectMaskBoundaryRefinement` (ArilsRigPortable/SubjectMaskRefinement.swift):
//! peels background-coloured pixels off the inside of a mask boundary.

use crate::image::{alloc_filled, alloc_with_capacity, smax, smin, Bitmap, FloatPlane};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub band_fraction: f32,
    pub color_tolerance: f32,
    pub noise_scale: f32,
    pub minimum_color_tolerance: f32,
    pub edge_barrier: f32,
    pub minimum_region_edge_support: f32,
    pub pocket_color_share: f32,
    pub pocket_edge_support: f32,
    pub maximum_removed_fraction: f32,
    pub edge_alignment_slack: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            band_fraction: 0.03,
            color_tolerance: 0.075,
            noise_scale: 4.0,
            minimum_color_tolerance: 0.025,
            edge_barrier: 0.05,
            minimum_region_edge_support: 0.6,
            pocket_color_share: 0.6,
            pocket_edge_support: 0.8,
            maximum_removed_fraction: 0.35,
            edge_alignment_slack: 0.02,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Refinement {
    pub mask: FloatPlane,
    pub removed_fraction: f32,
    pub edge_alignment_before: f32,
    pub edge_alignment_after: f32,
    pub accepted: bool,
    pub tolerance: f32,
}

type C3 = [f32; 3];

#[inline(always)]
fn distance(a: C3, b: C3) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

#[inline(always)]
fn neighbors(index: usize, width: usize, height: usize, mut body: impl FnMut(usize)) {
    let x = index % width;
    let y = index / width;
    if x > 0 {
        body(index - 1);
    }
    if x < width - 1 {
        body(index + 1);
    }
    if y > 0 {
        body(index - width);
    }
    if y < height - 1 {
        body(index + width);
    }
}

pub fn edge_strength(colors: &[C3], width: usize, height: usize) -> Vec<f32> {
    let mut edges = alloc_filled(colors.len(), 0f32);
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let mut s = 0f32;
            if x < width - 1 {
                s = smax(s, distance(colors[i], colors[i + 1]));
            }
            if y < height - 1 {
                s = smax(s, distance(colors[i], colors[i + width]));
            }
            if x > 0 {
                s = smax(s, distance(colors[i], colors[i - 1]));
            }
            if y > 0 {
                s = smax(s, distance(colors[i], colors[i - width]));
            }
            edges[i] = s;
        }
    }
    edges
}

pub fn edge_alignment(mask: &FloatPlane, edges: &[f32], threshold: f32) -> f32 {
    let (w, h) = (mask.width, mask.height);
    let v = &mask.values;
    let (mut boundary, mut aligned) = (0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !(v[i] >= 0.5) {
                continue;
            }
            let is_boundary = (x > 0 && v[i - 1] < 0.5)
                || (x < w - 1 && v[i + 1] < 0.5)
                || (y > 0 && v[i - w] < 0.5)
                || (y < h - 1 && v[i + w] < 0.5);
            if !is_boundary {
                continue;
            }
            boundary += 1;
            if edges[i] >= threshold {
                aligned += 1;
            }
        }
    }
    if boundary == 0 {
        0.0
    } else {
        aligned as f32 / boundary as f32
    }
}

fn unchanged(mask: &FloatPlane, tolerance: f32) -> Refinement {
    Refinement { mask: mask.clone(), removed_fraction: 0.0, edge_alignment_before: 0.0, edge_alignment_after: 0.0, accepted: false, tolerance }
}

pub fn refine(mask: &FloatPlane, image: &Bitmap, options: Options) -> Refinement {
    let (width, height) = (image.width, image.height);
    if !(width > 2 && height > 2 && mask.width == width && mask.height == height) {
        return unchanged(mask, 0.0);
    }
    let count = width * height;
    let mut colors = alloc_filled(count, [0f32; 3]);
    for y in 0..height {
        for x in 0..width {
            colors[y * width + x] = image.straight_rgb(x as i64, y as i64, 0.001).unwrap_or([0.0; 3]);
        }
    }
    let mut inside = alloc_filled(count, false);
    let mut inside_count = 0usize;
    for i in 0..count {
        if mask.values[i] >= 0.5 {
            inside[i] = true;
            inside_count += 1;
        }
    }
    if !(inside_count > 0 && inside_count < count) {
        return unchanged(mask, 0.0);
    }
    let diagonal = ((width * width + height * height) as f32).sqrt();
    let depth = 4i64.max((options.band_fraction * diagonal) as i64) as i32;

    let mut dist = alloc_filled(count, i32::MAX);
    let mut queue: Vec<usize> = alloc_with_capacity(count / 4);
    for i in 0..count {
        if inside[i] {
            continue;
        }
        dist[i] = 0;
        let (x, y) = (i % width, i / width);
        if (x > 0 && inside[i - 1]) || (x < width - 1 && inside[i + 1]) || (y > 0 && inside[i - width]) || (y < height - 1 && inside[i + width]) {
            queue.push(i);
        }
    }
    let mut cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        cursor += 1;
        let next = dist[i] + 1;
        if !(next <= depth) {
            continue;
        }
        neighbors(i, width, height, |n| {
            if inside[n] && dist[n] > next {
                dist[n] = next;
                queue.push(n);
            }
        });
    }

    let edges = edge_strength(&colors, width, height);

    let mut outside_ring = alloc_filled(count, false);
    queue.clear();
    for i in 0..count {
        if !inside[i] {
            continue;
        }
        neighbors(i, width, height, |n| {
            if !inside[n] && !outside_ring[n] {
                outside_ring[n] = true;
                queue.push(n);
            }
        });
    }
    let mut ring_distance = alloc_filled(count, 0i32);
    cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        cursor += 1;
        let next = ring_distance[i] + 1;
        if !(next <= depth) {
            continue;
        }
        neighbors(i, width, height, |n| {
            if !inside[n] && !outside_ring[n] {
                outside_ring[n] = true;
                ring_distance[n] = next;
                queue.push(n);
            }
        });
    }
    let mut ring_edges: Vec<f32> = alloc_with_capacity(queue.len());
    for &i in &queue {
        ring_edges.push(edges[i]);
    }
    ring_edges.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let background_noise = if ring_edges.is_empty() { 0.0 } else { ring_edges[ring_edges.len() / 2] };
    let adaptive = smax(options.minimum_color_tolerance, 0.015 + options.noise_scale * background_noise);
    if !(adaptive <= options.color_tolerance) {
        return unchanged(mask, adaptive);
    }
    let tolerance = adaptive;
    let barrier = smax(options.edge_barrier, tolerance);

    let seed_depth = 4i32;
    let mut reached = alloc_filled(count, false);
    let mut reference = alloc_filled(count, [0f32; 3]);
    queue.clear();
    for i in 0..count {
        if outside_ring[i] && ring_distance[i] >= seed_depth {
            reached[i] = true;
            reference[i] = colors[i];
            queue.push(i);
        }
    }
    cursor = 0;
    while cursor < queue.len() {
        let i = queue[cursor];
        cursor += 1;
        let seed = reference[i];
        neighbors(i, width, height, |n| {
            if reached[n] {
                return;
            }
            let enterable = if inside[n] {
                dist[n] <= depth && edges[n] < barrier
            } else {
                outside_ring[n] && ring_distance[n] < seed_depth
            };
            if !(enterable && distance(colors[n], seed) <= tolerance) {
                return;
            }
            reached[n] = true;
            reference[n] = seed;
            queue.push(n);
        });
    }
    let mut removed: Vec<bool> = alloc_filled(count, false);
    for i in 0..count {
        removed[i] = reached[i] && inside[i];
    }

    let mut label = alloc_filled(count, -1i32);
    let mut next_label = 0i32;
    for start in 0..count {
        if !(removed[start] && label[start] < 0) {
            continue;
        }
        let mut component = { let mut v = alloc_with_capacity(1); v.push(start); v };
        label[start] = next_label;
        let mut head = 0;
        let (mut interface, mut lined) = (0usize, 0usize);
        while head < component.len() {
            let i = component[head];
            head += 1;
            let reference_i = reference[i];
            let mut found: Vec<usize> = alloc_with_capacity(4);
            neighbors(i, width, height, |n| {
                if removed[n] {
                    if label[n] < 0 {
                        label[n] = next_label;
                        found.push(n);
                    }
                } else if inside[n] {
                    interface += 1;
                    if edges[n] >= options.edge_barrier * 0.6 || distance(colors[n], reference_i) >= 3.0 * tolerance {
                        lined += 1;
                    }
                }
            });
            component.extend(found);
        }
        next_label += 1;
        if interface > 0 && (lined as f32 / interface as f32) < options.minimum_region_edge_support {
            for &i in &component {
                removed[i] = false;
            }
        }
    }

    if options.pocket_color_share > 0.0 {
        let mut seeds: Vec<C3> = alloc_with_capacity(count / 4 + 1);
        for i in 0..count {
            if outside_ring[i] && ring_distance[i] >= seed_depth {
                seeds.push(colors[i]);
            }
        }
        if !seeds.is_empty() {
            let median = |k: usize| {
                let mut v: Vec<f32> = alloc_with_capacity(seeds.len());
                for c in &seeds {
                    v.push(c[k]);
                }
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                v[v.len() / 2]
            };
            let background = [median(0), median(1), median(2)];
            let pocket_tolerance = tolerance * options.pocket_color_share;
            let minimum_area = 24usize.max(count / 15_000);
            let maximum_area = minimum_area.max(inside_count / 250);
            let mut visited = alloc_filled(count, false);
            let is_candidate = |i: usize, removed: &[bool]| {
                inside[i] && !removed[i] && dist[i] <= depth && edges[i] < barrier && distance(colors[i], background) <= pocket_tolerance
            };
            for start in 0..count {
                if visited[start] || !is_candidate(start, &removed) {
                    continue;
                }
                let mut component = { let mut v = alloc_with_capacity(1); v.push(start); v };
                visited[start] = true;
                let mut head = 0;
                let (mut interface, mut lined) = (0usize, 0usize);
                let mut too_large = false;
                while head < component.len() {
                    let i = component[head];
                    head += 1;
                    let mut found: Vec<usize> = alloc_with_capacity(4);
                    neighbors(i, width, height, |n| {
                        if is_candidate(n, &removed) {
                            if !visited[n] {
                                visited[n] = true;
                                found.push(n);
                            }
                        } else if !removed[n] {
                            interface += 1;
                            if edges[n] >= options.edge_barrier * 0.6 {
                                lined += 1;
                            }
                        }
                    });
                    component.extend(found);
                    if component.len() > maximum_area {
                        too_large = true;
                    }
                }
                if too_large || component.len() < minimum_area || interface == 0
                    || !(lined as f32 / interface as f32 >= options.pocket_edge_support)
                {
                    continue;
                }
                let mut spread = 0f32;
                for &i in &component {
                    spread = smax(spread, distance(colors[i], background));
                }
                if !(spread <= pocket_tolerance) {
                    continue;
                }
                for &i in &component {
                    removed[i] = true;
                    reference[i] = background;
                }
            }
        }
    }

    let mut removed_count = 0usize;
    let mut refined = mask.clone();
    for i in 0..count {
        if removed[i] {
            refined.values[i] = 0.0;
            removed_count += 1;
        }
    }
    for i in 0..count {
        if !(inside[i] && !removed[i] && dist[i] <= depth) {
            continue;
        }
        let mut nearest = f32::MAX;
        neighbors(i, width, height, |n| {
            if removed[n] {
                nearest = smin(nearest, distance(colors[i], reference[n]));
            }
        });
        if nearest < f32::MAX {
            let t = smin(smax((nearest - tolerance) / (2.0 * tolerance), 0.0), 1.0);
            refined.values[i] = smin(refined.values[i], t * t * (3.0 - 2.0 * t));
        }
    }
    let removed_fraction = removed_count as f32 / inside_count as f32;
    let before = edge_alignment(mask, &edges, 0.06);
    let after = edge_alignment(&refined, &edges, 0.06);
    let accepted = removed_count > 0 && removed_fraction <= options.maximum_removed_fraction && after >= before - options.edge_alignment_slack;
    Refinement {
        mask: if accepted { refined } else { mask.clone() },
        removed_fraction,
        edge_alignment_before: before,
        edge_alignment_after: after,
        accepted,
        tolerance,
    }
}
