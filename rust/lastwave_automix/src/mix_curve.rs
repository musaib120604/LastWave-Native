// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Dual-deck crossfade gain curves with midpoint peak capping.
//!
//! Direct Rust port of `playback/automix/engine/MixCurve.kt`.

use std::f64::consts::PI;

pub const MAX_SUM: f32 = 1.2;
pub const MAX_SUM_BASS_SWAP: f32 = 1.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum MixShape {
    EqualPower = 0,
    HoldOutgoing = 1,
    BassSwap = 2,
}

impl MixShape {
    #[inline]
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::EqualPower),
            1 => Some(Self::HoldOutgoing),
            2 => Some(Self::BassSwap),
            _ => None,
        }
    }
}

/// Returns `(outgoing_gain, incoming_gain)` at progress `p` in `0.0..=1.0`.
pub fn gains(p: f32, shape: MixShape) -> (f32, f32) {
    let t = p.clamp(0.0, 1.0);
    let tf = t as f64;
    let (outgoing, incoming) = match shape {
        MixShape::EqualPower => (
            (tf * PI / 2.0).cos() as f32,
            (tf * PI / 2.0).sin() as f32,
        ),
        MixShape::HoldOutgoing => (1.0 - t * t * t * t, (tf * PI / 2.0).sin() as f32),
        MixShape::BassSwap => {
            if t < 0.5 {
                (1.0, (tf * PI).sin() as f32)
            } else {
                (((tf - 0.5) * PI).cos() as f32, 1.0)
            }
        }
    };
    let cap = if shape == MixShape::BassSwap {
        MAX_SUM_BASS_SWAP
    } else {
        MAX_SUM
    };
    let sum = incoming + outgoing;
    let trim = if sum > cap { cap / sum } else { 1.0 };
    (outgoing * trim, incoming * trim)
}

/// Progress at which the incoming deck becomes the primary displayed track.
#[inline]
pub const fn hand_over_point(shape: MixShape) -> f32 {
    match shape {
        MixShape::EqualPower | MixShape::BassSwap => 0.5,
        MixShape::HoldOutgoing => 0.85,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midpoint_respects_caps_and_endpoints() {
        assert_eq!(gains(0.0, MixShape::EqualPower), (1.0, 0.0));
        let (o_end, i_end) = gains(1.0, MixShape::EqualPower);
        assert!(o_end.abs() < 1e-6 && (i_end - 1.0).abs() < 1e-6);

        let (o_mid, i_mid) = gains(0.5, MixShape::EqualPower);
        assert!((o_mid + i_mid - MAX_SUM).abs() < 1e-5);

        let (bo, bi) = gains(0.5, MixShape::BassSwap);
        assert!((bo + bi - MAX_SUM_BASS_SWAP).abs() < 1e-5);
        assert_eq!(hand_over_point(MixShape::HoldOutgoing), 0.85);
    }
}
