// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Linear-phase Kaiser-windowed FIR decimator converting 1-bit DSD bitstreams
//! (DSD64/128/256/512) into 32-bit float PCM.
//!
//! Direct Rust port of `app/src/main/cpp/dsd/DsdDecimator.{h,cpp}`.

use std::f64::consts::PI;

const LUT_GROUPS_PER_16X: usize = 16;
const SACD_GAIN: f32 = 1.65;

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half_x = x * 0.5;
    for k in 1..=24 {
        let kd = k as f64;
        let step = half_x / kd;
        term *= step * step;
        sum += term;
        if term < sum * 1e-15 {
            break;
        }
    }
    sum
}

#[inline]
fn sanitize_decimation(decimation: i32) -> i32 {
    match decimation {
        8 | 16 | 32 | 64 | 128 => decimation,
        _ => 16,
    }
}

#[inline]
fn reverse_bits(mut b: u8) -> u8 {
    b = ((b & 0xF0) >> 4) | ((b & 0x0F) << 4);
    b = ((b & 0xCC) >> 2) | ((b & 0x33) << 2);
    b = ((b & 0xAA) >> 1) | ((b & 0x55) << 1);
    b
}

pub struct DsdDecimator {
    channel_count: i32,
    decimation_factor: i32,
    lsb_first: bool,
    step_bytes: usize,
    filter_bytes: usize,
    lut: Vec<f32>,
    history: Vec<u8>,
    ring_write_pos: usize,
    byte_phase: usize,
}

impl DsdDecimator {
    pub fn new(channel_count: i32, decimation_factor: i32, lsb_first: bool) -> Self {
        let ch = channel_count.clamp(1, 8);
        let dec = sanitize_decimation(decimation_factor);
        let step_bytes = (dec / 8) as usize;
        let scale = ((dec / 16) as usize).max(1);
        let filter_bytes = LUT_GROUPS_PER_16X * scale;
        let mut decimator = Self {
            channel_count: ch,
            decimation_factor: dec,
            lsb_first,
            step_bytes,
            filter_bytes,
            lut: Vec::new(),
            history: vec![0x55; (ch as usize) * filter_bytes],
            ring_write_pos: 0,
            byte_phase: 0,
        };
        decimator.build_filter_tables();
        decimator
    }

    pub fn reset(&mut self) {
        // Alternating 0x55/0xAA represents zero DC offset in 1-bit PDM/DSD.
        self.history.fill(0x55);
        self.ring_write_pos = 0;
        self.byte_phase = 0;
    }

    #[inline]
    pub fn max_output_frames(&self, input_byte_frames: usize) -> usize {
        if self.step_bytes == 0 {
            return 0;
        }
        (input_byte_frames + self.byte_phase + self.step_bytes - 1) / self.step_bytes
    }

    #[inline]
    pub fn channel_count(&self) -> i32 {
        self.channel_count
    }

    #[inline]
    pub fn decimation_factor(&self) -> i32 {
        self.decimation_factor
    }

    fn build_filter_tables(&mut self) {
        let num_taps = self.filter_bytes * 8;
        let mut taps = vec![0.0_f64; num_taps];
        let cutoff_normalized = 0.25 / (self.decimation_factor as f64);
        const BETA: f64 = 9.0;
        let i0_beta = bessel_i0(BETA);
        let half_n = ((num_taps - 1) as f64) * 0.5;

        let mut tap_sum = 0.0;
        for (i, tap) in taps.iter_mut().enumerate() {
            let n = (i as f64) - half_n;
            let sinc = if n.abs() < 1e-9 {
                2.0 * cutoff_normalized
            } else {
                (2.0 * PI * cutoff_normalized * n).sin() / (PI * n)
            };
            let ratio = n / half_n;
            let arg = (1.0 - ratio * ratio).max(0.0);
            let win = bessel_i0(BETA * arg.sqrt()) / i0_beta;
            let w = sinc * win;
            *tap = w;
            tap_sum += w;
        }

        let gain_scale = if tap_sum > 1e-12 {
            (SACD_GAIN as f64) / tap_sum
        } else {
            1.0
        };
        for tap in &mut taps {
            *tap *= gain_scale;
        }

        self.lut.resize(self.filter_bytes * 256, 0.0);
        for byte_idx in 0..self.filter_bytes {
            let row = &mut self.lut[byte_idx * 256..(byte_idx + 1) * 256];
            let tap_base = byte_idx * 8;
            for (byte_val, slot) in row.iter_mut().enumerate() {
                let ordered = if self.lsb_first {
                    reverse_bits(byte_val as u8)
                } else {
                    byte_val as u8
                };
                let mut acc = 0.0;
                for bit in 0..8 {
                    let is_one = ((ordered >> (7 - bit)) & 0x01) != 0;
                    let sym = if is_one { 1.0 } else { -1.0 };
                    acc += sym * taps[tap_base + bit];
                }
                *slot = acc as f32;
            }
        }
    }

