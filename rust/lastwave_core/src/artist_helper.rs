// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Multi-artist splitting, play-count/stat rejection, and localized release-type
//! normalization.
//!
//! Direct Rust port of `util/ArtistHelper.kt`.

use std::collections::HashSet;

const BAND_NAMES: &[&str] = &[
    "Earth, Wind & Fire",
    "Earth, Wind and Fire",
    "Tyler, The Creator",
    "Crosby, Stills, Nash & Young",
    "Crosby, Stills & Nash",
    "Simon & Garfunkel",
    "Hall & Oates",
    "Florence + the Machine",
    "Mumford & Sons",
    "Kool & the Gang",
    "Sly & the Family Stone",
    "AC/DC",
    "Guns N' Roses",
    "Of Monsters and Men",
    "Brooks & Dunn",
    "Bob Marley & The Wailers",
    "Echo & the Bunnymen",
    "Huey Lewis and the News",
    "Hootie & the Blowfish",
    "Years & Years",
    "Coheed and Cambria",
];

const LOCALIZED_STAT_WORDS: &[&str] = &[
    "riproduzion",
    "visualizzazion",
    "ascoltator",
    "iscritt",
    "reproduccion",
    "visualizacion",
    "oyentes",
    "suscriptor",
    "seguidor",
    "reproduç",
    "reproduc",
    "visualizaç",
    "visualizac",
    "ouvintes",
    "inscritos",
    "wiedergabe",
    "aufruf",
    "hörer",
    "abonnent",
    "weergave",
    "keer bekeken",
    "abonnee",
    "luisteraar",
    "wyświetle",
    "wyswietle",
    "odsłon",
    "odslon",
    "słuchacz",
    "subskrybent",
    "просмотр",
    "прослушиван",
    "подписчик",
    "слушател",
    "görüntüle",
    "goruntule",
    "dinlenme",
    "abone",
    "takipçi",
    "pemutaran",
    "tayangan",
    "pendengar",
    "pelanggan",
    "回再生",
    "回視聴",
    "再生回数",
    "회 재생",
    "조회수",
    "次播放",
    "次观看",
    "播放次数",
    "बार सुना",
    "व्यूज़",
];

const STAT_NOUNS: &[&str] = &[
    "play",
    "plays",
    "view",
    "views",
    "stream",
    "streams",
    "listen",
    "listens",
    "listener",
    "listeners",
    "scrobble",
    "scrobbles",
    "track",
    "tracks",
    "song",
    "songs",
    "subscriber",
    "subscribers",
    "follower",
    "followers",
    "fan",
    "fans",
];

pub fn is_year(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 4
        && (b.starts_with(b"19") || b.starts_with(b"20"))
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
}

fn is_duration(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return false;
    }
    let first = parts[0];
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    parts[1..]
        .iter()
        .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn is_number_prefix(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let num_part = ["mln", "mil", "mn", "ml"]
        .iter()
        .find_map(|sfx| lower.strip_suffix(sfx))
        .or_else(|| {
            let last = lower.as_bytes().last()?;
            if matches!(last, b'k' | b'm' | b'b' | b't') {
                Some(&lower[..lower.len() - 1])
            } else {
                Some(lower.as_str())
            }
        })
        .unwrap_or(lower.as_str())
        .trim();
    !num_part.is_empty()
        && num_part
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' '))
        && num_part.chars().any(|c| c.is_ascii_digit())
}

fn is_track_label(lower: &str) -> bool {
    let rest = if let Some(after_side) = lower.strip_prefix("side ") {
        let mut s = after_side.trim_start();
        let side_len = s
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if side_len == 0 {
            return false;
        }
        s = s[side_len..].trim_start();
        s = s
            .trim_start_matches(['\u{2022}', '\u{00B7}', '-', '–'])
            .trim_start();
        s
    } else {
        lower
    };

    for prefix in ["track", "song", "part", "no.", "no", "n\u{00B0}", "#"] {
        if let Some(after) = rest.strip_prefix(prefix) {
            let num = after.trim();
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                if prefix == "#" || after.len() != num.len() || prefix.ends_with('.') || prefix == "n\u{00B0}" {
                    return true;
                }
            }
        }
    }
    false
}

fn normalize_spaces(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = true;
    for ch in raw.chars() {
        let c = if matches!(ch, '\u{00A0}' | '\u{202F}' | '\u{2009}') {
            ' '
        } else {
            ch
        };
        if c.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(c);
            prev_ws = false;
        }
    }
    out.trim()
        .trim_matches(|c| matches!(c, '\u{2022}' | '\u{00B7}' | '-' | '\u{2013}' | '\u{2014}' | ','))
        .trim()
        .to_owned()
}

