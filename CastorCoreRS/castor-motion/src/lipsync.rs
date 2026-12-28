//! Port of the portable (non-Accelerate) path of `LipSyncAnalyzer.analyze`
//! and of `LipSyncTimeline.analyze` (ArilsMotion/Audio).

use crate::core::{clamp, smax};

pub const WINDOW_SIZE: usize = 1024;

/// Twiddles and window for the 1024-point transform, made once.
struct Tables {
    hann: [f32; WINDOW_SIZE],
    cos: [f32; WINDOW_SIZE / 2],
    sin: [f32; WINDOW_SIZE / 2],
}

fn tables() -> &'static Tables {
    static TABLES: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let turn = |i: usize| 2.0 * std::f64::consts::PI * i as f64 / WINDOW_SIZE as f64;
        Tables {
            hann: std::array::from_fn(|i| (0.5 * (1.0 - turn(i).cos())) as f32),
            cos: std::array::from_fn(|i| turn(i).cos() as f32),
            sin: std::array::from_fn(|i| (-turn(i).sin()) as f32),
        }
    })
}

/// In-place radix-2 transform of the windowed samples: (real, imaginary).
fn transform(window: &[f32]) -> ([f32; WINDOW_SIZE], [f32; WINDOW_SIZE]) {
    let t = tables();
    let (mut re, mut im) = ([0f32; WINDOW_SIZE], [0f32; WINDOW_SIZE]);
    let bits = WINDOW_SIZE.trailing_zeros();
    for i in 0..WINDOW_SIZE {
        re[i.reverse_bits() >> (usize::BITS - bits)] = window[i] * t.hann[i];
    }
    let mut size = 2;
    while size <= WINDOW_SIZE {
        let (half, step) = (size / 2, WINDOW_SIZE / size);
        for start in (0..WINDOW_SIZE).step_by(size) {
            for k in 0..half {
                let (c, s) = (t.cos[k * step], t.sin[k * step]);
                let (a, b) = (start + k, start + k + half);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - x;
                im[b] = im[a] - y;
                re[a] += x;
                im[a] += y;
            }
        }
        size *= 2;
    }
    (re, im)
}

/// `LipSyncAnalyzer.recentDecibels` without Accelerate.
pub fn recent_decibels(window: &[f32]) -> f32 {
    let recent = &window[window.len().saturating_sub(WINDOW_SIZE / 4)..];
    let mut sum = 0f32;
    for &x in recent {
        sum += x * x;
    }
    let mean_square = sum / recent.len().max(1) as f32;
    20.0 * smax(mean_square.sqrt(), 1e-6).log10()
}

/// `LipSyncAnalyzer.analyze` (portable path): (open, form).
pub fn analyze(window: &[f32], sample_rate: f64) -> (f32, f32) {
    let decibels = recent_decibels(window);
    let open = clamp((decibels + 42.0) / 28.0, 0.0, 1.0);
    if !(sample_rate.is_finite() && sample_rate > 0.0) {
        return (open, 0.0);
    }
    let mut form = 0f32;
    if open > 0.02 {
        let bin_width = sample_rate / WINDOW_SIZE as f64;
        let (re, im) = transform(window);
        let band = |low: f64, high: f64| -> f32 {
            let first = ((low / bin_width) as i64).max(1);
            let last = ((WINDOW_SIZE / 2 - 1) as i64).min((high / bin_width) as i64);
            if last < first {
                return 0.0;
            }
            let mut energy = 0f32;
            for bin in first..=last {
                energy += re[bin as usize] * re[bin as usize] + im[bin as usize] * im[bin as usize];
            }
            energy
        };
        let low_band = band(100.0, 800.0);
        let high_band = band(1500.0, 5000.0);
        let total = low_band + high_band;
        if total > 1e-9 {
            form = clamp((high_band - low_band) / total * 1.6, -1.0, 1.0);
        }
    }
    (open, form)
}

/// `LipSyncTimeline.analyze`: one (open, form) per frame.
pub fn timeline(samples: &[f32], sample_rate: f64, frame_rate: f64) -> Vec<(f32, f32)> {
    if samples.is_empty() || !sample_rate.is_finite() || !(sample_rate > 0.0) || !(frame_rate > 0.0) {
        return Vec::new();
    }
    let frame_count = (samples.len() as f64 / sample_rate * frame_rate).ceil() as usize;
    let half = ((0.01 * sample_rate) as i64).max(1);
    let mut decibels = vec![-120f32; frame_count];
    let mut forms = vec![0f32; frame_count];
    for index in 0..frame_count {
        let center = (index as f64 / frame_rate * sample_rate) as i64;
        let lower = (center - half).max(0);
        let upper = (samples.len() as i64).min(center + half);
        if upper > lower {
            let mut sum = 0f32;
            for &s in &samples[lower as usize..upper as usize] {
                sum += s * s;
            }
            decibels[index] = 20.0 * smax((sum / (upper - lower) as f32).sqrt(), 1e-6).log10();
        }
        let mut window = vec![0f32; WINDOW_SIZE];
        let start = center - (WINDOW_SIZE / 2) as i64;
        for offset in 0..WINDOW_SIZE {
            let source = start + offset as i64;
            if source >= 0 && (source as usize) < samples.len() {
                let value = samples[source as usize];
                window[offset] = if value.is_finite() { value } else { 0.0 };
            }
        }
        forms[index] = analyze(&window, sample_rate).1;
    }
    let mut voiced: Vec<f32> = decibels.iter().copied().filter(|&d| d > -60.0).collect();
    if voiced.is_empty() {
        return vec![(0.0, 0.0); frame_count];
    }
    voiced.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let peak = voiced[(voiced.len() - 1).min((voiced.len() as f64 * 0.95) as usize)];
    let floor = peak - 28.0;
    let mut open: Vec<f32> = decibels.iter().map(|&d| clamp((d - floor) / 24.0, 0.0, 1.0)).collect();
    if open.len() > 2 {
        let raw = open.clone();
        for i in 1..raw.len() - 1 {
            open[i] = 0.25 * raw[i - 1] + 0.5 * raw[i] + 0.25 * raw[i + 1];
        }
    }
    let quiet: Vec<bool> = decibels.iter().map(|&d| d < peak - 30.0).collect();
    let mut index = 0;
    while index < frame_count {
        if !quiet[index] {
            index += 1;
            continue;
        }
        let mut end = index;
        while end < frame_count && quiet[end] {
            end += 1;
        }
        let length = end - index;
        let inside_speech = index > 0 && end < frame_count;
        if inside_speech && length >= 2 {
            for closed in index.saturating_sub(1)..end {
                open[closed] = 0.0;
            }
        }
        index = end;
    }
    open.iter().zip(&forms).map(|(&o, &f)| (o, if o > 0.02 { f } else { 0.0 })).collect()
}
