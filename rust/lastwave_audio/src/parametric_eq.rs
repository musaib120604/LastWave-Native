// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Parametric equalizer (AutoEQ / manual PEQ) with lock-free global publish.
//!
//! Direct Rust port of `app/src/main/cpp/ParametricEq.{h,cpp}`.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

pub const MAX_FILTERS: usize = 20;
pub const MAX_CHANNELS: usize = 2;

pub const FILTER_PEAKING: i32 = 0;
pub const FILTER_LOW_SHELF: i32 = 1;
pub const FILTER_HIGH_SHELF: i32 = 2;
pub const FILTER_LOW_PASS: i32 = 3;
pub const FILTER_HIGH_PASS: i32 = 4;

pub const PCM_16: i32 = 0;
pub const PCM_24_PACKED: i32 = 1;
pub const PCM_32: i32 = 2;
pub const PCM_FLOAT: i32 = 3;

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

struct SharedConfig {
    revision: AtomicU32,
    enabled: AtomicBool,
    preamp_db: AtomicF32,
    count: AtomicI32,
    types: [AtomicI32; MAX_FILTERS],
    frequencies: [AtomicF32; MAX_FILTERS],
    gains: [AtomicF32; MAX_FILTERS],
    qs: [AtomicF32; MAX_FILTERS],
    filter_on: [AtomicBool; MAX_FILTERS],
}

impl SharedConfig {
    const fn new() -> Self {
        Self {
            revision: AtomicU32::new(0),
            enabled: AtomicBool::new(false),
            preamp_db: AtomicF32::new(0.0),
            count: AtomicI32::new(0),
            types: [const { AtomicI32::new(0) }; MAX_FILTERS],
            frequencies: [const { AtomicF32::new(1000.0) }; MAX_FILTERS],
            gains: [const { AtomicF32::new(0.0) }; MAX_FILTERS],
            qs: [const { AtomicF32::new(0.707) }; MAX_FILTERS],
            filter_on: [const { AtomicBool::new(false) }; MAX_FILTERS],
        }
    }
}

fn shared() -> &'static SharedConfig {
    static CONFIG: SharedConfig = SharedConfig::new();
    &CONFIG
}

fn publish_mutex() -> &'static Mutex<()> {
    static MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
    MUTEX.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Copy, Default)]
struct Coefficients {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coefficients {
    const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };
}

#[derive(Debug, Clone, Copy)]
pub struct FilterSpec {
    pub filter_type: i32,
    pub frequency_hz: f32,
    pub gain_db: f32,
    pub q: f32,
    pub enabled: bool,
}

#[inline]
fn clamp_frequency(sample_rate: f64, frequency: f64) -> f64 {
    frequency.clamp(10.0, sample_rate * 0.49)
}

#[inline]
fn sanitize(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if !value.is_finite() {
        fallback
    } else {
        value.clamp(low, high)
    }
}

#[inline]
fn read_i24(bytes: &[u8]) -> i32 {
    (bytes[0] as i32) | ((bytes[1] as i32) << 8) | (((bytes[2] as i8) as i32) << 16)
}

#[inline]
fn write_i24(bytes: &mut [u8], value: i32) {
    bytes[0] = (value & 0xFF) as u8;
    bytes[1] = ((value >> 8) & 0xFF) as u8;
    bytes[2] = ((value >> 16) & 0xFF) as u8;
}

/// Control-thread publish using raw slices matching the C++ signature.
pub fn publish_arrays(
    enabled: bool,
    preamp_db: f32,
    types: &[i32],
    frequencies_hz: &[f32],
    gains_db: &[f32],
    qs: &[f32],
    filter_enabled: Option<&[u8]>,
) {
    let _guard = publish_mutex().lock().unwrap_or_else(|e| e.into_inner());
    let config = shared();
    let count = types
        .len()
        .min(frequencies_hz.len())
        .min(gains_db.len())
        .min(qs.len())
        .min(MAX_FILTERS);
    for i in 0..count {
        let ty = if (FILTER_PEAKING..=FILTER_HIGH_PASS).contains(&types[i]) {
            types[i]
        } else {
            FILTER_PEAKING
        };
        config.types[i].store(ty, Ordering::Relaxed);
        config.frequencies[i].store(
            sanitize(frequencies_hz[i], 10.0, 40_000.0, 1000.0),
            Ordering::Relaxed,
        );
        config.gains[i].store(sanitize(gains_db[i], -30.0, 30.0, 0.0), Ordering::Relaxed);
        config.qs[i].store(sanitize(qs[i], 0.05, 30.0, 0.707), Ordering::Relaxed);
        let on = filter_enabled
            .and_then(|fe| fe.get(i))
            .is_none_or(|&b| b != 0);
        config.filter_on[i].store(on, Ordering::Relaxed);
    }
    config.count.store(count as i32, Ordering::Relaxed);
    config
        .preamp_db
        .store(sanitize(preamp_db, -40.0, 20.0, 0.0), Ordering::Relaxed);
    config.enabled.store(enabled, Ordering::Relaxed);
    config.revision.fetch_add(1, Ordering::Release);
}

