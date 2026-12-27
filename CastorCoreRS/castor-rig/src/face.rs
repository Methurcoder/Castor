//! Port of `AnimeFaceEstimator.estimateLayout` (ArilsRigPortable/AnimeFaceEstimator.swift)
//! and the Bitmap/FloatPlane analysis helpers it uses. Returns the layout at
//! analysis resolution; the caller scales it to the original image.

use crate::image::{alloc_copy, alloc_filled, alloc_with_capacity, smax, smin, Bitmap, FloatPlane, Rect};

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if !(e1 > e0) {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = smin(smax((x - e0) / (e1 - e0), 0.0), 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    smin(smax(v, lo), hi)
}

pub fn luminance_plane(b: &Bitmap) -> FloatPlane {
    let mut p = FloatPlane::filled(b.width, b.height, 0.0);
    for y in 0..b.height {
        for x in 0..b.width {
            let c = b.rgba(x as i64, y as i64);
            p.values[y * b.width + x] = if c[3] > 0.001 { (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) / c[3] } else { 0.0 };
        }
    }
    p
}

pub fn saturation_plane(b: &Bitmap) -> FloatPlane {
    let mut p = FloatPlane::filled(b.width, b.height, 0.0);
    for y in 0..b.height {
        for x in 0..b.width {
            let c = b.rgba(x as i64, y as i64);
            if !(c[3] > 0.001) {
                continue;
            }
            let (r, g, bl) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
            let max_c = smax(smax(r, g), bl);
            let min_c = smin(smin(r, g), bl);
            if !(max_c > 0.001) {
                continue;
            }
            p.values[y * b.width + x] = (max_c - min_c) / max_c;
        }
    }
    p
}

pub fn box_blurred(src: &FloatPlane, radius: i64) -> FloatPlane {
    if radius <= 0 {
        return src.clone();
    }
    let (w, h) = (src.width as i64, src.height as i64);
    let mut horizontal = FloatPlane::filled(src.width, src.height, 0.0);
    let window = (radius * 2 + 1) as f32;
    for y in 0..h {
        let mut sum = 0f32;
        for x in -radius..=radius {
            sum += src.get(x.max(0).min(w - 1), y);
        }
        for x in 0..w {
            horizontal.set(x, y, sum / window);
            let outgoing = (x - radius).max(0).min(w - 1);
            let incoming = (x + radius + 1).max(0).min(w - 1);
            sum += src.get(incoming, y) - src.get(outgoing, y);
        }
    }
    let mut result = FloatPlane::filled(src.width, src.height, 0.0);
    for x in 0..w {
        let mut sum = 0f32;
        for y in -radius..=radius {
            sum += horizontal.get(x, y.max(0).min(h - 1));
        }
        for y in 0..h {
            result.set(x, y, sum / window);
            let outgoing = (y - radius).max(0).min(h - 1);
            let incoming = (y + radius + 1).max(0).min(h - 1);
            sum += horizontal.get(x, incoming) - horizontal.get(x, outgoing);
        }
    }
    result
}

pub fn gradient_magnitude(src: &FloatPlane) -> FloatPlane {
    let mut result = FloatPlane::filled(src.width, src.height, 0.0);
    for y in 0..src.height as i64 {
        for x in 0..src.width as i64 {
            let dx = src.get(x + 1, y) - src.get(x - 1, y);
            let dy = src.get(x, y + 1) - src.get(x, y - 1);
            result.set(x, y, (dx * dx + dy * dy).sqrt() * 0.5);
        }
    }
    result
}

#[derive(Clone, Copy, Default)]
struct Blob {
    weight: f32,
    sum_x: f32,
    sum_y: f32,
    sum_xx: f32,
    sum_yy: f32,
}

impl Blob {
    fn accumulate(&mut self, x: i64, y: i64, score: f32) {
        self.weight += score;
        self.sum_x += x as f32 * score;
        self.sum_y += y as f32 * score;
        self.sum_xx += x as f32 * x as f32 * score;
        self.sum_yy += y as f32 * y as f32 * score;
    }
    fn center_x(&self) -> f32 {
        if self.weight > 0.0 { self.sum_x / self.weight } else { 0.0 }
    }
    fn center_y(&self) -> f32 {
        if self.weight > 0.0 { self.sum_y / self.weight } else { 0.0 }
    }
    fn spread_x(&self) -> f32 {
        if !(self.weight > 0.0) {
            return 0.0;
        }
        let c = self.center_x();
        smax(0.0, self.sum_xx / self.weight - c * c).sqrt()
    }
    fn spread_y(&self) -> f32 {
        if !(self.weight > 0.0) {
            return 0.0;
        }
        let c = self.center_y();
        smax(0.0, self.sum_yy / self.weight - c * c).sqrt()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceLayout {
    pub head: Rect,
    pub eye_left: Rect,
    pub eye_right: Rect,
    pub mouth: Rect,
    pub confidence: f32,
}

pub fn full_body_blend(aspect: f32) -> f32 {
    smoothstep(2.0, 2.4, aspect)
}

fn rect_f(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x: x as f64, y: y as f64, w: w as f64, h: h as f64 }
}

pub fn estimate_layout(bitmap: &Bitmap, mask: &FloatPlane) -> Option<FaceLayout> {
    let (width, height) = (bitmap.width as i64, bitmap.height as i64);
    if !(width > 8 && height > 8) {
        return None;
    }
    let m = |x: i64, y: i64| mask.get(x, y);
    let resolution_scale = smax(1.0, width.max(height) as f32 / 256.0);
    let evidence_area_scale = resolution_scale * resolution_scale;
    let hu = height as usize;
    let mut row_span: Vec<Option<(i64, i64)>> = alloc_filled(hu, None);
    let mut row_width = alloc_filled(hu, 0f32);
    let (mut top_row, mut bottom_row) = (-1i64, -1i64);
    for y in 0..height {
        let (mut min_x, mut max_x, mut coverage) = (i64::MAX, i64::MIN, 0f32);
        for x in 0..width {
            if m(x, y) > 0.5 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                coverage += 1.0;
            }
        }
        if coverage > width as f32 * 0.01 {
            row_span[y as usize] = Some((min_x, max_x));
            row_width[y as usize] = coverage;
            if top_row < 0 {
                top_row = y;
            }
            bottom_row = y;
        }
    }
    if !(top_row >= 0 && bottom_row > top_row + 8) {
        return None;
    }
    let subject_height = bottom_row - top_row;
    let mut smooth = alloc_copy(&row_width);
    for y in 0..height {
        let (mut sum, mut count) = (0f32, 0f32);
        for o in -2..=2 {
            let yy = y + o;
            if yy < 0 || yy >= height {
                continue;
            }
            sum += row_width[yy as usize];
            count += 1.0;
        }
        smooth[y as usize] = sum / smax(1.0, count);
    }
    let mut nonempty: Vec<f32> = alloc_with_capacity((bottom_row - top_row + 1).max(0) as usize);
    for &v in &smooth[top_row as usize..=bottom_row as usize] {
        if v > 0.0 {
            nonempty.push(v);
        }
    }
    nonempty.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let last = (nonempty.len() as i64 - 1).max(0);
    let representative_index = last.min((last as f32 * 0.75) as i64);
    let representative_width = if nonempty.is_empty() { 1.0 } else { nonempty[representative_index as usize] };
    let subject_aspect = subject_height as f32 / smax(1.0, representative_width);
    let fb = full_body_blend(subject_aspect);
    let blend = |c: f32, f: f32| c + (f - c) * fb;
    let neck_search_end = blend(0.60, 0.38);
    let fallback_head = blend(0.45, 0.32);
    let search_top = top_row + (0.15 * subject_height as f32) as i64;
    let search_bottom = top_row + (neck_search_end * subject_height as f32) as i64;
    let mut neck_y = -1i64;
    let mut best_pinch = 0f32;
    let mut max_width_above = 0f32;
    for y in top_row..=search_bottom.min(bottom_row) {
        max_width_above = smax(max_width_above, smooth[y as usize]);
        if y < search_top {
            continue;
        }
        let here = smooth[y as usize];
        if !(here > 0.0 && here < max_width_above * 0.9) {
            continue;
        }
        let flare_end = bottom_row.min(y + (0.2 * subject_height as f32) as i64);
        let mut max_below = 0f32;
        for yy in y..=flare_end {
            max_below = smax(max_below, smooth[yy as usize]);
        }
        let pinch = (max_width_above - here) / max_width_above;
        let flare = (max_below - here) / smax(1.0, max_width_above);
        let score = pinch + flare;
        if flare > 0.08 && score > best_pinch {
            best_pinch = score;
            neck_y = y;
        }
    }
    let mut head_confidence = 0.55f32;
    if neck_y < 0 {
        neck_y = top_row + (fallback_head * subject_height as f32) as i64;
        head_confidence = 0.3;
    }
    let (mut head_min_x, mut head_max_x) = (i64::MAX, i64::MIN);
    for y in top_row..=top_row.max(neck_y) {
        if let Some((lo, hi)) = row_span.get(y as usize).copied().flatten() {
            head_min_x = head_min_x.min(lo);
            head_max_x = head_max_x.max(hi);
        }
    }
    if !(head_max_x > head_min_x) {
        return None;
    }
    let head_rect = Rect { x: head_min_x as f64, y: top_row as f64, w: (head_max_x - head_min_x + 1) as f64, h: (neck_y - top_row) as f64 };
    if !(head_rect.width() > 4.0 && head_rect.height() > 4.0) {
        return None;
    }
    let (mut axis_sum, mut axis_weight) = (0f32, 0f32);
    for y in top_row..=neck_y {
        if let Some((lo, hi)) = row_span.get(y as usize).copied().flatten() {
            let center = (lo + hi) as f32 / 2.0;
            let weight = row_width[y as usize];
            axis_sum += center * weight;
            axis_weight += weight;
        }
    }
    let axis_x = if axis_weight > 0.0 { axis_sum / axis_weight } else { head_rect.mid_x() as f32 };
    let luminance = luminance_plane(bitmap);
    let saturation = saturation_plane(bitmap);
    let edges = gradient_magnitude(&box_blurred(&luminance, 1));
    let feature_score = |x: i64, y: i64| -> f32 {
        if !(m(x, y) > 0.5) {
            return 0.0;
        }
        let contrast = edges.get(x, y);
        let darkness = 1.0 - luminance.get(x, y);
        let vivid = saturation.get(x, y);
        contrast * (0.35 + 0.65 * smax(darkness, vivid))
    };
    let silhouette_h = head_rect.height() as f32;
    let silhouette_w = head_rect.width() as f32;
    let mut feature_h = silhouette_h;
    let mut feature_w = silhouette_w;
    let eye_band_top = (height - 1).min(top_row + (blend(0.40, 0.34) * silhouette_h) as i64);
    let eye_band_bottom = (height - 1).min(top_row + (blend(0.78, 0.70) * silhouette_h) as i64);
    let inset_x = (0.10 * silhouette_w) as i64;
    let column_lo = head_min_x + inset_x;
    let column_hi = column_lo.max(head_max_x - inset_x);
    let mut score_plane = FloatPlane::filled(bitmap.width, bitmap.height, 0.0);
    if eye_band_bottom > eye_band_top {
        for y in eye_band_top..=eye_band_bottom {
            for x in column_lo..=column_hi {
                let s = feature_score(x, y);
                if s > 0.02 {
                    score_plane.set(x, y, s);
                }
            }
        }
    }
    let density = box_blurred(&score_plane, 2i64.max((0.05 * feature_w) as i64));

    let best_pair = || -> Option<((i64, i64), (i64, i64))> {
        if !(eye_band_bottom > eye_band_top) {
            return None;
        }
        let ranked_capacity = ((eye_band_bottom - eye_band_top + 1).max(0) as usize)
            .saturating_mul((column_hi - column_lo + 1).max(0) as usize);
        let mut ranked: Vec<((i64, i64), f32)> = alloc_with_capacity(ranked_capacity);
        for y in eye_band_top..=eye_band_bottom {
            for x in column_lo..=column_hi {
                let v = density.get(x, y);
                if v > 0.0 {
                    ranked.push(((x, y), v));
                }
            }
        }
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        let strongest = *ranked.first()?;
        if !(strongest.1 > 0.0) {
            return None;
        }
        let suppression = smax(2.0, 0.09 * feature_w);
        let mut candidates: Vec<((i64, i64), f32)> = alloc_with_capacity(12);
        for peak in &ranked {
            if !(peak.1 >= strongest.1 * 0.18) {
                break;
            }
            let separate = candidates.iter().all(|e| {
                let dx = (peak.0 .0 - e.0 .0) as f32;
                let dy = (peak.0 .1 - e.0 .1) as f32;
                (dx * dx + dy * dy).sqrt() >= suppression
            });
            if separate {
                candidates.push(*peak);
            }
            if candidates.len() == 12 {
                break;
            }
        }
        if candidates.len() < 2 {
            return None;
        }
        let mut best: Option<(((i64, i64), f32), ((i64, i64), f32))> = None;
        let mut best_score = f32::NEG_INFINITY;
        for i in 0..candidates.len() - 1 {
            for j in i + 1..candidates.len() {
                let (first, second) = (candidates[i], candidates[j]);
                let (left, right) = if first.0 .0 <= second.0 .0 { (first, second) } else { (second, first) };
                let separation = (right.0 .0 - left.0 .0) as f32;
                let vertical = ((right.0 .1 - left.0 .1) as f32).abs();
                if !(separation >= 0.12 * feature_w && separation <= 0.62 * feature_w && vertical <= 0.14 * feature_h) {
                    continue;
                }
                let density_score = (left.1 + right.1) / (2.0 * strongest.1);
                let height_score = 1.0 - vertical / smax(1.0, 0.14 * feature_h);
                let separation_score = 1.0 - smin(1.0, (separation - 0.30 * feature_w).abs() / smax(1.0, 0.24 * feature_w));
                let midpoint = (left.0 .0 + right.0 .0) as f32 / 2.0;
                let axis_score = 1.0 - smin(1.0, (midpoint - axis_x).abs() / smax(1.0, 0.35 * feature_w));
                let score = density_score * 0.45 + height_score * 0.25 + separation_score * 0.15 + axis_score * 0.15;
                if score > best_score {
                    best_score = score;
                    best = Some((left, right));
                }
            }
        }
        best.map(|(l, r)| (l.0, r.0))
    };

    let band_blob = |seed: (i64, i64), bounds: (i64, i64), fw: f32, fh: f32| -> Blob {
        let mut blob = Blob::default();
        let rx = (0.16 * fw) as i64;
        let ry = (0.12 * fh) as i64;
        for y in eye_band_top.max(seed.1 - ry)..=eye_band_bottom.min(seed.1 + ry) {
            let min_x = bounds.0.max(seed.0 - rx);
            let max_x = bounds.1.min(seed.0 + rx);
            if max_x < min_x {
                continue;
            }
            for x in min_x..=max_x {
                let s = feature_score(x, y);
                if s > 0.02 {
                    blob.accumulate(x, y, s);
                }
            }
        }
        blob
    };
    let mut left_blob = Blob::default();
    let mut right_blob = Blob::default();
    let mask_split_x = column_hi.min(column_lo.max(axis_x as i64));
    let mut left_bounds = (column_lo, mask_split_x);
    let mut right_bounds = (column_hi.min(mask_split_x + 1), column_hi);
    let mut found_pair = false;
    if let Some((left_seed, right_seed)) = best_pair() {
        found_pair = true;
        let split_x = (left_seed.0 + right_seed.0) / 2;
        left_bounds = (column_lo, column_lo.max(split_x));
        right_bounds = (column_hi.min(split_x + 1), column_hi);
        left_blob = band_blob(left_seed, left_bounds, feature_w, feature_h);
        right_blob = band_blob(right_seed, right_bounds, feature_w, feature_h);
    } else if eye_band_bottom > eye_band_top {
        for y in eye_band_top..=eye_band_bottom {
            for x in column_lo..=column_hi {
                let s = feature_score(x, y);
                if !(s > 0.02) {
                    continue;
                }
                if (x as f32) < axis_x {
                    left_blob.accumulate(x, y, s);
                } else {
                    right_blob.accumulate(x, y, s);
                }
            }
        }
    }
    let refined = |blob: Blob, rx: f32, ry: f32, bounds: (i64, i64)| -> Blob {
        if !(blob.weight > 0.0) {
            return blob;
        }
        let mut result = Blob::default();
        let min_y = 0i64.max((blob.center_y() - ry) as i64);
        let max_y = (height - 1).min((blob.center_y() + ry) as i64);
        let min_x = bounds.0.max((blob.center_x() - rx) as i64);
        let max_x = bounds.1.min((blob.center_x() + rx) as i64);
        if !(max_y >= min_y && max_x >= min_x) {
            return blob;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let s = feature_score(x, y);
                if s > 0.02 {
                    result.accumulate(x, y, s);
                }
            }
        }
        if result.weight > 0.0 {
            result
        } else {
            blob
        }
    };
    left_blob = refined(left_blob, 0.16 * feature_w, 0.12 * feature_h, left_bounds);
    right_blob = refined(right_blob, 0.16 * feature_w, 0.12 * feature_h, right_bounds);
    let template_eye = |offset: f32, fw: f32, fh: f32| rect_f(axis_x + offset * fw - 0.11 * fw, top_row as f32 + 0.52 * fh, 0.22 * fw, 0.13 * fh);
    let eye_rect = |blob: &Blob, fallback: f32, fw: f32, fh: f32| -> (Rect, f32) {
        let min_width = 0.09 * fw;
        let max_width = 0.24 * fw;
        let normalized = blob.weight / evidence_area_scale;
        if normalized > 0.5 {
            let ew = clamp(blob.spread_x() * 2.8, min_width, max_width);
            let eh = clamp(blob.spread_y() * 2.8, 0.06 * fh, 0.15 * fh);
            return (rect_f(blob.center_x() - ew / 2.0, blob.center_y() - eh / 2.0, ew, eh), smin(1.0, normalized / 8.0));
        }
        (template_eye(fallback, fw, fh), 0.1)
    };
    let (mut eye_left, mut left_conf) = eye_rect(&left_blob, -0.19, feature_w, feature_h);
    let (mut eye_right, mut right_conf) = eye_rect(&right_blob, 0.19, feature_w, feature_h);
    let align = |el: &mut Rect, er: &mut Rect, lc: &mut f32, rc: &mut f32, fh: f32| {
        let mismatch = (el.mid_y() - er.mid_y()).abs();
        if mismatch > (0.14 * fh) as f64 {
            if *lc >= *rc {
                er.y = el.y;
                *rc *= 0.7;
            } else {
                el.y = er.y;
                *lc *= 0.7;
            }
        }
    };
    let plausible = |el: &Rect, er: &Rect, fw: f32| -> bool {
        let separation = er.mid_x() - el.mid_x();
        let overlap = el.intersection(er);
        // Swift's min/max: min(x, y) = y < x ? y : x, max(x, y) = y >= x ? y : x.
        let (area_l, area_r) = (el.width() * el.height(), er.width() * er.height());
        let smaller = if area_r < area_l { area_r } else { area_l };
        let overlap_ratio = if overlap.is_null() || smaller <= 0.0 { 0.0 } else { overlap.width() * overlap.height() / smaller };
        let (wl, wr) = (el.width(), er.width());
        let larger = if wr >= wl { wr } else { wl };
        let narrower = if wr < wl { wr } else { wl };
        let width_ratio = larger / if narrower >= 1.0 { narrower } else { 1.0 };
        separation >= (0.12 * fw) as f64 && separation <= (0.62 * fw) as f64 && overlap_ratio <= 0.08 && width_ratio <= 2.4
    };
    align(&mut eye_left, &mut eye_right, &mut left_conf, &mut right_conf, feature_h);
    let mut pair_ok = plausible(&eye_left, &eye_right, feature_w);
    if pair_ok && found_pair {
        let first_pass = (eye_left, eye_right, left_conf, right_conf);
        let original = (feature_w, feature_h);
        let separation = ((eye_right.mid_x() - eye_left.mid_x()) as f32).abs();
        let inferred = if separation > 0.0 {
            (smin(silhouette_w, separation * 2.6), smin(silhouette_h, separation * 2.8))
        } else {
            (silhouette_w, silhouette_h)
        };
        if inferred.0 < feature_w - 0.5 || inferred.1 < feature_h - 0.5 {
            feature_w = inferred.0;
            feature_h = inferred.1;
            left_blob = refined(left_blob, 0.16 * feature_w, 0.12 * feature_h, left_bounds);
            right_blob = refined(right_blob, 0.16 * feature_w, 0.12 * feature_h, right_bounds);
            (eye_left, left_conf) = eye_rect(&left_blob, -0.19, feature_w, feature_h);
            (eye_right, right_conf) = eye_rect(&right_blob, 0.19, feature_w, feature_h);
            align(&mut eye_left, &mut eye_right, &mut left_conf, &mut right_conf, feature_h);
            pair_ok = plausible(&eye_left, &eye_right, feature_w);
            if !pair_ok {
                feature_w = original.0;
                feature_h = original.1;
                (eye_left, eye_right, left_conf, right_conf) = first_pass;
                pair_ok = true;
            }
        }
    }
    if !pair_ok {
        eye_left = template_eye(-0.19, feature_w, feature_h);
        eye_right = template_eye(0.19, feature_w, feature_h);
        left_conf = smin(left_conf, 0.1);
        right_conf = smin(right_conf, 0.1);
    }
    let eye_conf = (left_conf + right_conf) / 2.0;
    let face_axis_x = if eye_conf > 0.15 { (eye_left.mid_x() + eye_right.mid_x()) as f32 / 2.0 } else { axis_x };
    let eyes_bottom = if eye_right.max_y() >= eye_left.max_y() { eye_right.max_y() } else { eye_left.max_y() };
    let eyes_mid_y = (eye_left.mid_y() + eye_right.mid_y()) as f32 / 2.0;
    let eye_separation = ((eye_right.mid_x() - eye_left.mid_x()) as f32).abs();
    let mouth_offset = clamp(0.52 * eye_separation, 0.07 * feature_h, 0.19 * feature_h);
    let expected_mouth_y = eyes_mid_y + mouth_offset;
    let mouth_radius_y = smax(2.0, 0.055 * feature_h);
    let mouth_top = (height - 1).min((eyes_bottom as i64 + (0.01 * feature_h) as i64).max((expected_mouth_y - mouth_radius_y) as i64));
    let mouth_bottom = (height - 1).min((top_row + (0.88 * feature_h) as i64).min((expected_mouth_y + mouth_radius_y) as i64));
    let mouth_half_span = (0.16 * feature_w) as i64;
    let mouth_x_lo = 0i64.max(face_axis_x as i64 - mouth_half_span);
    let mouth_x_hi = (width - 1).min(face_axis_x as i64 + mouth_half_span);
    let shape_half = mouth_half_span.max((0.40 * feature_w) as i64);
    let shape_lo = 0i64.max(face_axis_x as i64 - shape_half);
    let shape_hi = (width - 1).min(face_axis_x as i64 + shape_half);
    let raw_mouth = |x: i64, y: i64| -> f32 {
        let base = feature_score(x, y);
        let p = bitmap.rgba(x, y);
        let warmth = smax(0.0, p[0] - smax(p[1], p[2]));
        let color = smax(saturation.get(x, y), smin(1.0, warmth * 3.0));
        base * (0.80 + 0.20 * color)
    };
    let mut raw_plane = FloatPlane::filled(bitmap.width, bitmap.height, 0.0);
    let mut mouth_plane = FloatPlane::filled(bitmap.width, bitmap.height, 0.0);
    if mouth_bottom > mouth_top {
        for y in mouth_top..=mouth_bottom {
            for x in shape_lo..=shape_hi {
                let s = raw_mouth(x, y);
                if s > 0.02 {
                    raw_plane.set(x, y, s);
                }
            }
        }
        let broad_start = 4i64.max((0.32 * feature_w) as i64);
        let broad_end = (broad_start + 1).max((0.55 * feature_w) as i64);
        for y in mouth_top..=mouth_bottom {
            let mut x = shape_lo;
            while x <= shape_hi {
                while x <= shape_hi && raw_plane.get(x, y) <= 0.02 {
                    x += 1;
                }
                if x > shape_hi {
                    break;
                }
                let run_start = x;
                while x <= shape_hi && raw_plane.get(x, y) > 0.02 {
                    x += 1;
                }
                let run_end = x - 1;
                let run_length = run_end - run_start + 1;
                let broadness = smoothstep(broad_start as f32, broad_end as f32, run_length as f32);
                let continuity = 1.0 - 0.85 * broadness;
                let c_start = run_start.max(mouth_x_lo);
                let c_end = run_end.min(mouth_x_hi);
                if c_end < c_start {
                    continue;
                }
                for cx in c_start..=c_end {
                    let raw = raw_plane.get(cx, y);
                    let mirrored_x = (2.0 * face_axis_x - cx as f32).round() as i64;
                    let mirrored = if mirrored_x >= shape_lo && mirrored_x <= shape_hi { raw_plane.get(mirrored_x, y) } else { 0.0 };
                    let symmetry = smin(raw, mirrored) / smax(0.0001, smax(raw, mirrored));
                    let symmetry_weight = 0.72 + 0.28 * symmetry;
                    mouth_plane.set(cx, y, raw * continuity * symmetry_weight);
                }
            }
        }
    }
    let mouth_density = box_blurred(&mouth_plane, 1i64.max((0.025 * feature_w) as i64));
    let mut mouth_seed: Option<(i64, i64)> = None;
    let mut best_seed = 0f32;
    if mouth_bottom > mouth_top {
        for y in mouth_top..=mouth_bottom {
            let vertical_prior = 1.0 - smin(1.0, (y as f32 - expected_mouth_y).abs() / mouth_radius_y);
            for x in mouth_x_lo..=mouth_x_hi {
                let axis_prior = 1.0 - smin(1.0, (x as f32 - face_axis_x).abs() / smax(1.0, 0.20 * feature_w));
                let score = mouth_density.get(x, y) * (0.10 + 0.90 * vertical_prior) * (0.45 + 0.55 * axis_prior);
                if score > best_seed {
                    best_seed = score;
                    mouth_seed = Some((x, y));
                }
            }
        }
    }
    let mut mouth_blob = Blob::default();
    if let Some(seed) = mouth_seed {
        let rx = 2i64.max((0.08 * feature_w) as i64);
        let ry = 2i64.max((0.035 * feature_h) as i64);
        for y in mouth_top.max(seed.1 - ry)..=mouth_bottom.min(seed.1 + ry) {
            for x in 0i64.max(seed.0 - rx)..=(width - 1).min(seed.0 + rx) {
                let s = mouth_plane.get(x, y);
                if s > 0.02 {
                    mouth_blob.accumulate(x, y, s);
                }
            }
        }
    }
    let mut mouth_confidence = 0.1f32;
    let fallback_w = 0.12 * feature_w;
    let fallback_h = 0.04 * feature_h;
    let mut mouth_rect = rect_f(face_axis_x - fallback_w / 2.0, expected_mouth_y - fallback_h / 2.0, fallback_w, fallback_h);
    let center_ok = (mouth_blob.center_x() - face_axis_x).abs() <= 0.16 * feature_w
        && (mouth_blob.center_y() - expected_mouth_y).abs() <= mouth_radius_y * 0.85;
    let normalized_mouth = mouth_blob.weight / evidence_area_scale;
    if normalized_mouth > 0.3 && center_ok {
        let mw = clamp(mouth_blob.spread_x() * 2.8, 0.05 * feature_w, 0.15 * feature_w);
        let mh = clamp(mouth_blob.spread_y() * 2.8, 0.02 * feature_h, 0.055 * feature_h);
        mouth_rect = rect_f(mouth_blob.center_x() - mw / 2.0, mouth_blob.center_y() - mh / 2.0, mw, mh);
        mouth_confidence = smin(1.0, normalized_mouth / 5.0);
    }
    let confidence = clamp(head_confidence * (0.5 + 0.35 * eye_conf + 0.15 * mouth_confidence), 0.0, 1.0);
    Some(FaceLayout { head: head_rect, eye_left, eye_right, mouth: mouth_rect, confidence })
}
