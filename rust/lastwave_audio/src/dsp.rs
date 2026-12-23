// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Master DSP processor: integrated ParametricEq, 15-band graphic EQ with
//! automatic headroom preamp, Studio Master Clarity 8-stage chain, stereo
//! widening / mono-bass, harmonic air exciter, DC blocker, soft-knee
//! saturation, and envelope limiter.
//!
//! Direct Rust port of `app/src/main/cpp/DspProcessor.{h,cpp}`.
//!
//! Unlike the raw-pointer C++ registry, the process-wide broadcast registry
//! holds `Weak<ControlState>` handles, eliminating any possibility of
//! use-after-free when broadcasts race instance destruction.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::parametric_eq::ParametricEq;

pub const EQUALIZER_BAND_COUNT: usize = 15;
pub const CLARITY_TRIM_COUNT: usize = 8;

pub const CLARITY_PRESET_REFERENCE: i32 = 0;
pub const CLARITY_PRESET_SPEAKER: i32 = 1;
pub const CLARITY_PRESET_HEADPHONE: i32 = 2;
pub const CLARITY_PRESET_DAC: i32 = 3;

const EQ_FREQUENCIES_HZ: [f64; EQUALIZER_BAND_COUNT] = [
    25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0,
    10_000.0, 16_000.0,
];
const EQ_COEFFICIENT_INTERVAL_FRAMES: i32 = 128;
const EQ_HEADROOM_INTERVAL_FRAMES: i32 = 1024;
const EQ_Q: f64 = std::f64::consts::SQRT_2;
const OUTPUT_CEILING: f32 = 0.944_060_86;
const SOFT_KNEE_THRESHOLD: f32 = 0.841_395_14;
const EQ_PRE_LIMITER_BOOST_DB: f32 = 1.0;
const CLARITY_MAKEUP_GAIN: f32 = 1.04;
const CLARITY_STEREO_WIDTH: f32 = 1.22;
const AIR_EXCITER_AMOUNT: f32 = 0.18;

const CLARITY_BASS_GAIN_DB: f64 = 3.2;
const CLARITY_LOW_MID_GAIN_DB: f64 = -3.0;
const CLARITY_BOXINESS_GAIN_DB: f64 = -1.4;
const CLARITY_PRESENCE_GAIN_DB: f64 = 3.8;
const CLARITY_AIR_GAIN_DB: f64 = 4.8;
const CLARITY_TRIM_MIN_DB: f32 = -12.0;
const CLARITY_TRIM_MAX_DB: f32 = 12.0;

const CLARITY_PRESET_REFERENCE_TRIMS: [f32; CLARITY_TRIM_COUNT] = [0.0; CLARITY_TRIM_COUNT];
const CLARITY_PRESET_SPEAKER_TRIMS: [f32; CLARITY_TRIM_COUNT] =
    [0.0, -1.5, 0.0, 0.0, 0.0, -0.5, 0.0, 0.0];
const CLARITY_PRESET_HEADPHONE_TRIMS: [f32; CLARITY_TRIM_COUNT] =
    [0.0, -0.5, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0];
const CLARITY_PRESET_DAC_TRIMS: [f32; CLARITY_TRIM_COUNT] =
    [0.0, 0.0, 0.0, 0.0, 0.0, -1.5, 0.0, -1.0];

struct AtomicF32(AtomicU32);

impl AtomicF32 {
    const fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    #[inline]
    fn load(&self, ordering: Ordering) -> f32 {
        f32::from_bits(self.0.load(ordering))
    }

    #[inline]
    fn store(&self, value: f32, ordering: Ordering) {
        self.0.store(value.to_bits(), ordering);
    }
}

#[inline]
fn safe_frequency(sample_rate: f64, frequency: f64) -> f64 {
    frequency.clamp(1.0, sample_rate * 0.45)
}

#[inline]
fn sanitized_clarity_trim(trim_db: f32) -> f32 {
    if !trim_db.is_finite() {
        0.0
    } else {
        trim_db.clamp(CLARITY_TRIM_MIN_DB, CLARITY_TRIM_MAX_DB)
    }
}

#[inline]
fn clarity_trim_linear_gain(trim_db: f32) -> f32 {
    if trim_db == 0.0 {
        1.0
    } else {
        10.0_f32.powf(trim_db / 20.0)
    }
}

#[inline]
fn soft_saturate(x: f32) -> f32 {
    let abs_x = x.abs();
    if abs_x <= SOFT_KNEE_THRESHOLD {
        return x;
    }
    let range = OUTPUT_CEILING - SOFT_KNEE_THRESHOLD;
    let excess = abs_x - SOFT_KNEE_THRESHOLD;
    let saturated = SOFT_KNEE_THRESHOLD + range * (excess / range).tanh();
    if x >= 0.0 {
        saturated
    } else {
        -saturated
    }
}

struct ControlState {
    target_enabled: AtomicBool,
    bit_perfect_enabled: AtomicBool,
    peak_protection_enabled: AtomicBool,
    target_eq_enabled: AtomicBool,
    target_eq_revision: AtomicU32,
    target_eq_gains_db: [AtomicF32; EQUALIZER_BAND_COUNT],
    target_clarity_wet: AtomicF32,
    target_clarity_trims_db: [AtomicF32; CLARITY_TRIM_COUNT],
    atmos_bypass_enabled: AtomicBool,
}

