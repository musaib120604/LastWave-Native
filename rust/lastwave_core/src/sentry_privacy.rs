// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Credential scrubbing matching `core/src/main/java/com/lastwave/core/diagnostics/SentryPrivacy.kt`.
//!
//! Hand-written zero-dependency scanner matching the two regex rules exactly:
//! 1. `(?i)\b(api_key|api_sig|sk|session_key|token|access_token|refresh_token|key|secret|password|signature|auth)=([^&\s"'#]+)`
//! 2. `(?i)\b(bearer|token)\s+[A-Za-z0-9._~+/=-]{12,}`

const SECRET_KEYS: &[&str] = &[
    "api_key",
    "api_sig",
    "sk",
    "session_key",
    "token",
    "access_token",
    "refresh_token",
    "key",
    "secret",
    "password",
    "signature",
    "auth",
];

const BEARER_KEYS: &[&str] = &["bearer", "token"];

#[inline]
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_param_value_byte(b: u8) -> bool {
    !matches!(b, b'&' | b'"' | b'\'' | b'#') && !b.is_ascii_whitespace()
}

#[inline]
fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-')
}

fn match_ci_word(bytes: &[u8], pos: usize, keywords: &[&str]) -> Option<usize> {
    if pos > 0 && is_word_byte(bytes[pos - 1]) {
        return None;
    }
    for &kw in keywords {
        let end = pos + kw.len();
        if end <= bytes.len() && bytes[pos..end].eq_ignore_ascii_case(kw.as_bytes()) {
            return Some(end);
        }
    }
    None
}

fn scrub_secret_params(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(key_end) = match_ci_word(bytes, i, SECRET_KEYS) {
            if key_end < bytes.len() && bytes[key_end] == b'=' {
                let mut val_end = key_end + 1;
                while val_end < bytes.len() && is_param_value_byte(bytes[val_end]) {
                    val_end += 1;
                }
                if val_end > key_end + 1 {
                    out.push_str(&input[i..key_end + 1]);
                    out.push_str("[Filtered]");
                    i = val_end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().expect("valid UTF-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn scrub_bearer_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(key_end) = match_ci_word(bytes, i, BEARER_KEYS) {
            let mut ws_end = key_end;
            while ws_end < bytes.len() && bytes[ws_end].is_ascii_whitespace() {
                ws_end += 1;
            }
            if ws_end > key_end {
                let mut tok_end = ws_end;
                while tok_end < bytes.len() && is_token_byte(bytes[tok_end]) {
                    tok_end += 1;
                }
                if tok_end - ws_end >= 12 {
                    out.push_str(&input[i..key_end]);
                    out.push_str(" [Filtered]");
                    i = tok_end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().expect("valid UTF-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Scrubs credentials from URLs, error strings, breadcrumbs, and log bodies.
pub fn scrub(text: &str) -> String {
    scrub_bearer_tokens(&scrub_secret_params(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_query_secrets_and_bearer_tokens() {
        let url = "https://ws.audioscrobbler.com/2.0/?method=track.scrobble&api_key=abc123&sk=xyz789&format=json";
        assert_eq!(
            scrub(url),
            "https://ws.audioscrobbler.com/2.0/?method=track.scrobble&api_key=[Filtered]&sk=[Filtered]&format=json"
        );
        assert_eq!(
            scrub("Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"),
            "Authorization: Bearer [Filtered]"
        );
        assert_eq!(
            scrub("token   short"),
            "token   short"
        );
        assert_eq!(
            scrub("monkey=banana"),
            "monkey=banana"
        );
    }

    #[test]
    fn handles_unicode_safely() {
        let text = "café token=秘密&foo=bar Bearer abcdef123456";
        assert_eq!(scrub(text), "café token=[Filtered]&foo=bar Bearer [Filtered]");
    }
}
