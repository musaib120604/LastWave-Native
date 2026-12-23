// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Camelot harmonic wheel key parsing and compatibility scoring.
//!
//! Direct Rust port of `playback/automix/api/AutoMixUnits.kt` and
//! `playback/automix/analysis/AutoMixCamelotClassifier.kt`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CamelotKey {
    /// 1..=12 for valid keys, 0 for unknown.
    pub number: u8,
    /// `b'A'` (minor), `b'B'` (major), or `b'?'` (unknown).
    pub letter: u8,
}

impl CamelotKey {
    pub const UNKNOWN: Self = Self {
        number: 0,
        letter: b'?',
    };

    #[inline]
    pub const fn new(number: u8, letter: u8) -> Self {
        let up = letter.to_ascii_uppercase();
        if number >= 1 && number <= 12 && (up == b'A' || up == b'B') {
            Self { number, letter: up }
        } else {
            Self::UNKNOWN
        }
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.number >= 1 && self.number <= 12 && (self.letter == b'A' || self.letter == b'B')
    }

    #[inline]
    pub const fn is_minor(self) -> bool {
        self.letter == b'A'
    }

    #[inline]
    pub const fn is_major(self) -> bool {
        self.letter == b'B'
    }

    pub fn format_code(self) -> String {
        if self.is_valid() {
            format!("{}{}", self.number, self.letter as char)
        } else {
            "UNKNOWN".to_owned()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HarmonicCompatibilityTier {
    PerfectLock = 0,
    EnergyOrModal = 1,
    Dissonant = 2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HarmonicMatchEvaluation {
    pub tier: HarmonicCompatibilityTier,
    pub score: f32,
    pub key_pair_label: String,
    pub suggested_pitch_shift_semitones: i32,
    pub allowed_duration_multiplier: f32,
}

pub const UNKNOWN_HARMONIC_DISTANCE_FACTOR: f32 = 0.65;

/// Camelot code for a tonic pitch class (`0 = C ..= 11 = B`) and mode.
pub const fn camelot_for(pitch_class: i32, minor: bool) -> Option<CamelotKey> {
    if minor {
        match pitch_class {
            8 => Some(CamelotKey::new(1, b'A')),
            3 => Some(CamelotKey::new(2, b'A')),
            10 => Some(CamelotKey::new(3, b'A')),
            5 => Some(CamelotKey::new(4, b'A')),
            0 => Some(CamelotKey::new(5, b'A')),
            7 => Some(CamelotKey::new(6, b'A')),
            2 => Some(CamelotKey::new(7, b'A')),
            9 => Some(CamelotKey::new(8, b'A')),
            4 => Some(CamelotKey::new(9, b'A')),
            11 => Some(CamelotKey::new(10, b'A')),
            6 => Some(CamelotKey::new(11, b'A')),
            1 => Some(CamelotKey::new(12, b'A')),
            _ => None,
        }
    } else {
        match pitch_class {
            11 => Some(CamelotKey::new(1, b'B')),
            6 => Some(CamelotKey::new(2, b'B')),
            1 => Some(CamelotKey::new(3, b'B')),
            8 => Some(CamelotKey::new(4, b'B')),
            3 => Some(CamelotKey::new(5, b'B')),
            10 => Some(CamelotKey::new(6, b'B')),
            5 => Some(CamelotKey::new(7, b'B')),
            0 => Some(CamelotKey::new(8, b'B')),
            7 => Some(CamelotKey::new(9, b'B')),
            2 => Some(CamelotKey::new(10, b'B')),
            9 => Some(CamelotKey::new(11, b'B')),
            4 => Some(CamelotKey::new(12, b'B')),
            _ => None,
        }
    }
}

/// Parses direct Camelot notation (`"8A"`, `"11B"`) or musical key names
/// (`"FSharp minor"`, `"B♭ maj"`, `"C#m"`, `"A"`) into a canonical `CamelotKey`.
pub fn parse_to_camelot_key(raw_key: &str) -> CamelotKey {
    let clean = raw_key.trim();
    if clean.is_empty() {
        return CamelotKey::UNKNOWN;
    }

    // Direct Camelot code: 1..12 followed by A/B.
    if clean.len() == 2 || clean.len() == 3 {
        let bytes = clean.as_bytes();
        let last = bytes[bytes.len() - 1].to_ascii_uppercase();
        if last == b'A' || last == b'B' {
            if let Ok(num) = clean[..clean.len() - 1].parse::<u8>() {
                if (1..=12).contains(&num) {
                    return CamelotKey::new(num, last);
                }
            }
        }
    }

    let compact: String = clean
        .to_lowercase()
        .replace("sharp", "#")
        .replace("flat", "b")
        .replace('♯', "#")
        .replace('♭', "b")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();

    let mut chars = compact.chars();
    let natural = match chars.next() {
        Some('c') => 0i32,
        Some('d') => 2,
        Some('e') => 4,
        Some('f') => 5,
        Some('g') => 7,
        Some('a') => 9,
        Some('b') => 11,
        _ => return CamelotKey::UNKNOWN,
    };

    let rest = chars.as_str();
    let (acc_offset, mode) = if let Some(after) = rest.strip_prefix('#') {
        (1, after)
    } else if let Some(after) = rest.strip_prefix('b') {
        (-1, after)
    } else {
        (0, rest)
    };

    let is_minor = match mode {
        "" | "major" | "maj" => false,
        "minor" | "min" | "m" => true,
        _ => return CamelotKey::UNKNOWN,
    };

    let pitch_class = (natural + acc_offset).rem_euclid(12);
    camelot_for(pitch_class, is_minor).unwrap_or(CamelotKey::UNKNOWN)
}

pub fn evaluate_compatibility(
    key_out: CamelotKey,
    key_in: CamelotKey,
    tempo_delta_percent: f32,
) -> HarmonicMatchEvaluation {
    if !key_out.is_valid() || !key_in.is_valid() {
        let left = if key_out.is_valid() {
            key_out.format_code()
        } else {
            "?".to_owned()
        };
        let right = if key_in.is_valid() {
            key_in.format_code()
        } else {
            "?".to_owned()
        };
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::Dissonant,
            score: UNKNOWN_HARMONIC_DISTANCE_FACTOR,
            key_pair_label: format!("{left} \u{2192} {right}"),
            suggested_pitch_shift_semitones: 0,
            allowed_duration_multiplier: 0.75,
        };
    }

    let pair_label = format!("{} \u{2192} {}", key_out.format_code(), key_in.format_code());

    if key_out == key_in {
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::PerfectLock,
            score: 1.0,
            key_pair_label: pair_label,
            suggested_pitch_shift_semitones: 0,
            allowed_duration_multiplier: 1.25,
        };
    }

    if key_out.number == key_in.number && key_out.letter != key_in.letter {
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::PerfectLock,
            score: 0.95,
            key_pair_label: pair_label,
            suggested_pitch_shift_semitones: 0,
            allowed_duration_multiplier: 1.15,
        };
    }

    let num_diff = key_out.number.abs_diff(key_in.number);
    let circular_dist = num_diff.min(12 - num_diff);

    if circular_dist == 1 && key_out.letter == key_in.letter {
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::PerfectLock,
            score: 0.90,
            key_pair_label: pair_label,
            suggested_pitch_shift_semitones: 0,
            allowed_duration_multiplier: 1.0,
        };
    }