impl ControlState {
    fn new() -> Self {
        Self {
            target_enabled: AtomicBool::new(false),
            bit_perfect_enabled: AtomicBool::new(false),
            peak_protection_enabled: AtomicBool::new(false),
            target_eq_enabled: AtomicBool::new(false),
            target_eq_revision: AtomicU32::new(0),
            target_eq_gains_db: [const { AtomicF32::new(0.0) }; EQUALIZER_BAND_COUNT],
            target_clarity_wet: AtomicF32::new(1.0),
            target_clarity_trims_db: [const { AtomicF32::new(0.0) }; CLARITY_TRIM_COUNT],
            atmos_bypass_enabled: AtomicBool::new(false),
        }
    }

    fn set_clarity_wet(&self, wet: f32) {
        let safe = if wet.is_finite() { wet } else { 1.0 };
        self.target_clarity_wet
            .store(safe.clamp(0.0, 1.0), Ordering::Release);
    }

    fn set_clarity_trims(&self, trims_db: &[f32]) {
        if trims_db.len() != CLARITY_TRIM_COUNT {
            return;
        }
        for (slot, &trim) in self.target_clarity_trims_db.iter().zip(trims_db) {
            slot.store(sanitized_clarity_trim(trim), Ordering::Release);
        }
    }

    fn set_clarity_preset(&self, preset: i32) {
        let trims = match preset {
            CLARITY_PRESET_REFERENCE => &CLARITY_PRESET_REFERENCE_TRIMS,
            CLARITY_PRESET_SPEAKER => &CLARITY_PRESET_SPEAKER_TRIMS,
            CLARITY_PRESET_HEADPHONE => &CLARITY_PRESET_HEADPHONE_TRIMS,
            CLARITY_PRESET_DAC => &CLARITY_PRESET_DAC_TRIMS,
            _ => return,
        };
        self.set_clarity_trims(trims);
    }

    fn set_clarity_atmos_bypass(&self, bypass: bool) {
        self.atmos_bypass_enabled.store(bypass, Ordering::Release);
    }
}

fn clarity_registry() -> &'static Mutex<Vec<Weak<ControlState>>> {
    static REGISTRY: OnceLock<Mutex<Vec<Weak<ControlState>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

fn with_live_controls(mut f: impl FnMut(&ControlState)) {
    let mut reg = clarity_registry().lock().unwrap_or_else(|e| e.into_inner());
    reg.retain(|weak| {
        if let Some(ctrl) = weak.upgrade() {
            f(&ctrl);
            true
        } else {
            false
        }
    });
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }
}

impl Biquad {
    fn high_pass(sample_rate: f64, frequency: f64, q: f64) -> Self {
        let omega = 2.0 * PI * safe_frequency(sample_rate, frequency) / sample_rate;
        let cosine = omega.cos();
        let alpha = omega.sin() / (2.0 * q.max(0.01));
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + cosine) * 0.5) / a0;
        Self {
            b0,
            b1: -(1.0 + cosine) / a0,
            b2: b0,
            a1: (-2.0 * cosine) / a0,
            a2: (1.0 - alpha) / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn peaking(sample_rate: f64, frequency: f64, q: f64, gain_db: f64) -> Self {
        let omega = 2.0 * PI * safe_frequency(sample_rate, frequency) / sample_rate;
        let cosine = omega.cos();
        let alpha = omega.sin() / (2.0 * q.max(0.01));
        let amplitude = 10.0_f64.powf(gain_db / 40.0);
        let a0 = 1.0 + alpha / amplitude;
        let b1 = (-2.0 * cosine) / a0;
        Self {
            b0: (1.0 + alpha * amplitude) / a0,
            b1,
            b2: (1.0 - alpha * amplitude) / a0,
            a1: b1,
            a2: (1.0 - alpha / amplitude) / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn high_shelf(sample_rate: f64, frequency: f64, slope: f64, gain_db: f64) -> Self {
        let omega = 2.0 * PI * safe_frequency(sample_rate, frequency) / sample_rate;
        let cosine = omega.cos();
        let sine = omega.sin();
        let amplitude = 10.0_f64.powf(gain_db / 40.0);
        let safe_slope = slope.clamp(0.1, 1.0);
        let alpha = (sine * 0.5)
            * ((amplitude + 1.0 / amplitude) * (1.0 / safe_slope - 1.0) + 2.0).sqrt();
        let beta = 2.0 * amplitude.sqrt() * alpha;
        let a0 = (amplitude + 1.0) - (amplitude - 1.0) * cosine + beta;
        Self {
            b0: amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine + beta) / a0,
            b1: -2.0 * amplitude * ((amplitude - 1.0) + (amplitude + 1.0) * cosine) / a0,
            b2: amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine - beta) / a0,
            a1: 2.0 * ((amplitude - 1.0) - (amplitude + 1.0) * cosine) / a0,
            a2: ((amplitude + 1.0) - (amplitude - 1.0) * cosine - beta) / a0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn set_peaking(&mut self, sample_rate: f64, frequency: f64, q: f64, gain_db: f64) {
        let c = Self::peaking(sample_rate, frequency, q, gain_db);
        self.b0 = c.b0;
        self.b1 = c.b1;
        self.b2 = c.b2;
        self.a1 = c.a1;
        self.a2 = c.a2;
    }

    fn set_high_shelf(&mut self, sample_rate: f64, frequency: f64, slope: f64, gain_db: f64) {
        let c = Self::high_shelf(sample_rate, frequency, slope, gain_db);
        self.b0 = c.b0;
        self.b1 = c.b1;
        self.b2 = c.b2;
        self.a1 = c.a1;
        self.a2 = c.a2;
    }

    #[inline]
    fn tick(&mut self, input: f32, channel: usize) -> f32 {
        let value = input as f64;
        let output = self.b0 * value + self.z1[channel];
        self.z1[channel] = self.b1 * value - self.a1 * output + self.z2[channel];
        self.z2[channel] = self.b2 * value - self.a2 * output;
        output as f32
    }

    #[inline]
    fn settle(&mut self) {
        for ch in 0..2 {
            if !self.z1[ch].is_finite() || !self.z2[ch].is_finite() {
                self.z1[ch] = 0.0;
                self.z2[ch] = 0.0;
            }
            if self.z1[ch].abs() < 1.0e-20 {
                self.z1[ch] = 0.0;
            }
            if self.z2[ch].abs() < 1.0e-20 {
                self.z2[ch] = 0.0;
            }
        }
    }

    fn magnitude(&self, sample_rate: f64, frequency: f64) -> f64 {
        let omega = 2.0 * PI * safe_frequency(sample_rate, frequency) / sample_rate;
        let cos1 = omega.cos();
        let sin1 = omega.sin();
        let cos2 = (2.0 * omega).cos();
        let sin2 = (2.0 * omega).sin();
        let nr = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let ni = -self.b1 * sin1 - self.b2 * sin2;
        let dr = 1.0 + self.a1 * cos1 + self.a2 * cos2;
        let di = -self.a1 * sin1 - self.a2 * sin2;
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1.0e-24)).sqrt()
    }

    #[inline]
    fn clear(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }
}