pub fn is_play_count_or_stat(raw: &str) -> bool {
    let trimmed = normalize_spaces(raw);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();

    // Strict "<number>[suffix] [monthly] <stat-noun>"
    for noun in STAT_NOUNS {
        if let Some(before) = lower.strip_suffix(noun) {
            let prev = before.trim_end();
            let prev = prev.strip_suffix("monthly").map(str::trim_end).unwrap_or(prev);
            if before.len() != prev.len() || before.is_empty() {
                if is_number_prefix(prev) {
                    return true;
                }
            }
        }
    }

    if is_track_label(&lower) {
        return true;
    }

    let has_stat_word = lower.contains("play")
        || lower.contains("view")
        || lower.contains("stream")
        || lower.contains("listen")
        || lower.contains("scrobbl")
        || lower.contains("subscrib")
        || lower.contains("follow")
        || lower.contains("monthly")
        || lower.contains("lecture")
        || lower.contains(" vue")
        || lower.contains("écoute")
        || lower.contains("abonné")
        || lower.contains(" fan")
        || lower == "fans"
        || lower.ends_with(" fans")
        || lower.ends_with(" songs")
        || lower.ends_with(" song")
        || lower.ends_with(" tracks")
        || lower.ends_with(" track");

    if has_stat_word {
        if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
        let without_last = trimmed
            .rsplit_once(' ')
            .map(|(head, _)| head.trim())
            .unwrap_or("")
            .trim_end_matches("ly")
            .trim();
        if !without_last.is_empty() {
            let prefix_candidate = if lower.ends_with("listeners")
                || lower.ends_with("listener")
                || lower.ends_with("listens")
                || lower.ends_with("listen")
            {
                without_last
                    .trim_end_matches("monthly")
                    .trim_end_matches("Monthly")
                    .trim_end_matches("MONTHLY")
                    .trim()
            } else {
                without_last
            };
            if is_number_prefix(prefix_candidate) {
                return true;
            }
            if prefix_candidate
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                return true;
            }
        } else if lower.contains("monthly")
            || lower.contains("listen")
            || lower.contains("subscrib")
            || lower.contains("follow")
        {
            return true;
        }
    }

    if trimmed.chars().any(|c| c.is_ascii_digit())
        && LOCALIZED_STAT_WORDS.iter().any(|w| lower.contains(w))
    {
        return true;
    }

    is_duration(&trimmed) || is_year(&trimmed)
}

pub fn canonical_release_type(raw: &str) -> Option<&'static str> {
    let cleaned = raw
        .trim()
        .to_lowercase()
        .trim_matches(|c| matches!(c, '\u{2022}' | '\u{00B7}' | ',' | ' '))
        .trim()
        .to_owned();
    if cleaned.is_empty() {
        return None;
    }
    lookup_release_type(&cleaned)
        .or_else(|| lookup_release_type(cleaned.strip_suffix('.').unwrap_or(&cleaned)))
}

fn lookup_release_type(key: &str) -> Option<&'static str> {
    match key {
        "album" | "albums" | "álbum" | "álbumes" | "álbuns" | "albüm" | "albümler"
        | "albumler" | "альбом" | "альбомы" | "アルバム" | "앨범" | "专辑" | "專輯"
        | "ألبوم" | "एल्बम" => Some("Album"),
        "compilation" | "compilations" | "sampler" | "recopilatorio" | "сборник"
        | "kompilacja" => Some("Compilation"),
        "single" | "singles" | "sencillo" | "sencillos" | "tekli" | "tekliler"
        | "single'lar" | "сингл" | "singiel" | "シングル" | "싱글" | "单曲" | "單曲" => {
            Some("Single")
        }
        "ep" | "e.p." | "eps" | "extended play" => Some("EP"),
        "playlist" | "playlists" | "lista de reproducción" | "lista de reprodução"
        | "playlista" | "çalma listesi" | "プレイリスト" | "재생목록" | "歌单" | "歌單"
        | "قائمة التشغيل" => Some("Playlist"),
        _ => None,
    }
}

#[inline]
pub fn is_release_type_label(raw: &str) -> bool {
    canonical_release_type(raw).is_some()
}

