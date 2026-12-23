// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Tempo, beat phase, bar phase, Camelot key, phrase marks, and level contour
//! analysis from decoded mono `f32` PCM.
//!
//! Direct Rust port of `playback/automix/analysis/TrackAnalyzer.kt`.

use std::f64::consts::PI;

use crate::camelot::{camelot_for, CamelotKey};

pub const BEATS_PER_BAR: i32 = 4;
pub const BAND_COLUMN_MS: i32 = 100;

const ONSET_FFT: usize = 512;
const HOP: usize = 128;
const CHROMA_FFT: usize = 4096;
const MIN_BPM: f64 = 70.0;
const MAX_BPM: f64 = 180.0;
const BASS_CUTOFF_HZ: f64 = 150.0;
const MIN_ANALYSIS_SECONDS: usize = 6;
const SILENCE_FLOOR_DB: f64 = -50.0;
const SILENCE_BELOW_PEAK_DB: f64 = 35.0;
const PHRASE_SPAN: usize = 4;
const PHRASE_MIN_DB: f64 = 2.0;
const BAND_RANGE_DB: f64 = 48.0;

const MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatGrid {
    pub bpm: f32,
    pub downbeat_ms: f64,
    pub confidence: f32,
    pub bar_confidence: f32,
}

impl BeatGrid {
    #[inline]
    pub fn beat_ms(&self) -> f64 {
        60_000.0 / (self.bpm as f64)
    }

    #[inline]
    pub fn bar_ms(&self) -> f64 {
        self.beat_ms() * (BEATS_PER_BAR as f64)
    }

    #[inline]
    pub fn downbeat_at_or_after(&self, time_ms: f64) -> f64 {
        let bar = self.bar_ms();
        self.downbeat_ms + ((time_ms - self.downbeat_ms) / bar - 1e-9).ceil() * bar
    }

