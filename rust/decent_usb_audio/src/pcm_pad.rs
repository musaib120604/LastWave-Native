// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Pure-Rust PCM conversion, bit-depth padding/packing, and USB ISO timing math.
//!
//! Direct Rust port of the platform-independent logic in
//! `audio/decent-usb-audio-driver/src/main/jni/usb-audio-output.{h,cpp}`.

pub const USB_AUDIO_PACKETS_PER_URB: usize = 8;
pub const USB_AUDIO_URB_BUFFER_SIZE: usize = 16_384;
pub const MAX_BUFFER_MS: i32 = 480;

// Linux <linux/usb/ch9.h> speed values.
pub const USB_SPEED_FULL: i32 = 2;
pub const USB_SPEED_HIGH: i32 = 3;
pub const USB_SPEED_SUPER: i32 = 5;
pub const USB_SPEED_SUPER_PLUS: i32 = 6;

#[inline]
fn clamp_unit(v: f32) -> f32 {
    v.clamp(-1.0, 1.0)
}

#[inline]
pub fn is_supported_usb_speed(speed: i32) -> bool {
    matches!(
        speed,
        USB_SPEED_FULL | USB_SPEED_HIGH | USB_SPEED_SUPER | USB_SPEED_SUPER_PLUS
    )
}

#[inline]
pub fn packet_period_microframes(usb_speed: i32, data_interval: i32) -> i32 {
    let exponent = data_interval.clamp(1, 16) - 1;
    let base: i32 = if usb_speed == USB_SPEED_FULL { 8 } else { 1 };
    base.checked_shl(exponent as u32).unwrap_or(i32::MAX)
}

#[inline]
pub fn buffer_urb_count(usb_speed: i32, data_interval: i32, buffer_ms: i32) -> usize {
    let urb_us = (packet_period_microframes(usb_speed, data_interval) as i64)
        .saturating_mul(125)
        .saturating_mul(USB_AUDIO_PACKETS_PER_URB as i64)
        .max(1);
    let requested_us = (buffer_ms.clamp(40, MAX_BUFFER_MS) as i64) * 1000;
    ((requested_us + urb_us - 1) / urb_us) as usize
}

#[inline]
pub fn compute_slot_bytes(max_packet_size: i32) -> usize {
    let max_packet_bytes = USB_AUDIO_URB_BUFFER_SIZE / USB_AUDIO_PACKETS_PER_URB;
    if max_packet_size > 0 {
        (max_packet_size as usize).min(max_packet_bytes) * USB_AUDIO_PACKETS_PER_URB
    } else {
        USB_AUDIO_URB_BUFFER_SIZE
    }
}

/// Parses a 3-byte (Q10.14) or 4-byte (Q16.16) USB async feedback packet and
/// returns the calibrated frames-per-microframe if within +/-1% of nominal.
pub fn calibrate_fpmf(
    feedback_bytes: &[u8],
    feedback_packet_size: usize,
    usb_speed: i32,
    data_interval: i32,
    sample_rate: i32,
) -> Option<f64> {
    if feedback_bytes.len() < feedback_packet_size || feedback_packet_size < 3 {
        return None;
    }
    let mut raw = (feedback_bytes[0] as u32)
        | ((feedback_bytes[1] as u32) << 8)
        | ((feedback_bytes[2] as u32) << 16);
    if feedback_packet_size == 4 {
        raw |= (feedback_bytes[3] as u32) << 24;
    }
    let denom = if feedback_packet_size == 3 {
        16_384.0
    } else {
        65_536.0
    };
    let period_mf = packet_period_microframes(usb_speed, data_interval) as f64;
    let period = if usb_speed == USB_SPEED_FULL {
        period_mf / 8.0
    } else {
        period_mf
    };
    let nominal = (sample_rate as f64) * period_mf / 8000.0;
    let candidate = (raw as f64 / denom) * period;
    if candidate > nominal * 0.99 && candidate < nominal * 1.01 {
        Some(candidate)
    } else {
        None
    }
}

/// Bit-exact float -> Int16 LE matching FFmpeg `libswresample` normalization.
pub fn convert_f32_to_i16(src: &[f32], dst: &mut [u8]) {
    for (&sample, out) in src.iter().zip(dst.chunks_exact_mut(2)) {
        let s = clamp_unit(sample) * 32768.0;
        let v = s.round_ties_even().clamp(-32768.0, 32767.0) as i16;
        out.copy_from_slice(&v.to_le_bytes());
    }
}

/// Bit-exact float -> packed Int24 LE.
pub fn convert_f32_to_i24(src: &[f32], dst: &mut [u8]) {
    for (&sample, out) in src.iter().zip(dst.chunks_exact_mut(3)) {
        let s = clamp_unit(sample) * 8_388_608.0;
        let v = s.round_ties_even().clamp(-8_388_608.0, 8_388_607.0) as i32;
        out[0] = (v & 0xFF) as u8;
        out[1] = ((v >> 8) & 0xFF) as u8;
        out[2] = ((v >> 16) & 0xFF) as u8;
    }
}

