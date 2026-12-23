// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Passive signal-path observation snapshot for rate matching and bit-perfect candidacy.
//!
//! Direct Rust port of `playback/analysis/RatePath.kt`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RatePathSource {
    Speaker = 0,
    Bt = 1,
    UsbFramework = 2,
    UsbExclusive = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RatePathSnapshot {
    pub in_rate_hz: Option<i32>,
    pub in_channels: Option<i32>,
    pub in_depth_bits: Option<i32>,
    pub out_rate_hz: i32,
    pub out_channels: i32,
    pub mixer_in_path: bool,
    pub source: RatePathSource,
    pub measured_at_ms: i64,
}

impl Default for RatePathSnapshot {
    fn default() -> Self {
        Self::initial()
    }
}

impl RatePathSnapshot {
    pub const fn initial() -> Self {
        Self {
            in_rate_hz: None,
            in_channels: None,
            in_depth_bits: None,
            out_rate_hz: 0,
            out_channels: 0,
            mixer_in_path: true,
            source: RatePathSource::Speaker,
            measured_at_ms: 0,
        }
    }

    #[inline]
    pub const fn is_rate_matched(&self) -> bool {
        matches!(self.in_rate_hz, Some(r) if r > 0 && r == self.out_rate_hz)
    }

    #[inline]
    pub const fn is_bit_perfect_candidate(&self) -> bool {
        self.is_rate_matched()
            && !self.mixer_in_path
            && matches!(self.source, RatePathSource::UsbExclusive)
    }

    pub fn update_input(
        &mut self,
        rate_hz: Option<i32>,
        channels: Option<i32>,
        depth_bits: Option<i32>,
        now_ms: i64,
    ) {
        self.in_rate_hz = rate_hz.filter(|&v| v > 0);
        self.in_channels = channels.filter(|&v| v > 0);
        self.in_depth_bits = depth_bits.filter(|&v| v > 0);
        self.measured_at_ms = now_ms;
    }

    pub fn update_output(&mut self, rate_hz: i32, channels: i32, now_ms: i64) {
        self.out_rate_hz = rate_hz.max(0);
        self.out_channels = channels.max(0);
        self.measured_at_ms = now_ms;
    }

    pub fn update_route(&mut self, mixer_in_path: bool, source: RatePathSource, now_ms: i64) {
        self.mixer_in_path = mixer_in_path;
        self.source = source;
        self.measured_at_ms = now_ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_bit_perfect_candidacy() {
        let mut s = RatePathSnapshot::initial();
        assert!(!s.is_rate_matched());
        assert!(!s.is_bit_perfect_candidate());

        s.update_input(Some(96_000), Some(2), Some(24), 10);
        s.update_output(96_000, 2, 20);
        assert!(s.is_rate_matched());
        assert!(!s.is_bit_perfect_candidate());

        s.update_route(false, RatePathSource::UsbExclusive, 30);
        assert!(s.is_bit_perfect_candidate());
    }
}