    #[inline]
    pub fn downbeat_at_or_before(&self, time_ms: f64) -> f64 {
        let bar = self.bar_ms();
        self.downbeat_ms + ((time_ms - self.downbeat_ms) / bar + 1e-9).floor() * bar
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum EndingStyle {
    FadeOut = 0,
    Cold = 1,
    Natural = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum IntroStyle {
    Cold = 0,
    Build = 1,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhraseMark {
    pub ms: i64,
    pub shift_db: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowAnalysis {
    pub start_ms: i64,
    pub end_ms: i64,
    pub grid: Option<BeatGrid>,
    pub camelot_key: Option<CamelotKey>,
    pub key_confidence: f32,
    pub audible_start_ms: Option<i64>,
    pub audible_end_ms: Option<i64>,
    pub ending: EndingStyle,
    pub fade_start_ms: Option<i64>,
    pub intro: IntroStyle,
    pub phrases: Vec<PhraseMark>,
    /// Packed `low << 16 | mid << 8 | high`, one column per `BAND_COLUMN_MS`.
    pub bands: Vec<u32>,
}

struct Onsets {
    novelty: Vec<f32>,
    bass_novelty: Vec<f32>,
    rms_db: Vec<f32>,
    band_energy: [Vec<f64>; 3],
}

struct GridFit {
    bpm: f64,
    downbeat_frame: f64,
    confidence: f64,
    bar_confidence: f64,
}

pub fn analyze_window(pcm: &[f32], sample_rate: i32, start_ms: f64) -> WindowAnalysis {
    let sr = sample_rate.max(1) as f64;
    let end_ms = start_ms + (pcm.len() as f64) * 1000.0 / sr;
    let onsets = onset_frames(pcm, sample_rate.max(1));
    let frame_ms = (HOP as f64) * 1000.0 / sr;
    let frame_center_ms =
        |frame: f64| start_ms + (frame * (HOP as f64) + (ONSET_FFT / 2) as f64) * 1000.0 / sr;
    let onset_ms =
        |frame: f64| start_ms + (frame * (HOP as f64) + (ONSET_FFT * 7 / 8) as f64) * 1000.0 / sr;

    let level = LevelContour::new(&onsets.rms_db, frame_ms);
    let audible_start_ms = level.first_audible().map(|i| frame_center_ms(i as f64) as i64);
    let audible_end_ms = level.last_audible().map(|i| frame_center_ms(i as f64) as i64);
    let enough = pcm.len() >= (sample_rate.max(1) as usize) * MIN_ANALYSIS_SECONDS;

    let grid = if enough {
        fit_grid(&onsets, sr / (HOP as f64)).map(|fit| BeatGrid {
            bpm: fit.bpm as f32,
            downbeat_ms: onset_ms(fit.downbeat_frame),
            confidence: fit.confidence as f32,
            bar_confidence: fit.bar_confidence as f32,
        })
    } else {
        None
    };

    let key = if enough {
        estimate_key(pcm, sample_rate.max(1))
    } else {
        None
    };
    let fade_start_frame = level.fade_out_start();
    let ending = if fade_start_frame.is_some() {
        EndingStyle::FadeOut
    } else if level.ends_cold() {
        EndingStyle::Cold
    } else {
        EndingStyle::Natural
    };
    let intro = if level.starts_cold() {
        IntroStyle::Cold
    } else {
        IntroStyle::Build
    };
    let phrases = grid
        .map(|g| phrase_marks(&g, &onsets.rms_db, frame_center_ms))
        .unwrap_or_default();
    let bands = band_columns(&onsets.band_energy, frame_ms);

    WindowAnalysis {
        start_ms: start_ms as i64,
        end_ms: end_ms as i64,
        grid,
        camelot_key: key.map(|(k, _)| k),
        key_confidence: key.map_or(0.0, |(_, c)| c),
        audible_start_ms,
        audible_end_ms,
        ending,
        fade_start_ms: fade_start_frame.map(|i| frame_center_ms(i as f64) as i64),
        intro,
        phrases,
        bands,
    }
}

fn phrase_marks(
    grid: &BeatGrid,
    rms_db: &[f32],
    frame_ms: impl Fn(f64) -> f64,
) -> Vec<PhraseMark> {
    if rms_db.is_empty() {
        return Vec::new();
    }
    let first = frame_ms(0.0);
    let last = frame_ms((rms_db.len() - 1) as f64);
    if last <= first {
        return Vec::new();
    }
    let bar_ms = grid.bar_ms();
    let mut bars = Vec::new();
    let mut t = grid.downbeat_at_or_after(first);
    while t + bar_ms <= last {
        bars.push(t);
        t += bar_ms;
    }
    let levels: Vec<f64> = bars
        .iter()
        .map(|&start| {
            let from = (((start - first) / (last - first)) * ((rms_db.len() - 1) as f64)) as isize;
            let from = from.clamp(0, (rms_db.len() - 1) as isize) as usize;
            let until =
                (((start + bar_ms - first) / (last - first)) * ((rms_db.len() - 1) as f64)) as isize;
            let until = until.clamp((from + 1) as isize, rms_db.len() as isize) as usize;
            let mut power = 0.0;
            for &db in &rms_db[from..until] {
                power += 10.0_f64.powf((db as f64) / 10.0);
            }
            10.0 * (power / ((until - from) as f64) + 1e-12).log10()
        })
        .collect();

    let mut marks = Vec::new();
    if bars.len() >= PHRASE_SPAN * 2 {
        for k in PHRASE_SPAN..=(bars.len() - PHRASE_SPAN) {
            let before = levels[k - PHRASE_SPAN..k].iter().sum::<f64>() / (PHRASE_SPAN as f64);
            let after = levels[k..k + PHRASE_SPAN].iter().sum::<f64>() / (PHRASE_SPAN as f64);
            let shift = after - before;
            if shift.abs() >= PHRASE_MIN_DB {
                marks.push(PhraseMark {
                    ms: bars[k] as i64,
                    shift_db: shift as f32,
                });
            }
        }
    }
    marks
}

fn band_columns(band_energy: &[Vec<f64>; 3], frame_ms: f64) -> Vec<u32> {
    let frames = band_energy[0].len();
    let columns = (frames as f64 * frame_ms / (BAND_COLUMN_MS as f64)) as usize;
    if columns == 0 {
        return Vec::new();
    }
    let mut sums = [vec![0.0; columns], vec![0.0; columns], vec![0.0; columns]];
    let mut counts = vec![0usize; columns];
    for frame in 0..frames {
        let col = (frame as f64 * frame_ms / (BAND_COLUMN_MS as f64)) as usize;
        if col >= columns {
            break;
        }
        counts[col] += 1;
        for b in 0..3 {
            sums[b][col] += band_energy[b][frame];
        }
    }
    let mut top = f64::NEG_INFINITY;
    let mut db = [vec![0.0; columns], vec![0.0; columns], vec![0.0; columns]];
    for b in 0..3 {
        for col in 0..columns {
            let val = 10.0 * (sums[b][col] / (counts[col].max(1) as f64) + 1e-12).log10();
            db[b][col] = val;
            if val > top {
                top = val;
            }
        }
    }
    let mut out = Vec::with_capacity(columns);
    for col in 0..columns {
        let mut packed = 0u32;
        for b in 0..3 {
            let norm = ((db[b][col] - (top - BAND_RANGE_DB)) / BAND_RANGE_DB * 255.0)
                .round()
                .clamp(0.0, 255.0) as u32;
            packed |= norm << (16 - b * 8);
        }
        out.push(packed);
    }
    out
}

fn onset_frames(pcm: &[f32], sample_rate: i32) -> Onsets {
    let count = if pcm.len() < ONSET_FFT {
        0
    } else {
        (pcm.len() - ONSET_FFT) / HOP + 1
    };
    let mut novelty = vec![0.0f32; count];
    let mut bass = vec![0.0f32; count];
    let mut rms_db = vec![0.0f32; count];
    let mut band_energy = [vec![0.0f64; count], vec![0.0f64; count], vec![0.0f64; count]];
    let low_bin = (200.0 * (ONSET_FFT as f64) / (sample_rate as f64)) as usize;
    let high_bin = (2_000.0 * (ONSET_FFT as f64) / (sample_rate as f64)) as usize;
    let bass_bin = ((BASS_CUTOFF_HZ * (ONSET_FFT as f64) / (sample_rate as f64)) as usize).max(1);
    let window = hann(ONSET_FFT);
    let mut re = vec![0.0f64; ONSET_FFT];
    let mut im = vec![0.0f64; ONSET_FFT];
    let mut previous = vec![0.0f64; ONSET_FFT / 2];
    let mut previous_bass = 0.0;

    for frame in 0..count {
        let offset = frame * HOP;
        let mut energy = 0.0;
        for i in 0..ONSET_FFT {
            let s = pcm[offset + i] as f64;
            energy += s * s;
            re[i] = s * window[i];
            im[i] = 0.0;
        }
        rms_db[frame] = (10.0 * (energy / (ONSET_FFT as f64) + 1e-12).log10()) as f32;
        fft(&mut re, &mut im);
        let mut flux = 0.0;
        let mut bass_energy = 0.0;
        for bin in 1..(ONSET_FFT / 2) {
            let linear = re[bin].hypot(im[bin]);
            let magnitude = (1.0 + 1_000.0 * linear).ln();
            let rise = magnitude - previous[bin];
            if frame > 0 && rise > 0.0 {
                flux += rise;
            }
            previous[bin] = magnitude;
            let power = linear * linear;
            if bin <= bass_bin {
                bass_energy += power;
            }
            let b_idx = if bin <= low_bin {
                0
            } else if bin <= high_bin {
                1
            } else {
                2
            };
            band_energy[b_idx][frame] += power;
        }
        novelty[frame] = flux as f32;
        bass[frame] = (bass_energy - previous_bass).max(0.0) as f32;
        previous_bass = bass_energy;
    }

    Onsets {
        novelty: adaptive_threshold(&novelty, 16),
        bass_novelty: adaptive_threshold(&bass, 16),
        rms_db,
        band_energy,
    }
}

fn adaptive_threshold(signal: &[f32], radius: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; signal.len()];
    if signal.is_empty() {
        return out;
    }
    let mut sum = 0.0;
    let mut lo = 0usize;
    let mut hi_plus_1 = 0usize;
    let last = signal.len() - 1;
    for i in 0..signal.len() {
        let target_hi = last.min(i + radius);
        while hi_plus_1 <= target_hi {
            sum += signal[hi_plus_1] as f64;
            hi_plus_1 += 1;
        }
        let target_lo = i.saturating_sub(radius);
        while lo < target_lo {
            sum -= signal[lo] as f64;
            lo += 1;
        }
        let mean = sum / ((hi_plus_1 - lo) as f64);
        out[i] = ((signal[i] as f64) - mean).max(0.0) as f32;
    }
    out
}

fn fit_grid(onsets: &Onsets, frames_per_second: f64) -> Option<GridFit> {
    let novelty = &onsets.novelty;
    if (novelty.len() as f64) < frames_per_second * (MIN_ANALYSIS_SECONDS as f64)
        || novelty.iter().all(|&v| v == 0.0)
    {
        return None;
    }
    let coarse = coarse_period(novelty, frames_per_second)?;
    let mut best_period = coarse;
    let mut best_score = -1.0;
    for step in -30..=30 {
        let period = coarse * (1.0 + (step as f64) / 1_000.0);
        let (_, score) = best_phase(novelty, period, 0, novelty.len());
        if score > best_score {
            best_score = score;
            best_period = period;
        }
    }
    let (phase, _) = best_phase(novelty, best_period, 0, novelty.len());
    let mut beats = Vec::new();
    let mut cur = phase;
    while cur < (novelty.len() - 1) as f64 {
        beats.push(cur);
        cur += best_period;
    }
    if beats.len() < 16 {
        return None;
    }

    let hit_rate = beat_hit_rate(novelty, &beats);
    let half = novelty.len() / 2;
    let (first_half, _) = best_phase(novelty, best_period, 0, half);
    let (second_half, _) = best_phase(novelty, best_period, half, novelty.len());
    let drift = wrap(first_half - second_half, best_period).abs();
    let stable = drift <= best_period * 0.08;
    let mut confidence = ((hit_rate - 0.3) / 0.6).clamp(0.0, 1.0);
    if !stable {
        confidence *= 0.5;
    }

    let mut slot_scores = [0.0f64; BEATS_PER_BAR as usize];
    for (idx, &frame) in beats.iter().enumerate() {
        slot_scores[idx % (BEATS_PER_BAR as usize)] += peak_near(&onsets.bass_novelty, frame);
    }
    let mut ranked = [0usize, 1, 2, 3];
    ranked.sort_by(|&a, &b| slot_scores[b].total_cmp(&slot_scores[a]));
    let top = slot_scores[ranked[0]];
    let bar_confidence = if top <= 0.0 {
        0.0
    } else {
        ((top - slot_scores[ranked[1]]) / top).clamp(0.0, 1.0)
    };
    Some(GridFit {
        bpm: 60.0 * frames_per_second / best_period,
        downbeat_frame: beats[ranked[0]],
        confidence,
        bar_confidence,
    })
}

fn coarse_period(novelty: &[f32], frames_per_second: f64) -> Option<f64> {
    let min_lag = ((60.0 * frames_per_second / MAX_BPM).floor() as usize).max(2);
    let max_lag = (60.0 * frames_per_second / MIN_BPM).ceil() as usize;
    if max_lag + 2 >= novelty.len() {
        return None;
    }
    let mut weighted = vec![0.0f64; max_lag + 2];
    for lag in (min_lag - 1)..=(max_lag + 1) {
        let mut sum = 0.0;
        let limit = novelty.len() - lag;
        for t in 0..limit {
            sum += (novelty[t] as f64) * (novelty[t + lag] as f64);
        }
        let bpm = 60.0 * frames_per_second / (lag as f64);
        let octaves = (bpm / 120.0).log2();
        weighted[lag] = sum / (limit as f64) * (-0.5 * octaves * octaves).exp();
    }
    let mut best = min_lag;
    for lag in min_lag..=max_lag {
        if weighted[lag] > weighted[best] {
            best = lag;
        }
    }
    if weighted[best] <= 0.0 {
        return None;
    }
    let left = weighted[best - 1];
    let right = weighted[best + 1];
    let denom = left - 2.0 * weighted[best] + right;
    let offset = if denom == 0.0 {
        0.0
    } else {
        (0.5 * (left - right) / denom).clamp(-0.5, 0.5)
    };
    Some((best as f64) + offset)
}

fn best_phase(novelty: &[f32], period: f64, from: usize, until: usize) -> (f64, f64) {
    let mut best_phase = 0.0;
    let mut best_score = -1.0;
    let mut phase = 0.0;
    let end = until.saturating_sub(1) as f64;
    while phase < period {
        let mut sum = 0.0;
        let mut count = 0usize;
        let mut frame = (from as f64) + phase;
        while frame < end {
            sum += interpolate(novelty, frame);
            count += 1;
            frame += period;
        }
        let score = if count == 0 {
            0.0
        } else {
            sum / (count as f64)
        };
        if score > best_score {
            best_score = score;
            best_phase = (from as f64) + phase;
        }
        phase += 0.5;
    }
    (best_phase % period, best_score)
}

fn beat_hit_rate(novelty: &[f32], beats: &[f64]) -> f64 {
    let mut sorted = novelty.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() as f64 * 0.9) as usize).min(sorted.len() - 1);
    let threshold = sorted[idx] as f64;
    if threshold <= 0.0 {
        return 0.0;
    }
    let hits = beats
        .iter()
        .filter(|&&b| peak_near(novelty, b) > threshold)
        .count();
    (hits as f64) / (beats.len() as f64)
}

fn peak_near(signal: &[f32], frame: f64) -> f64 {
    let center = frame.round() as isize;
    let mut peak = 0.0f32;
    for i in (center - 1)..=(center + 1) {
        if i >= 0 && (i as usize) < signal.len() && signal[i as usize] > peak {
            peak = signal[i as usize];
        }
    }
    peak as f64
}

fn interpolate(signal: &[f32], position: f64) -> f64 {
    if position < 0.0 {
        return 0.0;
    }
    let index = position as usize;
    if index + 1 >= signal.len() {
        return 0.0;
    }
    let frac = position - (index as f64);
    (signal[index] as f64) * (1.0 - frac) + (signal[index + 1] as f64) * frac
}

fn wrap(value: f64, period: f64) -> f64 {
    let mut w = value % period;
    if w > period / 2.0 {
        w -= period;
    }
    if w < -period / 2.0 {
        w += period;
    }
    w
}

fn estimate_key(pcm: &[f32], sample_rate: i32) -> Option<(CamelotKey, f32)> {
    let mut chroma = [0.0f64; 12];
    let window = hann(CHROMA_FFT);
    let mut re = vec![0.0f64; CHROMA_FFT];
    let mut im = vec![0.0f64; CHROMA_FFT];
    let mut pitch_class_of_bin = vec![-1i32; CHROMA_FFT / 2];
    for (bin, slot) in pitch_class_of_bin.iter_mut().enumerate() {
        let hz = (bin as f64) * (sample_rate as f64) / (CHROMA_FFT as f64);
        if (65.0..=2_100.0).contains(&hz) {
            *slot = ((12.0 * (hz / 440.0).log2()).round() as i32 + 9).rem_euclid(12);
        }
    }
    let mut offset = 0usize;
    while offset + CHROMA_FFT <= pcm.len() {
        for i in 0..CHROMA_FFT {
            re[i] = (pcm[offset + i] as f64) * window[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut frame_chroma = [0.0f64; 12];
        for bin in 1..(CHROMA_FFT / 2) {
            let pc = pitch_class_of_bin[bin];
            if pc >= 0 {
                frame_chroma[pc as usize] += re[bin].hypot(im[bin]);
            }
        }
        let total: f64 = frame_chroma.iter().sum();
        if total > 1e-3 {
            for pc in 0..12 {
                chroma[pc] += frame_chroma[pc] / total;
            }
        }
        offset += CHROMA_FFT / 2;
    }
    if chroma.iter().sum::<f64>() <= 0.0 {
        return None;
    }
    let mut candidates: Vec<(CamelotKey, f64)> = Vec::with_capacity(24);
    for tonic in 0..12i32 {
        for minor in [false, true] {
            let profile = if minor { &MINOR_PROFILE } else { &MAJOR_PROFILE };
            let mut rotated = [0.0f64; 12];
            for pc in 0..12 {
                rotated[pc] = profile[(pc as i32 - tonic).rem_euclid(12) as usize];
            }
            if let Some(key) = camelot_for(tonic, minor) {
                candidates.push((key, pearson(&chroma, &rotated)));
            }
        }
    }
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (best_key, best_score) = candidates[0];
    let rival = candidates.iter().find(|(k, _)| k.number != best_key.number)?;
    let confidence = if best_score < 0.45 {
        0.0
    } else {
        ((best_score - rival.1) / 0.1).clamp(0.0, 1.0)
    };
    Some((best_key, confidence as f32))
}

fn pearson(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean_a = a.iter().sum::<f64>() / 12.0;
    let mean_b = b.iter().sum::<f64>() / 12.0;
    let mut num = 0.0;
    let mut sa = 0.0;
    let mut sb = 0.0;
    for i in 0..12 {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        num += da * db;
        sa += da * da;
        sb += db * db;
    }
    let denom = (sa * sb).sqrt();
    if denom == 0.0 {
        0.0
    } else {
        num / denom
    }
}

fn hann(size: usize) -> Vec<f64> {
    (0..size)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * (i as f64) / (size as f64)).cos())
        .collect()
}

/// In-place iterative radix-2 FFT; `re.len()` must be a power of two.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n == im.len() && n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut length = 2usize;
    while length <= n {
        let angle = -2.0 * PI / (length as f64);
        let w_re = angle.cos();
        let w_im = angle.sin();
        let mut start = 0usize;
        while start < n {
            let mut cur_re = 1.0;
            let mut cur_im = 0.0;
            for k in 0..(length / 2) {
                let a = start + k;
                let b = a + length / 2;
                let t_re = re[b] * cur_re - im[b] * cur_im;
                let t_im = re[b] * cur_im + im[b] * cur_re;
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
                let next_re = cur_re * w_re - cur_im * w_im;
                cur_im = cur_re * w_im + cur_im * w_re;
                cur_re = next_re;
            }
            start += length;
        }
        length <<= 1;
    }
}

struct LevelContour<'a> {
    raw: &'a [f32],
    frames_per_second: f64,
    smoothed: Vec<f64>,
    reference: f64,
    floor: f64,
}

