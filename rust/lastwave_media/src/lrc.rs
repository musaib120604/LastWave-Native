// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Enhanced LRC serialization preserving word timings and background vocals.
//!
//! Direct Rust port of `data/lyrics/LyricsLrc.kt`.

const MAX_AUTHORED_GAP: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricSyllable {
    pub text: String,
    pub time_ms: i64,
    pub append_to_previous: bool,
    pub is_background: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: i64,
    pub text: String,
    pub syllables: Vec<LyricSyllable>,
}

pub fn lines_to_lrc(lines: &[LyricLine]) -> String {
    let mut rows = Vec::new();
    for line in lines {
        let voiced: Vec<&LyricSyllable> = line
            .syllables
            .iter()
            .filter(|s| !s.text.trim().is_empty())
            .collect();
        if voiced.is_empty() {
            rows.push(format!("[{}]{}", lrc_stamp(line.time_ms), line.text));
            continue;
        }
        let lead: Vec<&LyricSyllable> = voiced
            .iter()
            .copied()
            .filter(|s| !s.is_background)
            .collect();
        let bg: Vec<&LyricSyllable> = voiced
            .iter()
            .copied()
            .filter(|s| s.is_background)
            .collect();
        if !lead.is_empty() {
            rows.push(word_row(line.time_ms, &lead, Some(&line.text), "", ""));
        }
        if !bg.is_empty() {
            rows.push(word_row(bg[0].time_ms, &bg, None, "(", ")"));
        }
    }
    rows.join("\n")
}

fn word_row(
    row_time_ms: i64,
    words: &[&LyricSyllable],
    authored: Option<&str>,
    open: &str,
    close: &str,
) -> String {
    let mut out = format!("[{}]", lrc_stamp(row_time_ms));
    let space_before = space_before_each_word(words, authored);
    for (idx, word) in words.iter().enumerate() {
        if space_before[idx] {
            out.push(' ');
        }
        out.push('<');
        out.push_str(&lrc_stamp(word.time_ms));
        out.push('>');
        if idx == 0 {
            out.push_str(open);
        }
        out.push_str(&word.text.trim().replace('\n', " "));
        if idx + 1 == words.len() {
            out.push_str(close);
        }
    }
    out
}

fn space_before_each_word(words: &[&LyricSyllable], authored: Option<&str>) -> Vec<bool> {
    let text = authored.unwrap_or("");
    let mut cursor = 0usize;
    let mut out = Vec::with_capacity(words.len());
    for (idx, word) in words.iter().enumerate() {
        let token = word.text.trim();
        let found_at = if authored.is_some() && !token.is_empty() {
            text[cursor..].find(token).map(|rel| cursor + rel)
        } else {
            None
        };
        let space = match found_at {
            Some(at) if at - cursor <= MAX_AUTHORED_GAP => {
                let has_ws = text[cursor..at].chars().any(char::is_whitespace);
                cursor = at + token.len();
                has_ws
            }
            _ => !word.append_to_previous,
        };
        out.push(idx > 0 && space);
    }
    out
}

fn lrc_stamp(time_ms: i64) -> String {
    let ms = time_ms.max(0);
    format!(
        "{:02}:{:02}.{:02}",
        ms / 60_000,
        (ms / 1_000) % 60,
        (ms / 10) % 100
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_line_word_and_background_lrc_rows() {
        let lines = vec![
            LyricLine {
                time_ms: 1_230,
                text: "Hello world".to_owned(),
                syllables: vec![
                    LyricSyllable {
                        text: "Hello".to_owned(),
                        time_ms: 1_230,
                        append_to_previous: false,
                        is_background: false,
                    },
                    LyricSyllable {
                        text: "world".to_owned(),
                        time_ms: 1_750,
                        append_to_previous: false,
                        is_background: false,
                    },
                    LyricSyllable {
                        text: "echo".to_owned(),
                        time_ms: 2_000,
                        append_to_previous: false,
                        is_background: true,
                    },
                ],
            },
            LyricLine {
                time_ms: 65_050,
                text: "Plain line".to_owned(),
                syllables: Vec::new(),
            },
        ];
        assert_eq!(
            lines_to_lrc(&lines),
            "[00:01.23]<00:01.23>Hello <00:01.75>world\n[00:02.00]<00:02.00>(echo)\n[01:05.05]Plain line"
        );
    }
}
