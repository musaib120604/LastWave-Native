// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Release version comparison and SHA-256 asset digest checks.
//!
//! Direct Rust port of `core/src/main/java/com/lastwave/core/update/ReleaseChecks.kt`.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use lastwave_audio::secrets::{constant_time_eq, hex_encode_lower, Sha256};

/// Compares release tags like `"v5.6.0"` vs `"5.5.0-beta"`.
pub fn is_newer_version(remote: &str, local: &str) -> bool {
    if remote.trim().is_empty() || local.trim().is_empty() {
        return false;
    }
    let clean_remote = strip_tag(remote);
    let clean_local = strip_tag(local);
    if clean_remote == clean_local {
        return false;
    }
    let r_parts: Vec<i32> = clean_remote
        .split('.')
        .filter_map(|p| p.parse::<i32>().ok())
        .collect();
    let l_parts: Vec<i32> = clean_local
        .split('.')
        .filter_map(|p| p.parse::<i32>().ok())
        .collect();
    let max_len = r_parts.len().max(l_parts.len());
    for i in 0..max_len {
        let r = r_parts.get(i).copied().unwrap_or(0);
        let l = l_parts.get(i).copied().unwrap_or(0);
        if r > l {
            return true;
        }
        if r < l {
            return false;
        }
    }
    false
}

fn strip_tag(version: &str) -> &str {
    let without_v = version
        .strip_prefix('v')
        .or_else(|| version.strip_prefix('V'))
        .unwrap_or(version);
    without_v.split('-').next().unwrap_or(without_v)
}

/// Checks whether `reader`'s SHA-256 matches GitHub's `"sha256:<64 hex>"` digest.
pub fn digest_matches_reader<R: Read>(mut reader: R, digest: &str) -> io::Result<bool> {
    let Some(expected) = digest.strip_prefix("sha256:") else {
        return Ok(false);
    };
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual_hex = hex_encode_lower(&hasher.finalize());
    let expected_lower = expected.to_ascii_lowercase();
    Ok(constant_time_eq(
        actual_hex.as_bytes(),
        expected_lower.as_bytes(),
    ))
}

/// Checks whether the file at `path` matches GitHub's `"sha256:<64 hex>"` digest.
pub fn digest_matches_file(path: &Path, digest: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    digest_matches_reader(file, digest).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparisons_match_kotlin_rules() {
        assert!(is_newer_version("v5.6.0", "5.5.0"));
        assert!(is_newer_version("V5.5.1", "5.5.0"));
        assert!(is_newer_version("5.5.0.1", "5.5.0"));
        assert!(!is_newer_version("5.5.0", "v5.5.0"));
        assert!(!is_newer_version("5.5.0-rc1", "5.5.0"));
        assert!(!is_newer_version("5.4.9", "5.5.0"));
        assert!(!is_newer_version(" ", "5.5.0"));
    }

    #[test]
    fn digest_check_validates_format_and_hash() {
        let data = b"abc";
        let valid = "sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert!(digest_matches_reader(&data[..], valid).unwrap());
        assert!(!digest_matches_reader(&data[..], "sha256:00").unwrap());
        assert!(!digest_matches_reader(&data[..], "md5:1234").unwrap());
    }
}