impl<'a> LevelContour<'a> {
    fn new(raw: &'a [f32], frame_ms: f64) -> Self {
        let fps = 1000.0 / frame_ms;
        let radius = (fps * 0.5) as usize;
        let power: Vec<f64> = raw
            .iter()
            .map(|&db| 10.0_f64.powf((db as f64) / 10.0))
            .collect();
        let mut smoothed = vec![0.0f64; raw.len()];
        if !raw.is_empty() {
            let mut sum = 0.0;
            let mut lo = 0usize;
            let mut hi_plus_1 = 0usize;
            let last = raw.len() - 1;
            for i in 0..raw.len() {
                let target_hi = last.min(i + radius);
                while hi_plus_1 <= target_hi {
                    sum += power[hi_plus_1];
                    hi_plus_1 += 1;
                }
                let target_lo = i.saturating_sub(radius);
                while lo < target_lo {
                    sum -= power[lo];
                    lo += 1;
                }
                smoothed[i] = 10.0 * (sum / ((hi_plus_1 - lo) as f64) + 1e-12).log10();
            }
        }
        let raw_f64: Vec<f64> = raw.iter().map(|&v| v as f64).collect();
        let floor = SILENCE_FLOOR_DB.max(percentile(&raw_f64, 0.95) - SILENCE_BELOW_PEAK_DB);
        let reference = percentile(&smoothed, 0.9);
        Self {
            raw,
            frames_per_second: fps,
            smoothed,
            reference,
            floor,
        }
    }