struct Crossfeed {
    a0_low: f64,
    b1_low: f64,
    a0_high: f64,
    a1_high: f64,
    b1_high: f64,
    gain: f64,
    low: [f64; 2],
    high: [f64; 2],
    previous_input: [f64; 2],
}

impl Default for Crossfeed {
    fn default() -> Self {
        Self {
            a0_low: 0.0,
            b1_low: 0.0,
            a0_high: 1.0,
            a1_high: 0.0,
            b1_high: 0.0,
            gain: 1.0,
            low: [0.0; 2],
            high: [0.0; 2],
            previous_input: [0.0; 2],
        }
    }
}

impl Crossfeed {
    fn configure(&mut self, sample_rate: f64, cutoff_hz: f64, level_db: f64) {
        let freq_low = safe_frequency(sample_rate, cutoff_hz);
        let feed_level = level_db.abs();
        let gain_db_low = feed_level * (-5.0 / 6.0) - 3.0;
        let gain_db_high = feed_level / 6.0 - 3.0;
        let gain_low = 10.0_f64.powf(gain_db_low / 20.0);
        let gain_high = 1.0 - 10.0_f64.powf(gain_db_high / 20.0);
        let freq_high = freq_low * 2.0_f64.powf((gain_db_low - 20.0 * gain_high.log10()) / 12.0);

        let x_low = (-2.0 * PI * freq_low / sample_rate).exp();
        self.b1_low = x_low;
        self.a0_low = gain_low * (1.0 - x_low);

        let x_high = (-2.0 * PI * safe_frequency(sample_rate, freq_high) / sample_rate).exp();
        self.b1_high = x_high;
        self.a0_high = 1.0 - gain_high * (1.0 - x_high);
        self.a1_high = -x_high;
        self.gain = 1.0 / (1.0 - gain_high + gain_low);
        self.clear();
    }

    fn clear(&mut self) {
        self.low = [0.0; 2];
        self.high = [0.0; 2];
        self.previous_input = [0.0; 2];
    }
}

pub struct DspProcessor {
    control: Arc<ControlState>,
    sample_rate: f64,
    current_wet: f32,
    ramp_per_frame: f32,
    current_eq_gains_db: [f32; EQUALIZER_BAND_COUNT],
    equalizer_bands: [Biquad; EQUALIZER_BAND_COUNT],
    equalizer_update_countdown: i32,
    equalizer_headroom_countdown: i32,
    applied_equalizer_revision: u32,
    active_equalizer_bands: u16,
    current_preamp_db: f32,
    current_preamp_gain: f32,
    equalizer_maximum_boost_db: f32,
    limiter_gain: f32,
    equalizer_gain_smoothing: f32,
    limiter_release: f32,
    dc_blocker_r: f32,
    dc_x_prev: [f64; 2],
    dc_y_prev: [f64; 2],
    micro_fade_frame_count: i32,
    micro_fade_position: i32,
    clarity_chain_active: bool,
    current_clarity_wet: f32,
    current_clarity_trims_db: [f32; CLARITY_TRIM_COUNT],
    applied_clarity_trims_db: [f32; CLARITY_TRIM_COUNT],
    clarity_trim_linear: [f32; CLARITY_TRIM_COUNT],
    clarity_exciter_amount: f32,
    sub_bass_high_pass: Biquad,
    bass_foundation: Biquad,
    low_mid_separation: Biquad,
    boxiness_control: Biquad,
    presence_detail: Biquad,
    air_detail: Biquad,
    mono_bass_filter: Biquad,
    air_exciter_filter: Biquad,
    crossfeed: Crossfeed,
    parametric_eq: ParametricEq,
}

