// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! DSP metering and window statistics helpers.
//!
//! Direct Rust port of `playback/analysis/DspMath.kt`.

pub const FULL_SCALE_LINEAR: f32 = 1.0;
pub const CLIP_THRESHOLD_LINEAR: f32 = 1.0;
pub const MIN_DBFS: f32 = -120.0;
pub const EQ_Q: f64 = std::f64::consts::SQRT_2;

pub const EQ_FREQUENCIES_HZ: [f64; 15] = [
    25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0,
    10_000.0, 16_000.0,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowStats {
    pub sample_count: u64,
    pub peak_linear: f32,
    pub rms_linear: f32,
    pub dc_offset: f32,
    pub clipped_samples: u64,
}

#[inline]
pub fn amplitude_to_dbfs(linear: f32) -> f32 {
    if !linear.is_finite() || linear <= 0.0 {
        return MIN_DBFS;
    }
    ((20.0 * (linear as f64).log10()) as f32).max(MIN_DBFS)
}

#[inline]
pub fn db_to_gain(gain_db: f64) -> f64 {
    if !gain_db.is_finite() {
        1.0
    } else {
        10.0_f64.powf(gain_db / 20.0)
    }
}

#[inline]
pub fn gain_to_db(gain: f64) -> f64 {
    if !gain.is_finite() || gain <= 0.0 {
        f64::NEG_INFINITY
    } else {
        20.0 * gain.log10()
    }
}

pub fn analyze_window(samples: &[f32]) -> WindowStats {
    if samples.is_empty() {
        return WindowStats {
            sample_count: 0,
            peak_linear: 0.0,
            rms_linear: 0.0,
            dc_offset: 0.0,
            clipped_samples: 0,
        };
    }
    let mut peak = 0.0f32;
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut finite_count = 0u64;
    let mut clips = 0u64;

    for &value in samples {
        if !value.is_finite() {
            clips += 1;
            continue;
        }
        let mag = value.abs();
        if mag > peak {
            peak = mag;
        }
        let vd = value as f64;
        sum += vd;
        sum_sq += vd * vd;
        finite_count += 1;
        if mag >= CLIP_THRESHOLD_LINEAR {
            clips += 1;
        }
    }
    if finite_count == 0 {
        return WindowStats {
            sample_count: samples.len() as u64,
            peak_linear: 0.0,
            rms_linear: 0.0,
            dc_offset: 0.0,
            clipped_samples: clips,
        };
    }
    let count_f = finite_count as f64;
    WindowStats {
        sample_count: samples.len() as u64,
        peak_linear: peak,
        rms_linear: (sum_sq / count_f).sqrt() as f32,
        dc_offset: (sum / count_f) as f32,
        clipped_samples: clips,
    }
}

pub fn apply_gain_db(samples: &[f32], gain_db: f64) -> Vec<f32> {
    let gain = db_to_gain(gain_db) as f32;
    samples
        .iter()
        .map(|&v| if v.is_finite() { v * gain } else { 0.0 })
        .collect()
}

pub fn brick_wall_limit(samples: &[f32], ceiling: f32) -> Vec<f32> {
    let safe_ceiling = if ceiling.is_finite() && ceiling > 0.0 {
        ceiling
    } else {
        FULL_SCALE_LINEAR
    };
    samples
        .iter()
        .map(|&v| {
            if v.is_finite() {
                v.clamp(-safe_ceiling, safe_ceiling)
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metering_and_limiting_handle_non_finite_samples() {
        assert_eq!(amplitude_to_dbfs(0.0), MIN_DBFS);
        assert_eq!(amplitude_to_dbfs(1.0), 0.0);
        assert!((db_to_gain(6.0206) - 2.0).abs() < 0.001);
        assert_eq!(gain_to_db(0.0), f64::NEG_INFINITY);

        let stats = analyze_window(&[0.5, -0.5, f32::NAN, 1.2]);
        assert_eq!(stats.sample_count, 4);
        assert_eq!(stats.clipped_samples, 2);
        assert_eq!(stats.peak_linear, 1.2);

        let limited = brick_wall_limit(&[2.0, -2.0, f32::INFINITY, 0.25], 0.9);
        assert_eq!(limited, vec![0.9, -0.9, 0.0, 0.25]);
    }
}
