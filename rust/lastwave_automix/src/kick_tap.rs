// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Live kick-onset detector and beat-grid offset estimator.
//!
//! Direct Rust port of `playback/automix/engine/KickTap.kt`.

use std::f64::consts::PI;

use crate::track_analyzer::BeatGrid;

const CAPACITY: usize = 64;
const LOW_PASS_HZ: f64 = 150.0;
const BLOCK_MS: i32 = 5;
const FAST_MS: f64 = 10.0;
const SLOW_MS: f64 = 300.0;
const ONSET_RATIO: f64 = 2.5;
const MIN_ENERGY: f64 = 1e-5;
const REFRACTORY_US: i64 = 150_000;

const MIN_KICKS: usize = 4;
const RECENT_KICKS: usize = 16;

pub struct KickTap {
    enabled: bool,
    onsets: [i64; CAPACITY],
    count: usize,
    rate: i32,
    low_pass_coeff: f64,
    low_passed: f64,
    block_energy: f64,
    block_fill: i32,
    block_size: i32,
    fast: f64,
    slow: f64,
    fast_decay: f64,
    slow_decay: f64,
    last_onset_us: i64,
    warmup_blocks: i32,
    block_start_us: i64,
}

impl Default for KickTap {
    fn default() -> Self {
        Self::new()
    }
}

impl KickTap {
    pub fn new() -> Self {
        Self {
            enabled: false,
            onsets: [0; CAPACITY],
            count: 0,
            rate: 0,
            low_pass_coeff: 0.0,
            low_passed: 0.0,
            block_energy: 0.0,
            block_fill: 0,
            block_size: 1,
            fast: 0.0,
            slow: 0.0,
            fast_decay: 0.0,
            slow_decay: 0.0,
            last_onset_us: i64::MIN,
            warmup_blocks: 0,
            block_start_us: 0,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled && !self.enabled {
            self.count = 0;
        }
        self.enabled = enabled;
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn reset(&mut self) {
        self.low_passed = 0.0;
        self.block_energy = 0.0;
        self.block_fill = 0;
        self.fast = 0.0;
        self.slow = 0.0;
        self.last_onset_us = i64::MIN;
        self.warmup_blocks = (SLOW_MS / (BLOCK_MS as f64)) as i32;
    }

    pub fn onsets_since(&self, since_us: i64) -> Vec<i64> {
        let available = self.count.min(CAPACITY);
        let mut out = Vec::with_capacity(available);
        for i in (self.count - available)..self.count {
            let value = self.onsets[i % CAPACITY];
            if value >= since_us {
                out.push(value);
            }
        }
        out
    }

    fn configure(&mut self, sample_rate: i32) {
        self.rate = sample_rate;
        self.low_pass_coeff = 1.0 - (-2.0 * PI * LOW_PASS_HZ / (sample_rate as f64)).exp();
        self.block_size = (sample_rate * BLOCK_MS / 1000).max(1);
        self.fast_decay = (-(BLOCK_MS as f64) / FAST_MS).exp();
        self.slow_decay = (-(BLOCK_MS as f64) / SLOW_MS).exp();
        self.reset();
    }

    pub fn process(&mut self, samples: &[f32], channel_count: usize, sample_rate: i32, media_us: i64) {
        if !self.enabled || !(1..=2).contains(&channel_count) || sample_rate <= 0 || media_us < 0 {
            return;
        }
        if sample_rate != self.rate {
            self.configure(sample_rate);
        }
        let frames = samples.len() / channel_count;
        for frame in 0..frames {
            let mut mono = 0.0;
            for ch in 0..channel_count {
                mono += samples[frame * channel_count + ch] as f64;
            }
            mono /= channel_count as f64;
            self.low_passed += self.low_pass_coeff * (mono - self.low_passed);
            if self.block_fill == 0 {
                self.block_start_us =
                    media_us + (frame as i64) * 1_000_000 / (sample_rate as i64);
            }
            self.block_energy += self.low_passed * self.low_passed;
            self.block_fill += 1;
            if self.block_fill == self.block_size {
                self.close_block();
            }
        }
    }

    fn close_block(&mut self) {
        let energy = self.block_energy / (self.block_size as f64);
        self.block_energy = 0.0;
        self.block_fill = 0;
        self.fast = self.fast * self.fast_decay + energy * (1.0 - self.fast_decay);
        let rising = self.fast > self.slow * ONSET_RATIO && self.fast > MIN_ENERGY;
        self.slow = self.slow * self.slow_decay + energy * (1.0 - self.slow_decay);
        if self.warmup_blocks > 0 {
            self.warmup_blocks -= 1;
            return;
        }
        if rising
            && (self.last_onset_us == i64::MIN
                || self.block_start_us - self.last_onset_us > REFRACTORY_US)
        {
            self.last_onset_us = self.block_start_us;
            let idx = self.count;
            self.count += 1;
            self.onsets[idx % CAPACITY] = self.block_start_us;
        }
    }
}

/// Median offset (ms, within half a beat) of the latest kicks from their
/// nearest grid beats, or `None` if too few or spread > beat / 8.
pub fn kick_timing_offset_ms(onsets_us: &[i64], grid: &BeatGrid) -> Option<f64> {
    if onsets_us.len() < MIN_KICKS || grid.bpm <= 0.0 {
        return None;
    }
    let beat = grid.beat_ms();
    let start = onsets_us.len().saturating_sub(RECENT_KICKS);
    let mut offsets: Vec<f64> = onsets_us[start..]
        .iter()
        .map(|&us| {
            let raw = ((us as f64) / 1000.0 - grid.downbeat_ms) % beat;
            let wrapped = (raw + beat) % beat;
            if wrapped > beat / 2.0 {
                wrapped - beat
            } else {
                wrapped
            }
        })
        .collect();
    offsets.sort_by(|a, b| a.total_cmp(b));
    let median = offsets[offsets.len() / 2];
    let mut deviations: Vec<f64> = offsets.iter().map(|&x| (x - median).abs()).collect();
    deviations.sort_by(|a, b| a.total_cmp(b));
    let spread = deviations[deviations.len() / 2];
    if spread <= beat / 8.0 {
        Some(median)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_estimator_recovers_consistent_shift() {
        let grid = BeatGrid {
            bpm: 120.0,
            downbeat_ms: 0.0,
            confidence: 0.9,
            bar_confidence: 0.8,
        };
        // 500 ms beats shifted +25 ms.
        let kicks = [25_000i64, 525_000, 1_025_000, 1_525_000];
        let offset = kick_timing_offset_ms(&kicks, &grid).unwrap();
        assert!((offset - 25.0).abs() < 1e-6);

        // Scattered kicks produce None.
        assert!(kick_timing_offset_ms(&[0, 500_000, 1_200_000, 1_750_000], &grid).is_none());
    }
}
