// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Per-deck sweeping Butterworth DJ EQ stage for AutoMix.
//!
//! Direct Rust port of `playback/automix/engine/DeckEqStage.kt`.

use std::f64::consts::{PI, SQRT_2};

const BASS_OPEN_HZ: f64 = 10.0;
const BASS_CUT_HZ: f64 = 150.0;
const TREBLE_OPEN_HZ: f64 = 20_000.0;
const TREBLE_CUT_HZ: f64 = 2_500.0;
const ENGAGE_MS: f32 = 20.0;
const COEFFICIENT_BLOCK: usize = 32;
const MAX_MEDIA_US: i64 = 6 * 3_600_000_000;

#[derive(Debug, Clone, Copy)]
pub struct EqAutomation {
    pub at_us: i64,
    pub from: f32,
    pub to: f32,
    pub ramp_us: i64,
}

impl EqAutomation {
    #[inline]
    pub fn level_at(self, time_us: i64) -> f32 {
        if time_us <= self.at_us {
            self.from
        } else if time_us >= self.at_us + self.ramp_us {
            self.to
        } else {
            let denom = self.ramp_us.max(1) as f32;
            self.from + (self.to - self.from) * ((time_us - self.at_us) as f32 / denom)
        }
    }

    #[inline]
    pub fn settles_open(self) -> bool {
        self.to >= 1.0
    }
}

struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    tuned_hz: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Biquad {
    fn new() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            tuned_hz: f64::NAN,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn invalidate(&mut self) {
        self.tuned_hz = f64::NAN;
    }

    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    fn tune(&mut self, sample_rate: i32, cutoff_hz: f64, high_pass: bool) {
        let hz = cutoff_hz.min((sample_rate as f64) * 0.45);
        if hz == self.tuned_hz {
            return;
        }
        self.tuned_hz = hz;
        let w0 = 2.0 * PI * hz / (sample_rate as f64);
        let alpha = w0.sin() / SQRT_2;
        let cos_w0 = w0.cos();
        let a0 = 1.0 + alpha;
        if high_pass {
            self.b0 = (1.0 + cos_w0) * 0.5 / a0;
            self.b1 = -(1.0 + cos_w0) / a0;
        } else {
            self.b0 = (1.0 - cos_w0) * 0.5 / a0;
            self.b1 = (1.0 - cos_w0) / a0;
        }
        self.b2 = self.b0;
        self.a1 = -2.0 * cos_w0 / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    fn process(&mut self, channel: usize, x: f64) -> f64 {
        let y = self.b0 * x + self.z1[channel];
        self.z1[channel] = self.b1 * x - self.a1 * y + self.z2[channel];
        self.z2[channel] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct DeckEqStage {
    bass: Option<EqAutomation>,
    treble: Option<EqAutomation>,
    bass_level: f32,
    treble_level: f32,
    engagement: f32,
    rate: i32,
    high_pass: Biquad,
    low_pass: Biquad,
}

impl Default for DeckEqStage {
    fn default() -> Self {
        Self::new()
    }
}

impl DeckEqStage {
    pub fn new() -> Self {
        Self {
            bass: None,
            treble: None,
            bass_level: 1.0,
            treble_level: 1.0,
            engagement: 0.0,
            rate: 0,
            high_pass: Biquad::new(),
            low_pass: Biquad::new(),
        }
    }

    pub fn schedule(&mut self, bass: Option<EqAutomation>, treble: Option<EqAutomation>) {
        self.bass = bass;
        self.treble = treble;
    }

    pub fn restore(&mut self, media_us: i64, ramp_us: i64) {
        self.bass = Some(EqAutomation {
            at_us: media_us,
            from: self.bass_level,
            to: 1.0,
            ramp_us,
        });
        self.treble = Some(EqAutomation {
            at_us: media_us,
            from: self.treble_level,
            to: 1.0,
            ramp_us,
        });
    }

    pub fn clear(&mut self) {
        self.bass = None;
        self.treble = None;
        self.bass_level = 1.0;
        self.treble_level = 1.0;
        self.engagement = 0.0;
    }

    pub fn reset_filter(&mut self) {
        self.high_pass.reset();
        self.low_pass.reset();
    }

    #[inline]
    pub fn is_idle(&self) -> bool {
        self.bass.is_none() && self.treble.is_none()
    }

    fn needs_filter(automation: Option<EqAutomation>, level: f32, time_us: i64) -> bool {
        let Some(auto) = automation else {
            return false;
        };
        if level < 1.0 {
            return true;
        }
        !auto.settles_open() && time_us >= auto.at_us
    }

    /// Processes interleaved `f32` PCM in place; returns `true` if active.
    pub fn process(
        &mut self,
        samples: &mut [f32],
        channel_count: usize,
        sample_rate: i32,
        media_us: i64,
    ) -> bool {
        if self.is_idle() {
            return false;
        }
        if !(1..=2).contains(&channel_count)
            || sample_rate <= 0
            || !(0..=MAX_MEDIA_US).contains(&media_us)
        {
            return false;
        }
        if sample_rate != self.rate {
            self.rate = sample_rate;
            self.high_pass.invalidate();
            self.low_pass.invalidate();
            self.reset_filter();
        }
        let frames = samples.len() / channel_count;
        let us_per_frame = 1_000_000.0 / (sample_rate as f64);
        let engage_step = 1.0 / (ENGAGE_MS * (sample_rate as f32) / 1000.0);

        for frame in 0..frames {
            let time_us = media_us + ((frame as f64) * us_per_frame) as i64;
            let bass_now = self.bass.map_or(1.0, |b| b.level_at(time_us));
            let treble_now = self.treble.map_or(1.0, |t| t.level_at(time_us));
            let wanted = if Self::needs_filter(self.bass, bass_now, time_us)
                || Self::needs_filter(self.treble, treble_now, time_us)
            {
                1.0
            } else {
                0.0
            };
            self.engagement = if wanted > self.engagement {
                wanted.min(self.engagement + engage_step)
            } else {
                wanted.max(self.engagement - engage_step)
            };
            if frame % COEFFICIENT_BLOCK == 0 {
                let bass_hz = BASS_OPEN_HZ * (BASS_CUT_HZ / BASS_OPEN_HZ).powf(1.0 - bass_now as f64);
                let treble_hz =
                    TREBLE_OPEN_HZ * (TREBLE_CUT_HZ / TREBLE_OPEN_HZ).powf(1.0 - treble_now as f64);
                self.high_pass.tune(sample_rate, bass_hz, true);
                self.low_pass.tune(sample_rate, treble_hz, false);
            }
            for ch in 0..channel_count {
                let idx = frame * channel_count + ch;
                let x = samples[idx] as f64;
                let hp = self.high_pass.process(ch, x);
                let y = self.low_pass.process(ch, hp);
                if self.engagement > 0.0 {
                    samples[idx] = (x + (self.engagement as f64) * (y - x)) as f32;
                }
            }
        }

        let end_us = media_us + ((frames as f64) * us_per_frame) as i64;
        self.bass_level = self.bass.map_or(1.0, |b| b.level_at(end_us));
        self.treble_level = self.treble.map_or(1.0, |t| t.level_at(end_us));
        let bass_settled = self
            .bass
            .is_none_or(|b| b.settles_open() && end_us >= b.at_us + b.ramp_us);
        let treble_settled = self
            .treble
            .is_none_or(|t| t.settles_open() && end_us >= t.at_us + t.ramp_us);
        if bass_settled && treble_settled && self.engagement == 0.0 {
            self.bass = None;
            self.treble = None;
            self.reset_filter();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_is_bit_exact_and_bass_cut_attenuates_low_end() {
        let mut stage = DeckEqStage::new();
        let mut buf = [0.25f32, -0.25, 0.5, -0.5];
        let orig = buf;
        assert!(!stage.process(&mut buf, 2, 48_000, 0));
        assert_eq!(buf, orig);

        stage.schedule(
            Some(EqAutomation {
                at_us: 0,
                from: 0.0,
                to: 0.0,
                ramp_us: 1,
            }),
            None,
        );
        let sr = 48_000;
        let frames = 4800; // 100 ms
        let mut sine = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = (2.0 * PI * 50.0 * i as f64 / sr as f64).sin() as f32 * 0.5;
            sine[i * 2] = v;
            sine[i * 2 + 1] = v;
        }
        assert!(stage.process(&mut sine, 2, sr, 0));
        let tail_peak = sine[frames..]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(tail_peak < 0.15, "expected attenuated 50 Hz, got {tail_peak}");
    }
}
