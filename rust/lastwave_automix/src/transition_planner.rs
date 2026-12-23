// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! AutoMix transition planning and vocal-clash checks.
//!
//! Direct Rust port of `playback/automix/engine/VocalCheck.kt` and
//! `playback/automix/engine/TransitionPlanner.kt`.

use crate::camelot::{evaluate_compatibility, CamelotKey, HarmonicCompatibilityTier};
use crate::mix_curve::{gains, MixShape};
use crate::track_analyzer::{BeatGrid, EndingStyle, IntroStyle, WindowAnalysis};

pub const MIN_TRACK_MS: i64 = 30_000;
const MIN_BEAT_CONFIDENCE: f32 = 0.6;
const MIN_KEY_CONFIDENCE: f32 = 0.5;
const MAX_TEMPO_STRETCH: f32 = 0.06;
const MAX_INTRO_TRIM_MS: i64 = 10_000;
const MAX_OUTRO_TRIM_MS: i64 = 20_000;
const AUTO_BEATMIX_MAX_MS: f64 = 20_000.0;
const UNKNOWN_FADE_MS: i64 = 8_000;
const VOCAL_CLASH_MS: i64 = 4_000;
const MIN_VOCAL_FADE_MS: i64 = 3_000;
const MAX_PHRASE_SEARCH_BARS: i32 = 4;
const MAX_INTRO_SKIP_BARS: f64 = 8.0;
const MAX_BEATMIX_CLASH_MS: f64 = 1_500.0;
const PHRASE_SCORE_CAP: f64 = 8.0;
const LOST_BAR_COST: f64 = 1.5;
const SHORTER_PHRASE_COST: f64 = 2.0;
const CLASH_COST_PER_SECOND: f64 = 4.0;
const CUT_LINE_COST: f64 = 6.0;
const HIDDEN_ENTRY_COST: f64 = 4.0;
const SKIPPED_INTRO_BAR_COST: f64 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VocalSpan {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VocalCheck {
    pub clash_ms: f64,
    pub cuts_line: bool,
    pub hides_entry: bool,
    pub known: bool,
}

impl VocalCheck {
    pub fn evaluate(
        out_lines: Option<&[VocalSpan]>,
        in_lines: Option<&[VocalSpan]>,
        cue_out_ms: f64,
        cue_in_ms: f64,
        overlap_ms: f64,
        ratio: f32,
        shape: MixShape,
    ) -> Self {
        const STEPS: usize = 128;
        const AUDIBLE_GAIN: f32 = 0.35;
        const HALF_GAIN: f32 = 0.5;
        let singing = |lines: Option<&[VocalSpan]>, ms: f64| {
            lines.is_some_and(|list| {
                list.iter()
                    .any(|s| (s.start_ms as f64) <= ms && ms < (s.end_ms as f64))
            })
        };
        let mut clash = 0.0;
        let mut out_half_ms: Option<f64> = None;
        let mut in_half_ms: Option<f64> = None;
        for step in 0..=STEPS {
            let p = (step as f32) / (STEPS as f32);
            let (out_gain, in_gain) = gains(p, shape);
            let out_ms = cue_out_ms + (p as f64) * overlap_ms;
            let in_ms = cue_in_ms + (p as f64) * overlap_ms * (ratio as f64);
            if out_half_ms.is_none() && out_gain < HALF_GAIN {
                out_half_ms = Some(out_ms);
            }
            if in_half_ms.is_none() && in_gain >= HALF_GAIN {
                in_half_ms = Some(in_ms);
            }
            if out_gain >= AUDIBLE_GAIN
                && in_gain >= AUDIBLE_GAIN
                && singing(out_lines, out_ms)
                && singing(in_lines, in_ms)
            {
                clash += overlap_ms / (STEPS as f64);
            }
        }
        let cuts_line = out_half_ms.is_some_and(|ms| singing(out_lines, ms));
        let faint_until = in_half_ms.unwrap_or(cue_in_ms + overlap_ms * (ratio as f64));
        let hides_entry = in_lines.is_some_and(|list| {
            list.iter()
                .any(|s| (s.start_ms as f64) >= cue_in_ms && (s.start_ms as f64) < faint_until)
        });
        Self {
            clash_ms: clash,
            cuts_line,
            hides_entry,
            known: out_lines.is_some() && in_lines.is_some(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionDurationMode {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionStyle {
    HarmonicBeatmix,
    SpectralSweep,
    PerceptualFade,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixSettings {
    pub duration_mode: TransitionDurationMode,
    pub target_duration_seconds: i64,
    pub spectral_filter_sweeps_enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackInfo<'a> {
    pub is_song: bool,
    pub album: Option<&'a str>,
    pub track_number: Option<i32>,
    pub duration_ms: i64,
    pub intro: Option<&'a WindowAnalysis>,
    pub outro: Option<&'a WindowAnalysis>,
    pub vocals: Option<&'a [VocalSpan]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixPlan {
    pub cue_out_ms: i64,
    pub cue_in_ms: i64,
    pub overlap_ms: i64,
    pub shape: MixShape,
    pub style: TransitionStyle,
    pub tempo_ratio: f32,
    pub beat_locked: bool,
    pub bass_swap_at_ms: Option<i64>,
    pub bass_swap_ramp_ms: i64,
    pub bpm: Option<f32>,
    pub key_pair: Option<String>,
    pub vocal_safe: bool,
    pub out_grid: Option<BeatGrid>,
    pub in_grid: Option<BeatGrid>,
    pub bars: Option<i32>,
}

impl MixPlan {
    #[inline]
    pub fn end_out_ms(&self) -> i64 {
        self.cue_out_ms + self.overlap_ms
    }

    #[inline]
    pub fn incoming_time_for(&self, outgoing_ms: i64) -> i64 {
        self.cue_in_ms + (((outgoing_ms - self.cue_out_ms) as f32) * self.tempo_ratio).round() as i64
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MixDecision {
    Bypass(&'static str),
    Plan(MixPlan),
}

pub fn plan_transition(
    outgoing: &TrackInfo<'_>,
    incoming: &TrackInfo<'_>,
    settings: &MixSettings,
    user_speed: f32,
    user_pitch: f32,
) -> MixDecision {
    if !outgoing.is_song || !incoming.is_song {
        return MixDecision::Bypass("not a song");
    }
    if outgoing.duration_ms < MIN_TRACK_MS
        || (incoming.duration_ms >= 1 && incoming.duration_ms < MIN_TRACK_MS)
    {
        return MixDecision::Bypass("short track");
    }
    if is_album_sequence(outgoing, incoming) {
        return MixDecision::Bypass("album sequence plays gapless");
    }
    let out_end = outgoing
        .outro
        .and_then(|o| o.audible_end_ms)
        .map(|v| v.clamp((outgoing.duration_ms - MAX_OUTRO_TRIM_MS).max(0), outgoing.duration_ms))
        .unwrap_or(outgoing.duration_ms);
    let in_start = incoming
        .intro
        .and_then(|i| i.audible_start_ms)
        .map(|v| v.clamp(0, MAX_INTRO_TRIM_MS))
        .unwrap_or(0);

    if let Some(plan) = beatmix(outgoing, incoming, settings, user_speed, user_pitch, out_end, in_start)
    {
        MixDecision::Plan(plan)
    } else {
        MixDecision::Plan(fade(outgoing, incoming, settings, out_end, in_start))
    }
}

fn is_album_sequence(outgoing: &TrackInfo<'_>, incoming: &TrackInfo<'_>) -> bool {
    let (Some(out_num), Some(in_num)) = (outgoing.track_number, incoming.track_number) else {
        return false;
    };
    let out_album = outgoing.album.unwrap_or("").trim().to_lowercase();
    let in_album = incoming.album.unwrap_or("").trim().to_lowercase();
    !out_album.is_empty() && out_album == in_album && in_num == out_num + 1
}

struct Candidate {
    bars: i32,
    cue_out: f64,
    cue_in: f64,
    overlap: f64,
    bars_back: i32,
}

struct Verdict {
    total: f64,
    clash_ms: f64,
    cuts_line: bool,
    vocals_known: bool,
}

fn beatmix(
    outgoing: &TrackInfo<'_>,
    incoming: &TrackInfo<'_>,
    settings: &MixSettings,
    user_speed: f32,
    user_pitch: f32,
    out_end: i64,
    in_start: i64,
) -> Option<MixPlan> {
    if user_speed != 1.0 || user_pitch != 1.0 {
        return None;
    }
    let outro = outgoing.outro?;
    let intro = incoming.intro?;
    let out_grid = outro.grid.filter(|g| g.confidence >= MIN_BEAT_CONFIDENCE)?;
    let in_grid = intro.grid.filter(|g| g.confidence >= MIN_BEAT_CONFIDENCE)?;
    let ratio = tempo_ratio(&out_grid, &in_grid)?;
    let keys = key_pair(outro, intro);
    let clash = keys.is_some_and(|(a, b)| {
        evaluate_compatibility(a, b, 0.0).tier == HarmonicCompatibilityTier::Dissonant
    });
    let bar_ms = out_grid.bar_ms();
    let preferred = match settings.duration_mode {
        TransitionDurationMode::Auto => {
            if 8.0 * bar_ms <= AUTO_BEATMIX_MAX_MS {
                8
            } else {
                4
            }
        }
        TransitionDurationMode::Manual => {
            let target_ms = (settings.target_duration_seconds * 1000) as f64;
            *[4, 8, 16]
                .iter()
                .min_by(|&&a, &&b| {
                    ((a as f64) * bar_ms - target_ms)
                        .abs()
                        .total_cmp(&((b as f64) * bar_ms - target_ms).abs())
                })
                .unwrap()
        }
    };
    let swap_enabled = settings.spectral_filter_sweeps_enabled;
    let shape = if swap_enabled {
        MixShape::BassSwap
    } else {
        MixShape::EqualPower
    };
    let max_bars = if clash { 4 } else { preferred };

    let mut best: Option<(Candidate, Verdict)> = None;
    for bars in [16, 8, 4] {
        if bars > max_bars {
            continue;
        }
        let overlap = (bars as f64) * bar_ms;
        let latest = out_grid.downbeat_at_or_before((out_end as f64) - overlap);
        let cue_ins = candidate_cue_ins(&in_grid, intro, in_start, overlap * (ratio as f64));
        for bars_back in 0..=MAX_PHRASE_SEARCH_BARS {
            let cue_out = latest - (bars_back as f64) * bar_ms;
            if cue_out < (outro.start_ms as f64) || cue_out < (outgoing.duration_ms as f64) * 0.5 {
                continue;
            }
            for &cue_in in &cue_ins {
                let candidate = Candidate {
                    bars,
                    cue_out,
                    cue_in,
                    overlap,
                    bars_back,
                };
                let verdict = score_candidate(
                    &candidate,
                    preferred,
                    ratio,
                    shape,
                    outro,
                    intro,
                    outgoing.vocals,
                    incoming.vocals,
                );
                let replace = best
                    .as_ref()
                    .is_none_or(|(_, prev)| verdict.total > prev.total);
                if replace {
                    best = Some((candidate, verdict));
                }
            }
        }
    }

    let (chosen, verdict) = best.filter(|(_, v)| v.clash_ms <= MAX_BEATMIX_CLASH_MS)?;
    let swap_at = if swap_enabled {
        Some((chosen.cue_out + ((chosen.bars / 2) as f64) * bar_ms).round() as i64)
    } else {
        None
    };
    Some(MixPlan {
        cue_out_ms: chosen.cue_out.round() as i64,
        cue_in_ms: chosen.cue_in.round() as i64,
        overlap_ms: chosen.overlap.round() as i64,
        shape,
        style: TransitionStyle::HarmonicBeatmix,
        tempo_ratio: ratio,
        beat_locked: true,
        bass_swap_at_ms: swap_at,
        bass_swap_ramp_ms: out_grid.beat_ms().round() as i64,
        bpm: Some(out_grid.bpm),
        key_pair: keys.map(|(a, b)| format!("{} \u{2192} {}", a.format_code(), b.format_code())),
        vocal_safe: verdict.vocals_known && verdict.clash_ms == 0.0 && !verdict.cuts_line,
        out_grid: Some(out_grid),
        in_grid: Some(in_grid),
        bars: Some(chosen.bars),
    })
}

fn candidate_cue_ins(
    grid: &BeatGrid,
    intro: &WindowAnalysis,
    in_start: i64,
    incoming_span: f64,
) -> Vec<f64> {
    let first = grid.downbeat_at_or_after(in_start as f64);
    let latest = first + MAX_INTRO_SKIP_BARS * grid.bar_ms();
    let mut cues = vec![first];
    for phrase in &intro.phrases {
        if phrase.shift_db > 0.0 {
            let aligned =
                grid.downbeat_at_or_before((phrase.ms as f64) - incoming_span + grid.bar_ms() / 4.0);
            if aligned >= first && aligned <= latest && !cues.iter().any(|&x| (x - aligned).abs() < 1e-6)
            {
                cues.push(aligned);
            }
        }
    }
    cues.retain(|&c| c + incoming_span <= (intro.end_ms as f64));
    cues
}

#[allow(clippy::too_many_arguments)]
fn score_candidate(
    candidate: &Candidate,
    preferred_bars: i32,
    ratio: f32,
    shape: MixShape,
    _outro: &WindowAnalysis,
    intro: &WindowAnalysis,
    out_vocals: Option<&[VocalSpan]>,
    in_vocals: Option<&[VocalSpan]>,
) -> Verdict {
    let bar = candidate.overlap / (candidate.bars as f64);
    let section_at_start = _outro
        .phrases
        .iter()
        .filter(|p| ((p.ms as f64) - candidate.cue_out).abs() <= bar / 4.0)
        .fold(0.0f64, |m, p| m.max((p.shift_db as f64).abs()));
    let incoming_end = candidate.cue_in + candidate.overlap * (ratio as f64);
    let drop_at_end = intro
        .phrases
        .iter()
        .filter(|p| p.shift_db > 0.0 && ((p.ms as f64) - incoming_end).abs() <= bar / 4.0)
        .fold(0.0f64, |m, p| m.max(p.shift_db as f64));
    let vocals = VocalCheck::evaluate(
        out_vocals,
        in_vocals,
        candidate.cue_out,
        candidate.cue_in,
        candidate.overlap,
        ratio,
        shape,
    );
    let total = section_at_start.min(PHRASE_SCORE_CAP) + drop_at_end.min(PHRASE_SCORE_CAP)
        - (candidate.bars_back as f64) * LOST_BAR_COST
        - ((preferred_bars / candidate.bars - 1) as f64) * SHORTER_PHRASE_COST
        - vocals.clash_ms / 1000.0 * CLASH_COST_PER_SECOND
        - if vocals.cuts_line { CUT_LINE_COST } else { 0.0 }
        - if vocals.hides_entry {
            HIDDEN_ENTRY_COST
        } else {
            0.0
        }
        - (candidate.cue_in - (intro.start_ms as f64)).max(0.0) / bar * SKIPPED_INTRO_BAR_COST;
    Verdict {
        total,
        clash_ms: vocals.clash_ms,
        cuts_line: vocals.cuts_line,
        vocals_known: vocals.known,
    }
}

fn fade(
    outgoing: &TrackInfo<'_>,
    incoming: &TrackInfo<'_>,
    settings: &MixSettings,
    out_end: i64,
    in_start: i64,
) -> MixPlan {
    let mut shape = MixShape::EqualPower;
    let mut overlap = if settings.duration_mode == TransitionDurationMode::Manual {
        settings.target_duration_seconds * 1000
    } else if let Some(outro) = outgoing.outro {
        match outro.ending {
            EndingStyle::FadeOut => {
                (out_end - outro.fade_start_ms.unwrap_or(out_end)).clamp(6_000, 12_000)
            }
            EndingStyle::Cold => {
                shape = MixShape::HoldOutgoing;
                if incoming.intro.is_some_and(|i| i.intro == IntroStyle::Cold) {
                    500
                } else {
                    2_000
                }
            }
            EndingStyle::Natural => 6_000,
        }
    } else {
        UNKNOWN_FADE_MS
    };
    overlap = overlap.min((outgoing.duration_ms as f64 * 0.4) as i64).max(500);
    let mut cue_out = (out_end - overlap).max(0);

    if shape != MixShape::HoldOutgoing {
        if let Some(line_end) = outgoing.vocals.and_then(|lines| {
            lines
                .iter()
                .filter(|s| s.start_ms < cue_out + overlap * 3 / 4 && s.end_ms > cue_out)
                .map(|s| s.end_ms)
                .max()
        }) {
            cue_out = line_end.min(out_end - MIN_VOCAL_FADE_MS);
            overlap = out_end - cue_out;
        }
    }
    if let Some(first_line) = incoming
        .vocals
        .and_then(|lines| lines.iter().find(|s| s.end_ms > in_start).map(|s| s.start_ms))
    {
        if first_line < in_start + overlap / 2 {
            overlap = MIN_VOCAL_FADE_MS
                .max((first_line - in_start) * 2)
                .min(out_end - cue_out);
            cue_out = out_end - overlap;
        }
    }
    let out_voc = has_vocals_between(outgoing.vocals, cue_out, out_end);
    let in_voc = has_vocals_between(incoming.vocals, in_start, in_start + overlap);
    if out_voc == Some(true) && in_voc == Some(true) && overlap > VOCAL_CLASH_MS {
        overlap = VOCAL_CLASH_MS;
        cue_out = out_end - overlap;
    }
    let swap = settings.spectral_filter_sweeps_enabled
        && match shape {
            MixShape::HoldOutgoing => overlap >= 1_500,
            _ => overlap >= 6_000,
        };
    if swap && shape == MixShape::EqualPower {
        shape = MixShape::BassSwap;
    }
    MixPlan {
        cue_out_ms: cue_out,
        cue_in_ms: in_start,
        overlap_ms: overlap,
        shape,
        style: if swap {
            TransitionStyle::SpectralSweep
        } else {
            TransitionStyle::PerceptualFade
        },
        tempo_ratio: 1.0,
        beat_locked: false,
        bass_swap_at_ms: if !swap {
            None
        } else if shape == MixShape::BassSwap {
            Some(cue_out + overlap / 2)
        } else {
            Some(cue_out + overlap)
        },
        bass_swap_ramp_ms: if shape == MixShape::BassSwap {
            1_500
        } else {
            250
        },
        bpm: None,
        key_pair: match (outgoing.outro, incoming.intro) {
            (Some(o), Some(i)) => {
                key_pair(o, i).map(|(a, b)| format!("{} \u{2192} {}", a.format_code(), b.format_code()))
            }
            _ => None,
        },
        vocal_safe: !(out_voc == Some(true) && in_voc == Some(true))
            && out_voc.is_some()
            && in_voc.is_some(),
        out_grid: None,
        in_grid: None,
        bars: None,
    }
}

fn has_vocals_between(lines: Option<&[VocalSpan]>, start_ms: i64, end_ms: i64) -> Option<bool> {
    lines.map(|list| {
        list.iter()
            .any(|s| s.start_ms < end_ms && s.end_ms > start_ms)
    })
}

fn tempo_ratio(out_grid: &BeatGrid, in_grid: &BeatGrid) -> Option<f32> {
    if in_grid.bpm <= 0.0 {
        return None;
    }
    [0.5f32, 1.0, 2.0]
        .into_iter()
        .map(|factor| out_grid.bpm / (in_grid.bpm * factor))
        .min_by(|a, b| (a - 1.0).abs().total_cmp(&(b - 1.0).abs()))
        .filter(|&r| (r - 1.0).abs() <= MAX_TEMPO_STRETCH)
}

fn key_pair(outro: &WindowAnalysis, intro: &WindowAnalysis) -> Option<(CamelotKey, CamelotKey)> {
    let out_k = outro
        .camelot_key
        .filter(|_| outro.key_confidence >= MIN_KEY_CONFIDENCE)?;
    let in_k = intro
        .camelot_key
        .filter(|_| intro.key_confidence >= MIN_KEY_CONFIDENCE)?;
    Some((out_k, in_k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypasses_album_sequence_and_short_tracks() {
        let settings = MixSettings {
            duration_mode: TransitionDurationMode::Auto,
            target_duration_seconds: 8,
            spectral_filter_sweeps_enabled: true,
        };
        let a = TrackInfo {
            is_song: true,
            album: Some("Test Album"),
            track_number: Some(1),
            duration_ms: 180_000,
            intro: None,
            outro: None,
            vocals: None,
        };
        let b = TrackInfo {
            track_number: Some(2),
            ..a
        };
        assert_eq!(
            plan_transition(&a, &b, &settings, 1.0, 1.0),
            MixDecision::Bypass("album sequence plays gapless")
        );
        let short = TrackInfo {
            duration_ms: 15_000,
            ..a
        };
        assert_eq!(
            plan_transition(&short, &b, &settings, 1.0, 1.0),
            MixDecision::Bypass("short track")
        );
    }

    #[test]
    fn plans_harmonic_beatmix_for_matching_grids() {
        let grid = BeatGrid {
            bpm: 120.0,
            downbeat_ms: 140_000.0,
            confidence: 0.95,
            bar_confidence: 0.9,
        };
        let outro = WindowAnalysis {
            start_ms: 140_000,
            end_ms: 180_000,
            grid: Some(grid),
            camelot_key: Some(CamelotKey::new(8, b'A')),
            key_confidence: 0.9,
            audible_start_ms: Some(140_000),
            audible_end_ms: Some(180_000),
            ending: EndingStyle::Natural,
            fade_start_ms: None,
            intro: IntroStyle::Build,
            phrases: Vec::new(),
            bands: Vec::new(),
        };
        let intro_grid = BeatGrid {
            bpm: 122.0,
            downbeat_ms: 0.0,
            confidence: 0.95,
            bar_confidence: 0.9,
        };
        let intro = WindowAnalysis {
            start_ms: 0,
            end_ms: 40_000,
            grid: Some(intro_grid),
            camelot_key: Some(CamelotKey::new(9, b'A')),
            key_confidence: 0.9,
            audible_start_ms: Some(0),
            audible_end_ms: Some(40_000),
            ending: EndingStyle::Natural,
            fade_start_ms: None,
            intro: IntroStyle::Cold,
            phrases: Vec::new(),
            bands: Vec::new(),
        };
        let a = TrackInfo {
            is_song: true,
            album: Some("A"),
            track_number: Some(1),
            duration_ms: 180_000,
            intro: None,
            outro: Some(&outro),
            vocals: Some(&[]),
        };
        let b = TrackInfo {
            is_song: true,
            album: Some("B"),
            track_number: Some(1),
            duration_ms: 180_000,
            intro: Some(&intro),
            outro: None,
            vocals: Some(&[]),
        };
        let settings = MixSettings {
            duration_mode: TransitionDurationMode::Auto,
            target_duration_seconds: 8,
            spectral_filter_sweeps_enabled: true,
        };
        match plan_transition(&a, &b, &settings, 1.0, 1.0) {
            MixDecision::Plan(plan) => {
                assert!(plan.beat_locked);
                assert_eq!(plan.style, TransitionStyle::HarmonicBeatmix);
                assert_eq!(plan.bars, Some(8));
                assert!(plan.vocal_safe);
                assert_eq!(plan.key_pair.as_deref(), Some("8A \u{2192} 9A"));
            }
            other => panic!("expected beatmix plan, got {other:?}"),
        }
    }
}