impl Default for DspProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl DspProcessor {
    pub fn new() -> Self {
        let control = Arc::new(ControlState::new());
        {
            let mut reg = clarity_registry().lock().unwrap_or_else(|e| e.into_inner());
            reg.push(Arc::downgrade(&control));
        }
        Self {
            control,
            sample_rate: 48_000.0,
            current_wet: 0.0,
            ramp_per_frame: 1.0 / 2400.0,
            current_eq_gains_db: [0.0; EQUALIZER_BAND_COUNT],
            equalizer_bands: [Biquad::default(); EQUALIZER_BAND_COUNT],
            equalizer_update_countdown: 0,
            equalizer_headroom_countdown: 0,
            applied_equalizer_revision: 0,
            active_equalizer_bands: 0,
            current_preamp_db: 0.0,
            current_preamp_gain: 1.0,
            equalizer_maximum_boost_db: 0.0,
            limiter_gain: 1.0,
            equalizer_gain_smoothing: 0.1,
            limiter_release: 0.001,
            dc_blocker_r: 0.999,
            dc_x_prev: [0.0; 2],
            dc_y_prev: [0.0; 2],
            micro_fade_frame_count: 96,
            micro_fade_position: 0,
            clarity_chain_active: false,
            current_clarity_wet: 1.0,
            current_clarity_trims_db: [0.0; CLARITY_TRIM_COUNT],
            applied_clarity_trims_db: [0.0; CLARITY_TRIM_COUNT],
            clarity_trim_linear: [1.0; CLARITY_TRIM_COUNT],
            clarity_exciter_amount: AIR_EXCITER_AMOUNT,
            sub_bass_high_pass: Biquad::default(),
            bass_foundation: Biquad::default(),
            low_mid_separation: Biquad::default(),
            boxiness_control: Biquad::default(),
            presence_detail: Biquad::default(),
            air_detail: Biquad::default(),
            mono_bass_filter: Biquad::default(),
            air_exciter_filter: Biquad::default(),
            crossfeed: Crossfeed::default(),
            parametric_eq: ParametricEq::new(),
        }
    }

    pub fn configure(&mut self, sample_rate: f64) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.current_clarity_wet = self
            .control
            .target_clarity_wet
            .load(Ordering::Acquire)
            .clamp(0.0, 1.0);
        for stage in 0..CLARITY_TRIM_COUNT {
            let trim = sanitized_clarity_trim(
                self.control.target_clarity_trims_db[stage].load(Ordering::Acquire),
            );
            self.current_clarity_trims_db[stage] = trim;
            self.applied_clarity_trims_db[stage] = trim;
            self.clarity_trim_linear[stage] = clarity_trim_linear_gain(trim);
        }
        self.clarity_exciter_amount = AIR_EXCITER_AMOUNT * self.clarity_trim_linear[7];
        self.sub_bass_high_pass =
            Biquad::high_pass(self.sample_rate, 24.0, std::f64::consts::FRAC_1_SQRT_2);
        self.bass_foundation = Biquad::peaking(
            self.sample_rate,
            72.0,
            0.80,
            CLARITY_BASS_GAIN_DB + self.current_clarity_trims_db[1] as f64,
        );
        self.low_mid_separation = Biquad::peaking(
            self.sample_rate,
            280.0,
            0.90,
            CLARITY_LOW_MID_GAIN_DB + self.current_clarity_trims_db[2] as f64,
        );
        self.boxiness_control = Biquad::peaking(
            self.sample_rate,
            750.0,
            0.85,
            CLARITY_BOXINESS_GAIN_DB + self.current_clarity_trims_db[3] as f64,
        );
        self.presence_detail = Biquad::peaking(
            self.sample_rate,
            3400.0,
            0.85,
            CLARITY_PRESENCE_GAIN_DB + self.current_clarity_trims_db[4] as f64,
        );
        self.air_detail = Biquad::high_shelf(
            self.sample_rate,
            10_500.0,
            0.85,
            CLARITY_AIR_GAIN_DB + self.current_clarity_trims_db[5] as f64,
        );
        self.mono_bass_filter =
            Biquad::high_pass(self.sample_rate, 130.0, std::f64::consts::FRAC_1_SQRT_2);
        self.air_exciter_filter =
            Biquad::high_pass(self.sample_rate, 6000.0, std::f64::consts::FRAC_1_SQRT_2);
        self.crossfeed.configure(self.sample_rate, 700.0, 4.5);

        self.ramp_per_frame = (1.0 / (self.sample_rate * 0.050)) as f32;
        self.equalizer_gain_smoothing = (1.0
            - (-(EQ_COEFFICIENT_INTERVAL_FRAMES as f64) / (self.sample_rate * 0.010)).exp())
            as f32;
        self.limiter_release = (1.0 - (-1.0 / (self.sample_rate * 0.150)).exp()) as f32;
        self.dc_blocker_r = (-2.0 * PI * 10.0 / self.sample_rate).exp() as f32;
        self.micro_fade_frame_count = ((self.sample_rate * 0.002).round() as i32).max(1);
        self.current_wet = if self.control.target_enabled.load(Ordering::Acquire) {
            1.0
        } else {
            0.0
        };