pub fn album_artist_from_byline(texts: &[&str]) -> Option<String> {
    let mut parts = Vec::new();
    for raw in texts {
        let text = raw.trim();
        let lower = text.to_lowercase();
        if text.is_empty()
            || text == "\u{2022}"
            || text == "\u{00B7}"
            || is_year(text)
            || is_release_type_label(text)
            || lower.contains("song")
            || lower.contains("min")
        {
            break;
        }
        if text != "," && text != "&" {
            parts.push(text);
        }
    }
    let joined = parts.join(", ");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Splits composite artist strings into individual names while preserving
/// known band names containing separators (`"Earth, Wind & Fire"`, `"AC/DC"`, ...).
pub fn split_artists(raw_artist: &str) -> Vec<String> {
    if raw_artist.trim().is_empty() || is_play_count_or_stat(raw_artist) {
        return Vec::new();
    }
    let trimmed = raw_artist.trim();
    let mut masked = trimmed.to_owned();
    let mut bands = Vec::new();
    for band in BAND_NAMES {
        loop {
            let lower_masked = masked.to_lowercase();
            let lower_band = band.to_lowercase();
            let Some(pos) = lower_masked.find(&lower_band) else {
                break;
            };
            // Only replace on matching UTF-8 char boundaries and lengths.
            if !masked.is_char_boundary(pos) {
                break;
            }
            let end = pos + band.len();
            if end > masked.len() || !masked.is_char_boundary(end) {
                break;
            }
            let original = masked[pos..end].to_owned();
            let placeholder = format!("\0{}\0", bands.len());
            bands.push(original);
            masked.replace_range(pos..end, &placeholder);
        }
    }

    let raw_parts = split_on_separators(&masked);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in raw_parts {
        let mut part = raw
            .trim()
            .trim_matches(|c| matches!(c, ',' | '&' | '/' | ';'))
            .trim()
            .to_owned();
        for (idx, band) in bands.iter().enumerate() {
            let ph = format!("\0{idx}\0");
            if part.contains(&ph) {
                part = part.replace(&ph, band);
            }
        }
        if !part.is_empty() && !is_play_count_or_stat(&part) && seen.insert(part.clone()) {
            out.push(part);
        }
    }
    if out.is_empty() {
        vec![trimmed.to_owned()]
    } else {
        out
    }
}

fn split_on_separators(input: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let bytes = input.as_bytes();

    while i < bytes.len() {
        if let Some(sep_len) = match_separator(input, i) {
            result.push(&input[start..i]);
            i += sep_len;
            start = i;
        } else {
            let ch = input[i..].chars().next().expect("valid UTF-8");
            i += ch.len_utf8();
        }
    }
    result.push(&input[start..]);
    result
}

fn match_separator(input: &str, pos: usize) -> Option<usize> {
    let tail = &input[pos..];
    let ws_before = tail
        .bytes()
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    let after_ws = &tail[ws_before..];

    if let Some(ch) = after_ws.chars().next() {
        if matches!(ch, ',' | '&' | ';' | '/' | '+') {
            let rest = &after_ws[ch.len_utf8()..];
            let ws_after = rest
                .bytes()
                .take_while(|b| b.is_ascii_whitespace())
                .count();
            return Some(ws_before + ch.len_utf8() + ws_after);
        }
    }

    if ws_before >= 1 {
        for kw in ["featuring", "feat.", "feat", "ft.", "ft", "with", "and", "x"] {
            if after_ws.len() > kw.len() && after_ws[..kw.len()].eq_ignore_ascii_case(kw) {
                let rest = &after_ws[kw.len()..];
                let ws_after = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_whitespace())
                    .count();
                if ws_after >= 1 {
                    return Some(ws_before + kw.len() + ws_after);
                }
            }
        }
    }
    None
}

pub fn primary_artist(raw_artist: &str) -> String {
    split_artists(raw_artist)
        .into_iter()
        .next()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_artists_and_preserves_band_names() {
        assert_eq!(
            split_artists("Earth, Wind & Fire feat. Drake"),
            vec!["Earth, Wind & Fire", "Drake"]
        );
        assert_eq!(
            split_artists("AC/DC, Simon & Garfunkel"),
            vec!["AC/DC", "Simon & Garfunkel"]
        );
        assert_eq!(
            primary_artist("Alan Walker feat. Au/Ra"),
            "Alan Walker"
        );
    }

    #[test]
    fn rejects_stats_and_normalizes_release_types() {
        assert!(is_play_count_or_stat("3.4K plays"));
        assert!(is_play_count_or_stat("15 mln listeners"));
        assert!(is_play_count_or_stat("7,2 Mln riproduzioni"));
        assert!(is_play_count_or_stat("Track 16"));
        assert!(is_play_count_or_stat("3:45"));
        assert!(is_play_count_or_stat("2024"));
        assert!(!is_play_count_or_stat("21 Savage"));
        assert!(!is_play_count_or_stat("Blink-182"));

        assert_eq!(canonical_release_type("Álbum"), Some("Album"));
        assert_eq!(canonical_release_type("e.p."), Some("EP"));
        assert_eq!(canonical_release_type("Singles Only"), None);
        assert_eq!(
            album_artist_from_byline(&["Sfera Ebbasta", "•", "Album", "2020"]),
            Some("Sfera Ebbasta".to_owned())
        );
    }
}