/// Convenience control-thread publish using typed `FilterSpec` entries.
pub fn publish(enabled: bool, preamp_db: f32, filters: &[FilterSpec]) {
    let mut types = [0i32; MAX_FILTERS];
    let mut freqs = [0.0f32; MAX_FILTERS];
    let mut gains = [0.0f32; MAX_FILTERS];
    let mut qs = [0.0f32; MAX_FILTERS];
    let mut on = [0u8; MAX_FILTERS];
    let count = filters.len().min(MAX_FILTERS);
    for (i, f) in filters[..count].iter().enumerate() {
        types[i] = f.filter_type;
        freqs[i] = f.frequency_hz;
        gains[i] = f.gain_db;
        qs[i] = f.q;
        on[i] = u8::from(f.enabled);
    }
    publish_arrays(
        enabled,
        preamp_db,
        &types[..count],
        &freqs[..count],
        &gains[..count],
        &qs[..count],
        Some(&on[..count]),
    );
}

/// True when a published, enabled configuration has an active filter or preamp.
pub fn is_engaged() -> bool {
    let config = shared();
    let _ = config.revision.load(Ordering::Acquire);
    if !config.enabled.load(Ordering::Relaxed) {
        return false;
    }
    if config.preamp_db.load(Ordering::Relaxed).abs() >= 0.001 {
        return true;
    }
    let count = (config.count.load(Ordering::Relaxed).max(0) as usize).min(MAX_FILTERS);
    for i in 0..count {
        if !config.filter_on[i].load(Ordering::Relaxed) {
            continue;
        }
        let ty = config.types[i].load(Ordering::Relaxed);
        if ty == FILTER_LOW_PASS || ty == FILTER_HIGH_PASS {
            return true;
        }
        if config.gains[i].load(Ordering::Relaxed).abs() >= 0.001 {
            return true;
        }
    }
    false
}

/// Magnitude response in dB of the published configuration at `frequency_hz`.
pub fn response_db(sample_rate: f64, frequency_hz: f64) -> f64 {
    let mut probe = ParametricEq::new();
    probe.configure(sample_rate, 1);
    if !probe.enabled {
        return 0.0;
    }
    let mut gain = probe.preamp_gain;
    for i in 0..probe.active_count {
        gain *= ParametricEq::magnitude(&probe.coefficients[i], sample_rate, frequency_hz);
    }
    20.0 * gain.max(1.0e-12).log10()
}

pub struct ParametricEq {
    sample_rate: f64,
    channels: i32,
    applied_revision: u32,
    applied_sample_rate: f64,
    enabled: bool,
    preamp_gain: f64,
    active_count: usize,
    coefficients: [Coefficients; MAX_FILTERS],
    z1: [[f64; MAX_CHANNELS]; MAX_FILTERS],
    z2: [[f64; MAX_CHANNELS]; MAX_FILTERS],
    slot_source: [i32; MAX_FILTERS],
    dither_state: u32,
}

impl Default for ParametricEq {
    fn default() -> Self {
        Self::new()
    }
}