/// Bit-exact float -> Int32 LE (using `f64` for 53-bit mantissa precision).
pub fn convert_f32_to_i32(src: &[f32], dst: &mut [u8]) {
    for (&sample, out) in src.iter().zip(dst.chunks_exact_mut(4)) {
        let s = (clamp_unit(sample) as f64) * 2_147_483_648.0;
        let v = s.round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
        out.copy_from_slice(&v.to_le_bytes());
    }
}

/// 16-bit LE -> 24-bit packed LE (zero-fill LSB byte).
pub fn pad_i16_to_i24(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        dst[i * 3] = 0;
        dst[i * 3 + 1] = src[i * 2];
        dst[i * 3 + 2] = src[i * 2 + 1];
    }
}

/// 16-bit LE -> 32-bit LE (shift left 16).
pub fn pad_i16_to_i32(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        let s = i16::from_le_bytes([src[i * 2], src[i * 2 + 1]]);
        let v = ((s as i32) as u32) << 16;
        dst[i * 4..i * 4 + 4].copy_from_slice(&(v as i32).to_le_bytes());
    }
}

/// 32-bit LE (24-bit sign-extended) -> 32-bit LE (shift left 8).
pub fn shift_i32_from_24(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        let s = i32::from_le_bytes([src[i * 4], src[i * 4 + 1], src[i * 4 + 2], src[i * 4 + 3]]);
        let v = (s as u32) << 8;
        dst[i * 4..i * 4 + 4].copy_from_slice(&(v as i32).to_le_bytes());
    }
}

/// 24-bit packed LE -> 32-bit LE (sign-extend + shift left 8).
pub fn pad_i24_to_i32(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        let mut u = (src[i * 3] as u32)
            | ((src[i * 3 + 1] as u32) << 8)
            | ((src[i * 3 + 2] as u32) << 16);
        if (u & 0x0080_0000) != 0 {
            u |= 0xFF00_0000;
        }
        let v = (u << 8) as i32;
        dst[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// 32-bit LE -> 24-bit packed LE (top 3 bytes).
pub fn pack_i32_to_i24(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        dst[i * 3] = src[i * 4 + 1];
        dst[i * 3 + 1] = src[i * 4 + 2];
        dst[i * 3 + 2] = src[i * 4 + 3];
    }
}

/// 24-bit packed LE -> 16-bit LE (top 2 bytes).
pub fn pack_i24_to_i16(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        dst[i * 2] = src[i * 3 + 1];
        dst[i * 2 + 1] = src[i * 3 + 2];
    }
}

/// 32-bit LE -> 16-bit LE (top 2 bytes).
pub fn pack_i32_to_i16(src: &[u8], dst: &mut [u8], num_samples: usize) {
    for i in 0..num_samples {
        dst[i * 2] = src[i * 4 + 2];
        dst[i * 2 + 1] = src[i * 4 + 3];
    }
}

/// Converts raw integer PCM from `input_bit_depth` to `output_bit_depth`.
/// Returns `false` for unsupported conversions.
pub fn convert_raw_bit_depth(
    src: &[u8],
    dst: &mut [u8],
    input_bit_depth: i32,
    output_bit_depth: i32,
    num_samples: usize,
) -> bool {
    if input_bit_depth == output_bit_depth {
        let bps = (input_bit_depth / 8).max(0) as usize;
        let bytes = num_samples * bps;
        if src.len() < bytes || dst.len() < bytes {
            return false;
        }
        dst[..bytes].copy_from_slice(&src[..bytes]);
        return true;
    }
    match (input_bit_depth, output_bit_depth) {
        (16, 24) => pad_i16_to_i24(src, dst, num_samples),
        (16, 32) => pad_i16_to_i32(src, dst, num_samples),
        (24, 32) => pad_i24_to_i32(src, dst, num_samples),
        (32, 24) => pack_i32_to_i24(src, dst, num_samples),
        (24, 16) => pack_i24_to_i16(src, dst, num_samples),
        (32, 16) => pack_i32_to_i16(src, dst, num_samples),
        _ => return false,
    }
    true
}

#[derive(Debug, PartialEq, Eq)]
pub enum UrbPlanResult {
    Ready {
        packet_sizes: [i32; USB_AUDIO_PACKETS_PER_URB],
        total_bytes: usize,
    },
    NeedMoreData,
    PacketTooLarge {
        bytes: i32,
        max_packet_size: i32,
    },
}