    if circular_dist == 2 && key_out.letter == key_in.letter {
        let shift = if tempo_delta_percent.abs() <= 4.0 {
            1
        } else {
            0
        };
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::EnergyOrModal,
            score: 0.80,
            key_pair_label: pair_label,
            suggested_pitch_shift_semitones: shift,
            allowed_duration_multiplier: 0.90,
        };
    }

    if key_out.letter != key_in.letter && circular_dist == 3 {
        return HarmonicMatchEvaluation {
            tier: HarmonicCompatibilityTier::EnergyOrModal,
            score: 0.75,
            key_pair_label: pair_label,
            suggested_pitch_shift_semitones: 0,
            allowed_duration_multiplier: 0.85,
        };
    }

    HarmonicMatchEvaluation {
        tier: HarmonicCompatibilityTier::Dissonant,
        score: 0.40,
        key_pair_label: pair_label,
        suggested_pitch_shift_semitones: 0,
        allowed_duration_multiplier: 0.60,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_camelot_and_named_keys() {
        assert_eq!(parse_to_camelot_key("8a"), CamelotKey::new(8, b'A'));
        assert_eq!(parse_to_camelot_key("12B"), CamelotKey::new(12, b'B'));
        assert_eq!(parse_to_camelot_key("A minor"), CamelotKey::new(8, b'A'));
        assert_eq!(parse_to_camelot_key("FSharp minor"), CamelotKey::new(11, b'A'));
        assert_eq!(parse_to_camelot_key("B♭ maj"), CamelotKey::new(6, b'B'));
        assert_eq!(parse_to_camelot_key("C"), CamelotKey::new(8, b'B'));
        assert_eq!(parse_to_camelot_key("invalid"), CamelotKey::UNKNOWN);
    }

    #[test]
    fn evaluates_harmonic_tiers() {
        let same = evaluate_compatibility(CamelotKey::new(8, b'A'), CamelotKey::new(8, b'A'), 0.0);
        assert_eq!(same.tier, HarmonicCompatibilityTier::PerfectLock);
        assert_eq!(same.score, 1.0);

        let rel = evaluate_compatibility(CamelotKey::new(8, b'A'), CamelotKey::new(8, b'B'), 0.0);
        assert_eq!(rel.score, 0.95);

        let adj = evaluate_compatibility(CamelotKey::new(12, b'A'), CamelotKey::new(1, b'A'), 0.0);
        assert_eq!(adj.score, 0.90);

        let energy = evaluate_compatibility(CamelotKey::new(8, b'A'), CamelotKey::new(10, b'A'), 2.0);
        assert_eq!(energy.tier, HarmonicCompatibilityTier::EnergyOrModal);
        assert_eq!(energy.suggested_pitch_shift_semitones, 1);

        let parallel = evaluate_compatibility(CamelotKey::new(5, b'A'), CamelotKey::new(8, b'B'), 0.0);
        assert_eq!(parallel.score, 0.75);

        let clash = evaluate_compatibility(CamelotKey::new(1, b'A'), CamelotKey::new(6, b'B'), 0.0);
        assert_eq!(clash.tier, HarmonicCompatibilityTier::Dissonant);
        assert_eq!(clash.score, 0.40);
    }
}