    fn first_audible(&self) -> Option<usize> {
        self.raw.iter().position(|&v| (v as f64) >= self.floor)
    }

    fn last_audible(&self) -> Option<usize> {
        self.raw.iter().rposition(|&v| (v as f64) >= self.floor)
    }

    fn starts_cold(&self) -> bool {
        let Some(start) = self.first_audible() else {
            return false;
        };
        let until = self
            .smoothed
            .len()
            .min(start + (self.frames_per_second * 1.5) as usize);
        self.smoothed[start..until]
            .iter()
            .any(|&v| v >= self.reference - 6.0)
    }

    fn ends_cold(&self) -> bool {
        let Some(end) = self.last_audible() else {
            return false;
        };
        let from = end.saturating_sub(self.frames_per_second as usize);
        self.smoothed[from..=end]
            .iter()
            .any(|&v| v >= self.reference - 6.0)
    }

    fn fade_out_start(&self) -> Option<usize> {
        let end = self.last_audible()?;
        let start = (0..=end)
            .rev()
            .find(|&i| self.smoothed[i] >= self.reference - 3.0)?;
        if ((end - start) as f64) < self.frames_per_second * 4.0 {
            return None;
        }
        let near_end = start.max(end.saturating_sub(self.frames_per_second as usize));
        if self.smoothed[near_end] > self.reference - 15.0 {
            return None;
        }
        let mut lowest = self.smoothed[start];
        for i in start..=end {
            if self.smoothed[i] > lowest + 3.0 {
                return None;
            }
            if self.smoothed[i] < lowest {
                lowest = self.smoothed[i];
            }
        }
        Some(start)
    }
}