/// Plans one full 8-packet ISO URB using the fractional frame accumulator.
/// Rolls back `frame_accumulator` whenever fewer than 8 full packets fit.
pub fn plan_urb_packets(
    frame_accumulator: &mut f64,
    fpmf: f64,
    bytes_per_frame: usize,
    max_packet_size: i32,
    slot_bytes: usize,
    available_bytes: usize,
) -> UrbPlanResult {
    let saved = *frame_accumulator;
    let mut packet_sizes = [0i32; USB_AUDIO_PACKETS_PER_URB];
    let mut urb_bytes = 0usize;

    for slot in &mut packet_sizes {
        let remaining = available_bytes.saturating_sub(urb_bytes);
        if remaining == 0 {
            *frame_accumulator = saved;
            return UrbPlanResult::NeedMoreData;
        }
        *frame_accumulator += fpmf;
        let frames = *frame_accumulator as i32;
        *frame_accumulator -= frames as f64;
        let b = (frames as usize).saturating_mul(bytes_per_frame);
        if max_packet_size > 0 && b > max_packet_size as usize {
            *frame_accumulator = saved;
            return UrbPlanResult::PacketTooLarge {
                bytes: b as i32,
                max_packet_size,
            };
        }
        if urb_bytes + b > slot_bytes || b > remaining {
            *frame_accumulator = saved;
            return UrbPlanResult::NeedMoreData;
        }
        *slot = b as i32;
        urb_bytes += b;
    }

    if urb_bytes == 0 {
        *frame_accumulator = saved;
        UrbPlanResult::NeedMoreData
    } else {
        UrbPlanResult::Ready {
            packet_sizes,
            total_bytes: urb_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_and_packing_round_trips() {
        let s16 = [0x34u8, 0x12, 0x00, 0x80];
        let mut s24 = [0u8; 6];
        let mut s32 = [0u8; 8];
        pad_i16_to_i24(&s16, &mut s24, 2);
        assert_eq!(s24, [0x00, 0x34, 0x12, 0x00, 0x00, 0x80]);

        pad_i16_to_i32(&s16, &mut s32, 2);
        assert_eq!(s32, [0x00, 0x00, 0x34, 0x12, 0x00, 0x00, 0x00, 0x80]);

        let mut back24 = [0u8; 6];
        pack_i32_to_i24(&s32, &mut back24, 2);
        assert_eq!(back24, s24);

        let mut back16 = [0u8; 4];
        pack_i24_to_i16(&back24, &mut back16, 2);
        assert_eq!(back16, s16);

        let mut from24 = [0u8; 8];
        pad_i24_to_i32(&s24, &mut from24, 2);
        assert_eq!(from24, s32);

        let mut shifted = [0u8; 8];
        let r24 = 0x0012_3400i32.to_le_bytes();
        let neg = (-1i32).to_le_bytes();
        let mut in32 = [0u8; 8];
        in32[..4].copy_from_slice(&r24);
        in32[4..].copy_from_slice(&neg);
        shift_i32_from_24(&in32, &mut shifted, 2);
        assert_eq!(&shifted[..4], &0x1234_0000i32.to_le_bytes());
        assert_eq!(&shifted[4..], &(-256i32).to_le_bytes());
    }

    #[test]
    fn float_conversion_and_clamping() {
        let samples = [-2.0f32, 0.0, 1.0];
        let mut b16 = [0u8; 6];
        convert_f32_to_i16(&samples, &mut b16);
        assert_eq!(i16::from_le_bytes([b16[0], b16[1]]), -32768);
        assert_eq!(i16::from_le_bytes([b16[2], b16[3]]), 0);
        assert_eq!(i16::from_le_bytes([b16[4], b16[5]]), 32767);

        let mut b32 = [0u8; 12];
        convert_f32_to_i32(&samples, &mut b32);
        assert_eq!(i32::from_le_bytes(b32[0..4].try_into().unwrap()), i32::MIN);
        assert_eq!(i32::from_le_bytes(b32[8..12].try_into().unwrap()), i32::MAX);
    }

    #[test]
    fn usb_timing_feedback_and_urb_planner() {
        assert_eq!(packet_period_microframes(USB_SPEED_HIGH, 1), 1);
        assert_eq!(packet_period_microframes(USB_SPEED_FULL, 1), 8);
        assert_eq!(buffer_urb_count(USB_SPEED_HIGH, 1, 480), 480);

        // 44100 Hz at high speed: nominal fpmf = 5.5125, Q16.16 = 361267.
        let q16 = (5.5125f64 * 65_536.0).round() as u32;
        let cal = calibrate_fpmf(&q16.to_le_bytes(), 4, USB_SPEED_HIGH, 1, 44_100).unwrap();
        assert!((cal - 5.5125).abs() < 0.001);

        let mut acc = 0.0;
        let res = plan_urb_packets(&mut acc, 6.0, 8, 256, 4096, 384);
        assert_eq!(
            res,
            UrbPlanResult::Ready {
                packet_sizes: [48; 8],
                total_bytes: 384,
            }
        );

        let mut acc2 = 0.25;
        let short = plan_urb_packets(&mut acc2, 6.0, 8, 256, 4096, 100);
        assert_eq!(short, UrbPlanResult::NeedMoreData);
        assert_eq!(acc2, 0.25);
    }
}
