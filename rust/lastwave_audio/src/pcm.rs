// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Little-endian interleaved PCM conversion to normalized `f32`.
//!
//! Direct Rust port of `app/src/main/cpp/PcmConverter.h`. Never allocates.

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcmFormat {
    Int16 = 0,
    PackedInt24 = 1,
    Int32 = 2,
    Float32 = 3,
}

impl PcmFormat {
    #[inline]
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Int16),
            1 => Some(Self::PackedInt24),
            2 => Some(Self::Int32),
            3 => Some(Self::Float32),
            _ => None,
        }
    }

    #[inline]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::Int16 => 2,
            Self::PackedInt24 => 3,
            Self::Int32 | Self::Float32 => 4,
        }
    }
}

/// Converts little-endian interleaved PCM bytes into normalized `f32` samples.
///
/// Returns `false` if `input` does not contain enough bytes for `output.len()`
/// samples in `format`. Handles arbitrary byte alignment without UB.
pub fn to_float(input: &[u8], format: PcmFormat, output: &mut [f32]) -> bool {
    let bps = format.bytes_per_sample();
    let needed = match output.len().checked_mul(bps) {
        Some(n) => n,
        None => return false,
    };
    if input.len() < needed {
        return false;
    }

    match format {
        PcmFormat::Int16 => {
            const SCALE_16: f32 = 1.0 / 32768.0;
            for (dst, chunk) in output.iter_mut().zip(input.chunks_exact(2)) {
                let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
                *dst = (sample as f32) * SCALE_16;
            }
        }
        PcmFormat::PackedInt24 => {
            const SCALE_24: f32 = 1.0 / 8388608.0;
            for (dst, chunk) in output.iter_mut().zip(input.chunks_exact(3)) {
                let mut raw =
                    (chunk[0] as u32) | ((chunk[1] as u32) << 8) | ((chunk[2] as u32) << 16);
                if (raw & 0x0080_0000) != 0 {
                    raw |= 0xFF00_0000;
                }
                *dst = ((raw as i32) as f32) * SCALE_24;
            }
        }
        PcmFormat::Int32 => {
            const SCALE_32: f32 = 1.0 / 2147483648.0;
            for (dst, chunk) in output.iter_mut().zip(input.chunks_exact(4)) {
                let sample = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *dst = (sample as f32) * SCALE_32;
            }
        }
        PcmFormat::Float32 => {
            for (dst, chunk) in output.iter_mut().zip(input.chunks_exact(4)) {
                let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *dst = sanitize_float(value);
            }
        }
    }
    true
}

/// Sanitizes float samples in place, matching `PcmConverter::toFloat` when
/// `input == output`.
#[inline]
pub fn sanitize_float_in_place(samples: &mut [f32]) {
    for sample in samples {
        *sample = sanitize_float(*sample);
    }
}

#[inline]
fn sanitize_float(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_all_formats_including_unaligned() {
        let mut out = [0.0f32; 3];

        // Leading pad byte forces unaligned input slices.
        let i16_bytes = [0xAAu8, 0x00, 0x80, 0x00, 0x00, 0xFF, 0x7F];
        assert!(to_float(&i16_bytes[1..], PcmFormat::Int16, &mut out));
        assert_eq!(out[0], -1.0);
        assert_eq!(out[1], 0.0);
        assert!((out[2] - (32767.0 / 32768.0)).abs() < 1e-7);

        let i24_bytes = [0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x7F];
        assert!(to_float(&i24_bytes, PcmFormat::PackedInt24, &mut out));
        assert_eq!(out[0], -1.0);
        assert_eq!(out[1], 0.0);
        assert!((out[2] - (8388607.0 / 8388608.0)).abs() < 1e-7);

        let mut i32_bytes = Vec::new();
        i32_bytes.extend_from_slice(&i32::MIN.to_le_bytes());
        i32_bytes.extend_from_slice(&0i32.to_le_bytes());
        i32_bytes.extend_from_slice(&i32::MAX.to_le_bytes());
        assert!(to_float(&i32_bytes, PcmFormat::Int32, &mut out));
        assert_eq!(out[0], -1.0);
        assert_eq!(out[1], 0.0);
        assert_eq!(out[2], 1.0);

        let mut f32_bytes = Vec::new();
        f32_bytes.extend_from_slice(&f32::NAN.to_le_bytes());
        f32_bytes.extend_from_slice(&2.5f32.to_le_bytes());
        f32_bytes.extend_from_slice(&(-1.5f32).to_le_bytes());
        assert!(to_float(&f32_bytes, PcmFormat::Float32, &mut out));
        assert_eq!(out, [0.0, 1.0, -1.0]);
    }

    #[test]
    fn rejects_short_input() {
        let mut out = [0.0f32; 2];
        assert!(!to_float(&[0u8; 3], PcmFormat::Int16, &mut out));
    }
}