    #[inline]
    fn convolve_channel(&self, ch: usize) -> f32 {
        let ch_hist = &self.history[ch * self.filter_bytes..(ch + 1) * self.filter_bytes];
        let mut acc = 0.0_f32;
        let mut ring_idx = self.ring_write_pos;
        for g in 0..self.filter_bytes {
            let byte_val = ch_hist[ring_idx] as usize;
            acc += self.lut[g * 256 + byte_val];
            ring_idx += 1;
            if ring_idx == self.filter_bytes {
                ring_idx = 0;
            }
        }
        acc.clamp(-1.0, 1.0)
    }

    /// Processes interleaved DSD byte-frames (`frame_bytes * channel_count` bytes).
    /// Returns the number of output PCM frames written into `out_pcm`.
    pub fn process_interleaved(
        &mut self,
        input: &[u8],
        frame_bytes: usize,
        out_pcm: &mut [f32],
    ) -> usize {
        if frame_bytes == 0 {
            return 0;
        }
        let channels = self.channel_count as usize;
        if input.len() < frame_bytes * channels {
            return 0;
        }
        if out_pcm.len() < self.max_output_frames(frame_bytes) * channels {
            return 0;
        }
        let mut produced = 0usize;
        for i in 0..frame_bytes {
            let base = i * channels;
            for ch in 0..channels {
                self.history[ch * self.filter_bytes + self.ring_write_pos] = input[base + ch];
            }
            self.ring_write_pos += 1;
            if self.ring_write_pos == self.filter_bytes {
                self.ring_write_pos = 0;
            }
            self.byte_phase += 1;
            if self.byte_phase >= self.step_bytes {
                self.byte_phase = 0;
                let out_base = produced * channels;
                for ch in 0..channels {
                    out_pcm[out_base + ch] = self.convolve_channel(ch);
                }
                produced += 1;
            }
        }
        produced
    }

    /// Processes planar channel blocks (DSF layout). Missing planes (`None`)
    /// are treated as zero-DC silence (`0x55`).
    pub fn process_planar(
        &mut self,
        channel_planes: &[Option<&[u8]>],
        block_bytes: usize,
        out_pcm: &mut [f32],
    ) -> usize {
        if block_bytes == 0 {
            return 0;
        }
        let channels = self.channel_count as usize;
        if channel_planes.len() < channels {
            return 0;
        }
        if out_pcm.len() < self.max_output_frames(block_bytes) * channels {
            return 0;
        }
        let mut produced = 0usize;
        for i in 0..block_bytes {
            for ch in 0..channels {
                let sample = channel_planes[ch]
                    .and_then(|plane| plane.get(i).copied())
                    .unwrap_or(0x55);
                self.history[ch * self.filter_bytes + self.ring_write_pos] = sample;
            }
            self.ring_write_pos += 1;
            if self.ring_write_pos == self.filter_bytes {
                self.ring_write_pos = 0;
            }
            self.byte_phase += 1;
            if self.byte_phase >= self.step_bytes {
                self.byte_phase = 0;
                let out_base = produced * channels;
                for ch in 0..channels {
                    out_pcm[out_base + ch] = self.convolve_channel(ch);
                }
                produced += 1;
            }
        }
        produced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternating_silence_produces_near_zero_pcm() {
        let mut dec = DsdDecimator::new(2, 16, false);
        let input = vec![0x55u8; 64 * 2];
        let mut out = vec![0.0f32; dec.max_output_frames(64) * 2];
        let frames = dec.process_interleaved(&input, 64, &mut out);
        assert_eq!(frames, 32);
        assert!(out.iter().all(|s| s.abs() < 0.02));
    }

    #[test]
    fn interleaved_and_planar_match_and_reset_works() {
        let left: Vec<u8> = (0..32u8).map(|i| if i % 2 == 0 { 0xFF } else { 0xAA }).collect();
        let right: Vec<u8> = (0..32u8).map(|i| if i % 2 == 0 { 0x00 } else { 0x55 }).collect();
        let mut interleaved = Vec::with_capacity(64);
        for i in 0..32 {
            interleaved.push(left[i]);
            interleaved.push(right[i]);
        }

        let mut d1 = DsdDecimator::new(2, 16, true);
        let mut d2 = DsdDecimator::new(2, 16, true);
        let mut o1 = vec![0.0f32; d1.max_output_frames(32) * 2];
        let mut o2 = vec![0.0f32; d2.max_output_frames(32) * 2];
        let f1 = d1.process_interleaved(&interleaved, 32, &mut o1);
        let f2 = d2.process_planar(&[Some(&left), Some(&right)], 32, &mut o2);
        assert_eq!(f1, f2);
        assert_eq!(o1, o2);

        d1.reset();
        assert_eq!(d1.max_output_frames(2), 1);
    }
}
