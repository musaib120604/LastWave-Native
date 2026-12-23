// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Scrobble metadata cleanup and cross-source discovery key normalization.
//!
//! Direct Rust port of `util/ScrobbleMetadata.kt`.

use crate::artist_helper::{is_play_count_or_stat, primary_artist};

const TITLE_SUFFIXES: &[&str] = &[
    "official music video",
    "official video",
    "official audio",
    "visualizer",
    "lyric video",
    "remastered",
    "lyrics",
    "audio",
    "hd",
    "4k",
    "hq",
];

const EXTRA_SUFFIX_PREFIXES: &[&str] = &[
    "featuring",
    "feat.",
    "feat",
    "ft.",
    "ft",
    "with",
    "explicit",
    "clean",
    "live",
    "acoustic",
    "version",
    "edit",
    "mix",
    "remastered",
    "remaster",
    "radio edit",
    "mono",
    "stereo",
];

fn strip_trailing_artist_suffix(s: &str) -> &str {
    let trimmed = s.trim();
    let lower = trimmed.to_lowercase();
    if let Some(pos) = lower.rfind("topic") {
        if pos + 5 == lower.len() {
            let before = trimmed[..pos].trim_end();
            if let Some(stripped) = before.strip_suffix('-') {
                return stripped.trim_end();
            }
        }
    }
    if lower.ends_with("vevo") {
        return trimmed[..trimmed.len() - 4].trim_end();
    }
    trimmed
}

fn strip_bracket_tags(input: &str, extra_mode: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        let ch = input[i..].chars().next().expect("valid UTF-8");
        if ch == '(' || ch == '[' {
            let close = if ch == '(' { ')' } else { ']' };
            if let Some(rel_end) = input[i + 1..].find(close) {
                let inner = input[i + 1..i + 1 + rel_end].trim();
                let lower = inner.to_lowercase();
                let matches = if extra_mode {
                    EXTRA_SUFFIX_PREFIXES
                        .iter()
                        .any(|p| lower.starts_with(p))
                } else {
                    TITLE_SUFFIXES.iter().any(|s| lower == *s)
                };
                if matches {
                    // Trim preceding whitespace just like `\s*[\(\[]...`
                    let trimmed_len = out.trim_end().len();
                    out.truncate(trimmed_len);
                    i += 1 + rel_end + 1;
                    continue;
                }
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_dash_remaster(input: &str) -> &str {
    let trimmed = input.trim_end();
    let Some(idx) = trimmed.rfind(" - ") else {
        return trimmed;
    };
    let tail = trimmed[idx + 3..].trim().to_lowercase();
    let mut words = tail.split_whitespace();
    let Some(w0) = words.next() else {
        return trimmed;
    };
    let is_year4 = |w: &str| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit());
    let ok = match (w0, words.next(), words.next()) {
        ("remaster" | "remastered", None, None) => true,
        ("remaster" | "remastered", Some(y), None) if is_year4(y) => true,
        (y, Some("remaster" | "remastered"), None) if is_year4(y) => true,
        (y1, Some("remaster" | "remastered"), Some(y2)) if is_year4(y1) && is_year4(y2) => true,
        _ => false,
    };
    if ok {
        trimmed[..idx].trim_end()
    } else {
        trimmed
    }
}

fn collapse_spaces(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn clean_scrobble_metadata(title: &str, artist: &str) -> (String, String) {
    let mut clean_artist = strip_trailing_artist_suffix(artist).trim().to_owned();
    if is_play_count_or_stat(&clean_artist) {
        clean_artist.clear();
    }
    let clean_title = strip_bracket_tags(title.trim(), false).trim().to_owned();
    (
        if clean_title.trim().is_empty() {
            title.to_owned()
        } else {
            clean_title
        },
        if clean_artist.trim().is_empty() {
            artist.to_owned()
        } else {
            clean_artist
        },
    )
}

pub fn normalized_discovery_key(title: &str, artist: &str) -> String {
    let (cleaned_title, cleaned_artist) = clean_scrobble_metadata(title, artist);
    let stripped = strip_bracket_tags(&cleaned_title, true);
    let stripped = strip_dash_remaster(&stripped).trim();
    let base_title = if stripped.is_empty() {
        cleaned_title.as_str()
    } else {
        stripped
    };
    let final_title = collapse_spaces(base_title).to_lowercase();
    let primary = primary_artist(&cleaned_artist);
    let base_artist = if primary.trim().is_empty() {
        cleaned_artist.as_str()
    } else {
        primary.as_str()
    };
    let final_artist = collapse_spaces(base_artist).to_lowercase();
    format!("{final_title}|{final_artist}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_titles_and_artists_consistently() {
        let (t, a) = clean_scrobble_metadata("Midnight (Official Music Video)", "Artist - Topic");
        assert_eq!(t, "Midnight");
        assert_eq!(a, "Artist");

        let key = normalized_discovery_key(
            "Midnight (feat. Guest) - 2024 Remastered",
            "Artist, Other VEVO",
        );
        assert_eq!(key, "midnight|artist");
        let (_, vevo) = clean_scrobble_metadata("Song", "ArtistVEVO");
        assert_eq!(vevo, "Artist");
    }
}