impl ParametricEq {
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            channels: 2,
            applied_revision: u32::MAX,
            applied_sample_rate: 0.0,
            enabled: false,
            preamp_gain: 1.0,
            active_count: 0,
            coefficients: [Coefficients::IDENTITY; MAX_FILTERS],
            z1: [[0.0; MAX_CHANNELS]; MAX_FILTERS],
            z2: [[0.0; MAX_CHANNELS]; MAX_FILTERS],
            slot_source: [-1; MAX_FILTERS],
            dither_state: 0x1234_5678,
        }
    }

    pub fn configure(&mut self, sample_rate: f64, channels: i32) {
        self.sample_rate = sample_rate.max(8_000.0);
        self.channels = channels.clamp(1, MAX_CHANNELS as i32);
        self.applied_revision = u32::MAX;
        self.reset();
        self.sync_configuration();
    }

    pub fn reset(&mut self) {
        self.z1 = [[0.0; MAX_CHANNELS]; MAX_FILTERS];
        self.z2 = [[0.0; MAX_CHANNELS]; MAX_FILTERS];
    }

    fn sync_configuration(&mut self) {
        let config = shared();
        let revision = config.revision.load(Ordering::Acquire);
        if revision == self.applied_revision && self.applied_sample_rate == self.sample_rate {
            return;
        }
        self.applied_revision = revision;
        self.applied_sample_rate = self.sample_rate;
        self.enabled = config.enabled.load(Ordering::Relaxed);
        let preamp_db = config.preamp_db.load(Ordering::Relaxed);
        self.preamp_gain = 10.0_f64.powf(preamp_db as f64 / 20.0);
        let count = (config.count.load(Ordering::Relaxed).max(0) as usize).min(MAX_FILTERS);
        let mut active = 0usize;
        for i in 0..count {
            if !config.filter_on[i].load(Ordering::Relaxed) {
                continue;
            }
            let filter_type = config.types[i].load(Ordering::Relaxed);
            let frequency = config.frequencies[i].load(Ordering::Relaxed) as f64;
            let gain_db = config.gains[i].load(Ordering::Relaxed) as f64;
            let q = config.qs[i].load(Ordering::Relaxed) as f64;
            let pass_filter = filter_type == FILTER_LOW_PASS || filter_type == FILTER_HIGH_PASS;
            if !pass_filter && gain_db.abs() < 0.001 {
                continue;
            }
            if frequency >= self.sample_rate * 0.49 {
                continue;
            }
            let next = Self::design(filter_type, frequency, gain_db, q, self.sample_rate);
            if self.slot_source[active] != i as i32 {
                self.z1[active] = [0.0; MAX_CHANNELS];
                self.z2[active] = [0.0; MAX_CHANNELS];
                self.slot_source[active] = i as i32;
            }
            self.coefficients[active] = next;
            active += 1;
        }
        for i in active..MAX_FILTERS {
            self.z1[i] = [0.0; MAX_CHANNELS];
            self.z2[i] = [0.0; MAX_CHANNELS];
            self.slot_source[i] = -1;
        }
        self.active_count = if self.enabled { active } else { 0 };
    }

    #[inline]
    fn tick(&mut self, input: f32, channel: usize) -> f32 {
        let mut value = input as f64;
        for i in 0..self.active_count {
            let c = &self.coefficients[i];
            let z1 = &mut self.z1[i][channel];
            let z2 = &mut self.z2[i][channel];
            let out = c.b0 * value + *z1;
            *z1 = c.b1 * value - c.a1 * out + *z2;
            *z2 = c.b2 * value - c.a2 * out;
            value = out;
        }
        (value * self.preamp_gain) as f32
    }

    /// Processes interleaved float samples in place. Returns `true` when applied.
    pub fn process(&mut self, samples: &mut [f32], frame_count: i32, channel_count: i32) -> bool {
        if frame_count <= 0 || channel_count < 1 || channel_count > MAX_CHANNELS as i32 {
            return false;
        }
        let channels = channel_count as usize;
        let frames = frame_count as usize;
        let needed = match frames.checked_mul(channels) {
            Some(n) => n,
            None => return false,
        };
        if samples.len() < needed {
            return false;
        }
        self.sync_configuration();
        if !self.enabled || (self.active_count == 0 && (self.preamp_gain - 1.0).abs() < 1.0e-6) {
            return false;
        }
        for frame in 0..frames {
            let base = frame * channels;
            for ch in 0..channels {
                let out = self.tick(samples[base + ch], ch);
                samples[base + ch] = if out.is_finite() { out } else { 0.0 };
            }
        }
        for i in 0..self.active_count {
            for ch in 0..channels {
                if !self.z1[i][ch].is_finite() || !self.z2[i][ch].is_finite() {
                    self.z1[i][ch] = 0.0;
                    self.z2[i][ch] = 0.0;
                } else {
                    if self.z1[i][ch].abs() < 1.0e-20 {
                        self.z1[i][ch] = 0.0;
                    }
                    if self.z2[i][ch].abs() < 1.0e-20 {
                        self.z2[i][ch] = 0.0;
                    }
                }
            }
        }
        true
    }

    /// Processes packed integer/float PCM in place (direct routes).
    /// 16-bit output receives TPDF dither (+/- 1 LSB).
    pub fn process_pcm(&mut self, data: &mut [u8], encoding: i32) -> bool {
        if data.is_empty() {
            return false;
        }
        self.sync_configuration();
        if !self.enabled || (self.active_count == 0 && (self.preamp_gain - 1.0).abs() < 1.0e-6) {
            return false;
        }
        let channels = self.channels as usize;
        let bytes_per_sample = match encoding {
            PCM_16 => 2usize,
            PCM_24_PACKED => 3,
            PCM_32 | PCM_FLOAT => 4,
            _ => return false,
        };
        let frame_bytes = bytes_per_sample * channels;
        let frames = data.len() / frame_bytes;
        for frame in 0..frames {
            let base = frame * frame_bytes;
            for ch in 0..channels {
                let off = base + ch * bytes_per_sample;
                match encoding {
                    PCM_16 => {
                        let raw = i16::from_le_bytes([data[off], data[off + 1]]);
                        let input = (raw as f32) / 32768.0;
                        let out = self.tick(input, ch);
                        self.dither_state = self
                            .dither_state
                            .wrapping_mul(1_664_525)
                            .wrapping_add(1_013_904_223);
                        let r1 = ((self.dither_state >> 8) as f32) / 16_777_216.0;
                        self.dither_state = self
                            .dither_state
                            .wrapping_mul(1_664_525)
                            .wrapping_add(1_013_904_223);
                        let r2 = ((self.dither_state >> 8) as f32) / 16_777_216.0;
                        let scaled = out * 32768.0 + (r1 - r2);
                        let rounded = if scaled.is_finite() {
                            scaled.round_ties_even()
                        } else {
                            0.0
                        };
                        let value = rounded.clamp(-32768.0, 32767.0) as i16;
                        data[off..off + 2].copy_from_slice(&value.to_le_bytes());
                    }
                    PCM_24_PACKED => {
                        let input = (read_i24(&data[off..off + 3]) as f32) / 8_388_608.0;
                        let scaled = (self.tick(input, ch) as f64) * 8_388_608.0;
                        let rounded = if scaled.is_finite() {
                            scaled.round_ties_even()
                        } else {
                            0.0
                        };
                        write_i24(
                            &mut data[off..off + 3],
                            rounded.clamp(-8_388_608.0, 8_388_607.0) as i32,
                        );
                    }
                    PCM_32 => {
                        let raw = i32::from_le_bytes([
                            data[off],
                            data[off + 1],
                            data[off + 2],
                            data[off + 3],
                        ]);
                        let input = (raw as f64) / 2_147_483_648.0;
                        let scaled = (self.tick(input as f32, ch) as f64) * 2_147_483_648.0;
                        let rounded = if scaled.is_finite() {
                            scaled.round_ties_even()
                        } else {
                            0.0
                        };
                        let value = rounded.clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                        data[off..off + 4].copy_from_slice(&value.to_le_bytes());
                    }
                    PCM_FLOAT => {
                        let raw = f32::from_le_bytes([
                            data[off],
                            data[off + 1],
                            data[off + 2],
                            data[off + 3],
                        ]);
                        let out = self.tick(raw, ch);
                        let clamped = if out.is_finite() {
                            out.clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                        data[off..off + 4].copy_from_slice(&clamped.to_le_bytes());
                    }
                    _ => {}
                }
            }
        }
        for i in 0..self.active_count {
            for ch in 0..channels {
                if !self.z1[i][ch].is_finite() || !self.z2[i][ch].is_finite() {
                    self.z1[i][ch] = 0.0;
                    self.z2[i][ch] = 0.0;
                }
            }
        }
        true
    }

    fn design(
        filter_type: i32,
        frequency: f64,
        gain_db: f64,
        q: f64,
        sample_rate: f64,
    ) -> Coefficients {
        let freq = clamp_frequency(sample_rate, frequency);
        let omega = 2.0 * PI * freq / sample_rate;
        let cosine = omega.cos();
        let sine = omega.sin();
        let q = q.max(0.05);
        let alpha = sine / (2.0 * q);
        let amplitude = 10.0_f64.powf(gain_db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match filter_type {
            FILTER_LOW_SHELF => {
                let two_sqrt_a_alpha = 2.0 * amplitude.sqrt() * alpha;
                (
                    amplitude * ((amplitude + 1.0) - (amplitude - 1.0) * cosine + two_sqrt_a_alpha),
                    2.0 * amplitude * ((amplitude - 1.0) - (amplitude + 1.0) * cosine),
                    amplitude * ((amplitude + 1.0) - (amplitude - 1.0) * cosine - two_sqrt_a_alpha),
                    (amplitude + 1.0) + (amplitude - 1.0) * cosine + two_sqrt_a_alpha,
                    -2.0 * ((amplitude - 1.0) + (amplitude + 1.0) * cosine),
                    (amplitude + 1.0) + (amplitude - 1.0) * cosine - two_sqrt_a_alpha,
                )
            }
            FILTER_HIGH_SHELF => {
                let two_sqrt_a_alpha = 2.0 * amplitude.sqrt() * alpha;
                (
                    amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine + two_sqrt_a_alpha),
                    -2.0 * amplitude * ((amplitude - 1.0) + (amplitude + 1.0) * cosine),
                    amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cosine - two_sqrt_a_alpha),
                    (amplitude + 1.0) - (amplitude - 1.0) * cosine + two_sqrt_a_alpha,
                    2.0 * ((amplitude - 1.0) - (amplitude + 1.0) * cosine),
                    (amplitude + 1.0) - (amplitude - 1.0) * cosine - two_sqrt_a_alpha,
                )
            }
            FILTER_LOW_PASS => (
                (1.0 - cosine) * 0.5,
                1.0 - cosine,
                (1.0 - cosine) * 0.5,
                1.0 + alpha,
                -2.0 * cosine,
                1.0 - alpha,
            ),
            FILTER_HIGH_PASS => (
                (1.0 + cosine) * 0.5,
                -(1.0 + cosine),
                (1.0 + cosine) * 0.5,
                1.0 + alpha,
                -2.0 * cosine,
                1.0 - alpha,
            ),
            _ => (
                1.0 + alpha * amplitude,
                -2.0 * cosine,
                1.0 - alpha * amplitude,
                1.0 + alpha / amplitude,
                -2.0 * cosine,
                1.0 - alpha / amplitude,
            ),
        };
        Coefficients {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    fn magnitude(c: &Coefficients, sample_rate: f64, frequency: f64) -> f64 {
        let omega = 2.0 * PI * clamp_frequency(sample_rate, frequency) / sample_rate;
        let cos1 = omega.cos();
        let sin1 = omega.sin();
        let cos2 = (2.0 * omega).cos();
        let sin2 = (2.0 * omega).sin();
        let nr = c.b0 + c.b1 * cos1 + c.b2 * cos2;
        let ni = -c.b1 * sin1 - c.b2 * sin2;
        let dr = 1.0 + c.a1 * cos1 + c.a2 * cos2;
        let di = -c.a1 * sin1 - c.a2 * sin2;
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1.0e-24)).sqrt()
    }
}