fn percentile(values: &[f64], fraction: f64) -> f64 {
    if values.is_empty() {
        return -120.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() as f64 * fraction) as usize).min(sorted.len() - 1);
    sorted[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_120_bpm_click_track() {
        let sr = 11_025;
        let len = sr * 12;
        let mut pcm = vec![0.0f32; len];
        // Click every 0.5 s = 120 BPM with stronger downbeat every 4 beats.
        let beat_samples = sr / 2;
        let mut idx = 0;
        let mut beat = 0;
        while idx + 900 < len {
            let amp = if beat % 4 == 0 { 1.0 } else { 0.6 };
            // Wide enough kick decay so >10% of onset frames are non-zero,
            // matching TrackAnalyzer's 90th-percentile hit-rate threshold.
            for k in 0..850 {
                let env = (-(k as f64) / 220.0).exp() as f32;
                let tone = (2.0 * PI * 80.0 * k as f64 / sr as f64).sin() as f32;
                pcm[idx + k] = amp * env * tone;
            }
            idx += beat_samples;
            beat += 1;
        }
        // Subtle bed so frames between kicks stay above exact numerical zero.
        for (i, sample) in pcm.iter_mut().enumerate() {
            *sample += (2.0 * PI * 440.0 * i as f64 / sr as f64).sin() as f32 * 0.002;
        }
        let analysis = analyze_window(&pcm, sr as i32, 0.0);
        let grid = analysis.grid.expect("expected beat grid");
        assert!((grid.bpm - 120.0).abs() < 3.0, "got bpm={}", grid.bpm);
        assert!(grid.confidence > 0.5, "got conf={}", grid.confidence);
    }
}