        let eq_enabled = self.control.target_eq_enabled.load(Ordering::Acquire);
        self.active_equalizer_bands = 0;
        for band in 0..EQUALIZER_BAND_COUNT {
            let fits = EQ_FREQUENCIES_HZ[band] < self.sample_rate * 0.45;
            self.current_eq_gains_db[band] = if eq_enabled && fits {
                self.control.target_eq_gains_db[band].load(Ordering::Acquire)
            } else {
                0.0
            };
            if self.current_eq_gains_db[band].abs() >= 0.0005 {
                self.equalizer_bands[band] = Biquad::peaking(
                    self.sample_rate,
                    EQ_FREQUENCIES_HZ[band],
                    EQ_Q,
                    self.current_eq_gains_db[band] as f64,
                );
                self.active_equalizer_bands |= 1u16 << band;
            } else {
                self.equalizer_bands[band] = Biquad::default();
            }
        }
        self.equalizer_maximum_boost_db = if self.active_equalizer_bands != 0 {
            self.compute_eq_max_boost_db()
        } else {
            0.0
        };
        self.current_preamp_db = if self.active_equalizer_bands != 0 {
            -(self.equalizer_maximum_boost_db - EQ_PRE_LIMITER_BOOST_DB).max(0.0)
        } else {
            0.0
        };
        self.current_preamp_gain = 10.0_f32.powf(self.current_preamp_db / 20.0);
        self.equalizer_update_countdown = 0;
        self.equalizer_headroom_countdown = 0;
        self.applied_equalizer_revision = self.control.target_eq_revision.load(Ordering::Acquire);
        self.limiter_gain = 1.0;
        self.clarity_chain_active = self.current_wet > 0.0;
        self.parametric_eq.configure(self.sample_rate, 2);
        self.reset();
    }

    fn compute_eq_max_boost_db(&self) -> f32 {
        let mut max_boost = 0.0_f32;
        for point in 0..(EQUALIZER_BAND_COUNT * 2 - 1) {
            let frequency = if point % 2 == 0 {
                EQ_FREQUENCIES_HZ[point / 2]
            } else {
                (EQ_FREQUENCIES_HZ[point / 2] * EQ_FREQUENCIES_HZ[point / 2 + 1]).sqrt()
            };
            let mut magnitude = 1.0;
            for band in &self.equalizer_bands {
                magnitude *= band.magnitude(self.sample_rate, frequency);
            }
            max_boost = max_boost.max((20.0 * magnitude.max(1.0e-12).log10()) as f32);
        }
        max_boost
    }

    pub fn reset(&mut self) {
        self.sub_bass_high_pass.clear();
        self.bass_foundation.clear();
        self.low_mid_separation.clear();
        self.boxiness_control.clear();
        self.presence_detail.clear();
        self.air_detail.clear();
        self.mono_bass_filter.clear();
        self.air_exciter_filter.clear();
        self.crossfeed.clear();
        for band in &mut self.equalizer_bands {
            band.clear();
        }
        self.parametric_eq.reset();
        self.limiter_gain = 1.0;
        self.micro_fade_position = 0;
        self.dc_x_prev = [0.0; 2];
        self.dc_y_prev = [0.0; 2];
    }

    pub fn set_studio_master_clarity(&self, enabled: bool) {
        self.control
            .target_enabled
            .store(enabled, Ordering::Release);
    }

    pub fn set_bit_perfect(&self, enabled: bool) {
        self.control
            .bit_perfect_enabled
            .store(enabled, Ordering::Release);
    }

    pub fn set_peak_protection_enabled(&self, enabled: bool) {
        self.control
            .peak_protection_enabled
            .store(enabled, Ordering::Release);
    }

    pub fn set_equalizer(&self, enabled: bool, gains_db: Option<&[f32]>) {
        if let Some(gains) = gains_db {
            if gains.len() == EQUALIZER_BAND_COUNT {
                for (slot, &g) in self.control.target_eq_gains_db.iter().zip(gains) {
                    let safe = if g.is_finite() { g } else { 0.0 };
                    slot.store(safe.clamp(-12.0, 12.0), Ordering::Release);
                }
            }
        }
        self.control
            .target_eq_enabled
            .store(enabled, Ordering::Release);
        self.control
            .target_eq_revision
            .fetch_add(1, Ordering::Release);
    }

    pub fn set_clarity_wet(&self, wet: f32) {
        self.control.set_clarity_wet(wet);
    }

    pub fn set_clarity_trims(&self, trims_db: &[f32]) {
        self.control.set_clarity_trims(trims_db);
    }

    pub fn set_clarity_preset(&self, preset: i32) {
        self.control.set_clarity_preset(preset);
    }

    pub fn set_clarity_atmos_bypass(&self, bypass: bool) {
        self.control.set_clarity_atmos_bypass(bypass);
    }

    pub fn broadcast_clarity_wet(wet: f32) {
        with_live_controls(|c| c.set_clarity_wet(wet));
    }

    pub fn broadcast_clarity_trims(trims_db: &[f32]) {
        with_live_controls(|c| c.set_clarity_trims(trims_db));
    }

    pub fn broadcast_clarity_preset(preset: i32) {
        with_live_controls(|c| c.set_clarity_preset(preset));
    }

    pub fn broadcast_clarity_atmos_bypass(bypass: bool) {
        with_live_controls(|c| c.set_clarity_atmos_bypass(bypass));
    }

    #[inline]
    pub fn is_studio_master_clarity_enabled(&self) -> bool {
        self.control.target_enabled.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_bit_perfect_enabled(&self) -> bool {
        self.control.bit_perfect_enabled.load(Ordering::Acquire)
    }

    fn apply_clarity_trim(&mut self, stage: usize, trim_db: f32) {
        let trim = trim_db as f64;
        match stage {
            1 => self
                .bass_foundation
                .set_peaking(self.sample_rate, 72.0, 0.80, CLARITY_BASS_GAIN_DB + trim),
            2 => self.low_mid_separation.set_peaking(
                self.sample_rate,
                280.0,
                0.90,
                CLARITY_LOW_MID_GAIN_DB + trim,
            ),
            3 => self.boxiness_control.set_peaking(
                self.sample_rate,
                750.0,
                0.85,
                CLARITY_BOXINESS_GAIN_DB + trim,
            ),
            4 => self.presence_detail.set_peaking(
                self.sample_rate,
                3400.0,
                0.85,
                CLARITY_PRESENCE_GAIN_DB + trim,
            ),
            5 => self.air_detail.set_high_shelf(
                self.sample_rate,
                10_500.0,
                0.85,
                CLARITY_AIR_GAIN_DB + trim,
            ),
            0 | 6 | 7 => {
                self.clarity_trim_linear[stage] = clarity_trim_linear_gain(trim_db);
                self.clarity_exciter_amount = AIR_EXCITER_AMOUNT * self.clarity_trim_linear[7];
            }
            _ => {}
        }
    }

    pub fn process(&mut self, samples: &mut [f32], frame_count: i32, channel_count: i32) {
        if frame_count <= 0 || (channel_count != 1 && channel_count != 2) {
            return;
        }
        let channels = channel_count as usize;
        let frames = frame_count as usize;
        let count = match frames.checked_mul(channels) {
            Some(n) if n <= samples.len() => n,
            _ => return,
        };
        let parametric_applied = self
            .parametric_eq
            .process(&mut samples[..count], frame_count, channel_count);
        let clamp_parametric = |buf: &mut [f32]| {
            if !parametric_applied {
                return;
            }
            for s in &mut buf[..count] {
                *s = if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
            }
        };

        if self.control.bit_perfect_enabled.load(Ordering::Acquire) {
            clamp_parametric(samples);
            return;
        }

        let atmos_bypassed = self.control.atmos_bypass_enabled.load(Ordering::Acquire);
        let target = if self.control.target_enabled.load(Ordering::Acquire) && !atmos_bypassed {
            1.0_f32
        } else {
            0.0_f32
        };
        let peak_protection_enabled = self
            .control
            .peak_protection_enabled
            .load(Ordering::Acquire);
        let eq_revision = self.control.target_eq_revision.load(Ordering::Acquire);
        if eq_revision != self.applied_equalizer_revision {
            self.applied_equalizer_revision = eq_revision;
            self.equalizer_update_countdown = 0;
            self.equalizer_headroom_countdown = 0;
        }
        if target > 0.0 {
            self.clarity_chain_active = true;
        }

        let mut target_eq_has_gain = false;
        if self.control.target_eq_enabled.load(Ordering::Acquire) {
            for band in 0..EQUALIZER_BAND_COUNT {
                if EQ_FREQUENCIES_HZ[band] < self.sample_rate * 0.45
                    && self.control.target_eq_gains_db[band]
                        .load(Ordering::Acquire)
                        .abs()
                        >= 0.0005
                {
                    target_eq_has_gain = true;
                    break;
                }
            }
        }
        let enhancement_targeted = target > 0.0 || target_eq_has_gain;
        let enhancement_state_active = self.current_wet > 0.0
            || self.active_equalizer_bands != 0
            || (self.current_preamp_gain - 1.0).abs() >= 0.00001
            || (self.limiter_gain - 1.0).abs() >= 0.00001;
        let protection_required =
            peak_protection_enabled && (enhancement_targeted || enhancement_state_active);
        let controls_bypassed = !enhancement_targeted && !protection_required;
        let state_bypassed = self.current_wet == 0.0
            && self.active_equalizer_bands == 0
            && (self.current_preamp_gain - 1.0).abs() < 0.00001
            && (self.limiter_gain - 1.0).abs() < 0.00001;
        if controls_bypassed && state_bypassed {
            clamp_parametric(samples);
            return;
        }

        let target_clarity_mix = self.control.target_clarity_wet.load(Ordering::Acquire);
        for frame in 0..frames {
            if self.current_wet < target {
                self.current_wet = (self.current_wet + self.ramp_per_frame).min(target);
            } else if self.current_wet > target {
                self.current_wet = (self.current_wet - self.ramp_per_frame).max(target);
            }
            if self.current_clarity_wet < target_clarity_mix {
                self.current_clarity_wet =
                    (self.current_clarity_wet + self.ramp_per_frame).min(target_clarity_mix);
            } else if self.current_clarity_wet > target_clarity_mix {
                self.current_clarity_wet =
                    (self.current_clarity_wet - self.ramp_per_frame).max(target_clarity_mix);
            }

            if self.equalizer_update_countdown <= 0 {
                self.refresh_control_rate();
                self.equalizer_update_countdown = EQ_COEFFICIENT_INTERVAL_FRAMES - 1;
            } else {
                self.equalizer_update_countdown -= 1;
            }

            let offset = frame * channels;
            let dc_in_l = samples[offset] as f64;
            let dc_out_l = dc_in_l - self.dc_x_prev[0] + (self.dc_blocker_r as f64) * self.dc_y_prev[0];
            self.dc_x_prev[0] = dc_in_l;
            self.dc_y_prev[0] = dc_out_l;
            let mut eq_l = (dc_out_l as f32) * self.current_preamp_gain;
            let mut eq_r = if channels == 2 {
                let dc_in_r = samples[offset + 1] as f64;
                let dc_out_r =
                    dc_in_r - self.dc_x_prev[1] + (self.dc_blocker_r as f64) * self.dc_y_prev[1];
                self.dc_x_prev[1] = dc_in_r;
                self.dc_y_prev[1] = dc_out_r;
                (dc_out_r as f32) * self.current_preamp_gain
            } else {
                eq_l
            };

            if self.active_equalizer_bands != 0 {
                for band in 0..EQUALIZER_BAND_COUNT {
                    if (self.active_equalizer_bands & (1u16 << band)) == 0 {
                        continue;
                    }
                    eq_l = self.equalizer_bands[band].tick(eq_l, 0);
                    if channels == 2 {
                        eq_r = self.equalizer_bands[band].tick(eq_r, 1);
                    }
                }
                if channels == 1 {
                    eq_r = eq_l;
                }
            }

            let dry_l = eq_l;
            let dry_r = eq_r;
            let mut out_l = dry_l;
            let mut out_r = dry_r;

            if self.clarity_chain_active {
                let clarity_mix = self.current_wet * self.current_clarity_wet;
                let mut wet_l = self.sub_bass_high_pass.tick(dry_l, 0) * self.clarity_trim_linear[0];
                let mut wet_r = if channels == 2 {
                    self.sub_bass_high_pass.tick(dry_r, 1) * self.clarity_trim_linear[0]
                } else {
                    wet_l
                };
                wet_l = self.bass_foundation.tick(wet_l, 0);
                wet_r = if channels == 2 {
                    self.bass_foundation.tick(wet_r, 1)
                } else {
                    wet_l
                };
                wet_l = self.low_mid_separation.tick(wet_l, 0);
                wet_r = if channels == 2 {
                    self.low_mid_separation.tick(wet_r, 1)
                } else {
                    wet_l
                };
                wet_l = self.boxiness_control.tick(wet_l, 0);
                wet_r = if channels == 2 {
                    self.boxiness_control.tick(wet_r, 1)
                } else {
                    wet_l
                };
                wet_l = self.presence_detail.tick(wet_l, 0);
                wet_r = if channels == 2 {
                    self.presence_detail.tick(wet_r, 1)
                } else {
                    wet_l
                };
                wet_l = self.air_detail.tick(wet_l, 0);
                wet_r = if channels == 2 {
                    self.air_detail.tick(wet_r, 1)
                } else {
                    wet_l
                };

                let exc_in_l = self.air_exciter_filter.tick(dry_l, 0);
                let exc_in_r = if channels == 2 {
                    self.air_exciter_filter.tick(dry_r, 1)
                } else {
                    exc_in_l
                };
                let exc_l = exc_in_l - (exc_in_l * exc_in_l * exc_in_l * 0.25);
                let exc_r = exc_in_r - (exc_in_r * exc_in_r * exc_in_r * 0.25);
                wet_l += exc_l * self.clarity_exciter_amount;
                wet_r += exc_r * self.clarity_exciter_amount;

                if channels == 2 {
                    let mid = (wet_l + wet_r) * 0.5;
                    let raw_side = (wet_l - wet_r) * 0.5;
                    let side_high =
                        self.mono_bass_filter.tick(raw_side, 0) * self.clarity_trim_linear[6];
                    let wide_side = side_high * CLARITY_STEREO_WIDTH;
                    wet_l = mid + wide_side;
                    wet_r = mid - wide_side;
                }
                wet_l *= CLARITY_MAKEUP_GAIN;
                wet_r *= CLARITY_MAKEUP_GAIN;
                out_l += (wet_l - dry_l) * clarity_mix;
                out_r += (wet_r - dry_r) * clarity_mix;
            }

            let peak = out_l.abs().max(out_r.abs());
            const LIMITER_ENGAGE_THRESHOLD: f32 = 1.25;
            let required_limiter_gain = if protection_required && peak > LIMITER_ENGAGE_THRESHOLD {
                LIMITER_ENGAGE_THRESHOLD / peak
            } else {
                1.0
            };
            if required_limiter_gain < self.limiter_gain {
                self.limiter_gain = required_limiter_gain;
            } else {
                self.limiter_gain += (1.0 - self.limiter_gain) * self.limiter_release;
                if 1.0 - self.limiter_gain < 0.00001 {
                    self.limiter_gain = 1.0;
                }
            }
            let mut final_gain = self.limiter_gain;
            if self.micro_fade_position < self.micro_fade_frame_count {
                let phase = PI * ((self.micro_fade_position + 1) as f64)
                    / (self.micro_fade_frame_count as f64);
                final_gain *= (0.5 * (1.0 - phase.cos())) as f32;
                self.micro_fade_position += 1;
            }
            out_l *= final_gain;
            out_r *= final_gain;
            if protection_required {
                out_l = soft_saturate(out_l);
                out_r = soft_saturate(out_r);
            }
            samples[offset] = if out_l.is_finite() {
                out_l.clamp(-OUTPUT_CEILING, OUTPUT_CEILING)
            } else {
                0.0
            };
            if channels == 2 {
                samples[offset + 1] = if out_r.is_finite() {
                    out_r.clamp(-OUTPUT_CEILING, OUTPUT_CEILING)
                } else {
                    0.0
                };
            }
        }

        for band in &mut self.equalizer_bands {
            band.settle();
        }
        self.sub_bass_high_pass.settle();
        self.bass_foundation.settle();
        self.low_mid_separation.settle();
        self.boxiness_control.settle();
        self.presence_detail.settle();
        self.air_detail.settle();
        self.mono_bass_filter.settle();
        self.air_exciter_filter.settle();

        if target == 0.0 && self.current_wet == 0.0 && self.clarity_chain_active {
            self.sub_bass_high_pass.clear();
            self.bass_foundation.clear();
            self.low_mid_separation.clear();
            self.boxiness_control.clear();
            self.presence_detail.clear();
            self.air_detail.clear();
            self.crossfeed.clear();
            self.clarity_chain_active = false;
        }
    }

    fn refresh_control_rate(&mut self) {
        let eq_enabled = self.control.target_eq_enabled.load(Ordering::Acquire);
        let mut coefficients_changed = false;
        let mut next_active_bands = 0u16;
        if eq_enabled || self.active_equalizer_bands != 0 {
            for band in 0..EQUALIZER_BAND_COUNT {
                let fits = EQ_FREQUENCIES_HZ[band] < self.sample_rate * 0.45;
                let target_gain = if eq_enabled && fits {
                    self.control.target_eq_gains_db[band].load(Ordering::Acquire)
                } else {
                    0.0
                };
                let previous_gain = self.current_eq_gains_db[band];
                self.current_eq_gains_db[band] +=
                    (target_gain - self.current_eq_gains_db[band]) * self.equalizer_gain_smoothing;
                if (target_gain - self.current_eq_gains_db[band]).abs() < 0.0005 {
                    self.current_eq_gains_db[band] = target_gain;
                }
                let band_changed = (previous_gain - self.current_eq_gains_db[band]).abs() > 0.000001;
                coefficients_changed = coefficients_changed || band_changed;
                if band_changed {
                    self.equalizer_bands[band].set_peaking(
                        self.sample_rate,
                        EQ_FREQUENCIES_HZ[band],
                        EQ_Q,
                        self.current_eq_gains_db[band] as f64,
                    );
                }
                if self.current_eq_gains_db[band].abs() >= 0.0005 || target_gain.abs() >= 0.0005 {
                    next_active_bands |= 1u16 << band;
                }
            }
        }
        let deactivated = self.active_equalizer_bands & !next_active_bands;
        for band in 0..EQUALIZER_BAND_COUNT {
            if (deactivated & (1u16 << band)) != 0 {
                self.equalizer_bands[band].clear();
            }
        }
        self.active_equalizer_bands = next_active_bands;
        if self.active_equalizer_bands == 0 {
            self.equalizer_maximum_boost_db = 0.0;
            self.equalizer_headroom_countdown = 0;
        } else if coefficients_changed && self.equalizer_headroom_countdown <= 0 {
            self.equalizer_maximum_boost_db = self.compute_eq_max_boost_db();
            self.equalizer_headroom_countdown = EQ_HEADROOM_INTERVAL_FRAMES;
        } else {
            self.equalizer_headroom_countdown -= EQ_COEFFICIENT_INTERVAL_FRAMES;
        }
        let target_preamp_db = if self.active_equalizer_bands != 0 {
            -(self.equalizer_maximum_boost_db - EQ_PRE_LIMITER_BOOST_DB).max(0.0)
        } else {
            0.0
        };
        let preamp_delta = target_preamp_db - self.current_preamp_db;
        if preamp_delta != 0.0 {
            self.current_preamp_db = if preamp_delta.abs() < 0.00001 {
                target_preamp_db
            } else {
                self.current_preamp_db + preamp_delta * self.equalizer_gain_smoothing
            };
            self.current_preamp_gain = 10.0_f32.powf(self.current_preamp_db / 20.0);
        }
        for stage in 0..CLARITY_TRIM_COUNT {
            let trim_target = self.control.target_clarity_trims_db[stage].load(Ordering::Acquire);
            let mut trim_current = self.current_clarity_trims_db[stage];
            trim_current += (trim_target - trim_current) * self.equalizer_gain_smoothing;
            if (trim_target - trim_current).abs() < 0.0005 {
                trim_current = trim_target;
            }
            self.current_clarity_trims_db[stage] = trim_current;
            if trim_current != self.applied_clarity_trims_db[stage] {
                self.applied_clarity_trims_db[stage] = trim_current;
                self.apply_clarity_trim(stage, trim_current);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_and_bit_perfect_are_sample_transparent() {
        let _guard = crate::parametric_eq::test_lock();
        crate::parametric_eq::publish(false, 0.0, &[]);
        let mut dsp = DspProcessor::new();
        dsp.configure(48_000.0);
        let original = [0.1f32, -0.2, 0.99, -0.99, 0.0, 0.5];
        let mut samples = original;
        dsp.process(&mut samples, 3, 2);
        assert_eq!(samples, original);

        dsp.set_studio_master_clarity(true);
        dsp.set_bit_perfect(true);
        assert!(dsp.is_bit_perfect_enabled());
        assert!(dsp.is_studio_master_clarity_enabled());
        dsp.process(&mut samples, 3, 2);
        assert_eq!(samples, original);
    }

    #[test]
    fn clarity_and_eq_process_finite_bounded_output() {
        let _guard = crate::parametric_eq::test_lock();
        crate::parametric_eq::publish(false, 0.0, &[]);
        let mut dsp = DspProcessor::new();
        dsp.configure(48_000.0);
        dsp.set_studio_master_clarity(true);
        dsp.set_peak_protection_enabled(true);
        let gains = [6.0f32; EQUALIZER_BAND_COUNT];
        dsp.set_equalizer(true, Some(&gains));
        DspProcessor::broadcast_clarity_preset(CLARITY_PRESET_HEADPHONE);
        DspProcessor::broadcast_clarity_wet(0.8);

        let mut samples = vec![0.0f32; 512 * 2];
        for i in 0..512 {
            let v = (2.0 * PI * 440.0 * i as f64 / 48_000.0).sin() as f32 * 0.9;
            samples[i * 2] = v;
            samples[i * 2 + 1] = -v;
        }
        dsp.process(&mut samples, 512, 2);
        assert!(samples
            .iter()
            .all(|s| s.is_finite() && s.abs() <= OUTPUT_CEILING + 1e-6));
    }
}