#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Process-wide config is shared, so serialize against other PEQ/DSP tests.
    #[test]
    fn publish_response_and_pcm_processing() {
        let _guard = test_lock();
        publish(false, 0.0, &[]);
        assert!(!is_engaged());
        assert_eq!(response_db(48_000.0, 1000.0), 0.0);

        let mut buf = [0.5f32; 8];
        let mut eq = ParametricEq::new();
        eq.configure(48_000.0, 2);
        assert!(!eq.process(&mut buf, 4, 2));
        assert_eq!(buf, [0.5f32; 8]);

        publish(
            true,
            -3.0,
            &[FilterSpec {
                filter_type: FILTER_PEAKING,
                frequency_hz: 1000.0,
                gain_db: 6.0,
                q: 1.0,
                enabled: true,
            }],
        );
        assert!(is_engaged());
        let resp = response_db(48_000.0, 1000.0);
        assert!((resp - 3.0).abs() < 0.05, "expected ~+3 dB, got {resp}");

        let mut samples = [0.25f32; 16];
        assert!(eq.process(&mut samples, 8, 2));
        assert!(samples.iter().all(|v| v.is_finite()));

        let mut pcm16 = vec![0u8; 64];
        for frame in 0..16 {
            let v: i16 = if frame % 2 == 0 { 8000 } else { -8000 };
            let off = frame * 4;
            pcm16[off..off + 2].copy_from_slice(&v.to_le_bytes());
            pcm16[off + 2..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert!(eq.process_pcm(&mut pcm16, PCM_16));

        let mut pcm24 = vec![0x00, 0x10, 0x20, 0x00, 0xF0, 0xDF];
        assert!(eq.process_pcm(&mut pcm24, PCM_24_PACKED));

        let mut pcm32 = Vec::new();
        pcm32.extend_from_slice(&100_000i32.to_le_bytes());
        pcm32.extend_from_slice(&(-100_000i32).to_le_bytes());
        assert!(eq.process_pcm(&mut pcm32, PCM_32));

        let mut pcm_f = Vec::new();
        pcm_f.extend_from_slice(&0.5f32.to_le_bytes());
        pcm_f.extend_from_slice(&(-0.5f32).to_le_bytes());
        assert!(eq.process_pcm(&mut pcm_f, PCM_FLOAT));

        // Reset global state so parallel tests (e.g. DspProcessor) see neutral PEQ.
        publish(false, 0.0, &[]);
        assert!(!is_engaged());
    }
}
