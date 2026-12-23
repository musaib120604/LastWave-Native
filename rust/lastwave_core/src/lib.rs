// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

pub mod artist_helper;
pub mod playlist_namer;
pub mod release_checks;
pub mod scrobble_meta;
pub mod sentry_privacy;

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::Path;

#[no_mangle]
pub unsafe extern "C" fn lw_core_is_newer_version(
    remote: *const c_char,
    local: *const c_char,
) -> bool {
    if remote.is_null() || local.is_null() {
        return false;
    }
    let (Ok(r), Ok(l)) = (CStr::from_ptr(remote).to_str(), CStr::from_ptr(local).to_str()) else {
        return false;
    };
    release_checks::is_newer_version(r, l)
}

#[no_mangle]
pub unsafe extern "C" fn lw_core_digest_matches_file(
    path: *const c_char,
    digest: *const c_char,
) -> bool {
    if path.is_null() || digest.is_null() {
        return false;
    }
    let (Ok(p), Ok(d)) = (CStr::from_ptr(path).to_str(), CStr::from_ptr(digest).to_str()) else {
        return false;
    };
    release_checks::digest_matches_file(Path::new(p), d)
}

/// Allocates a scrubbed NUL-terminated UTF-8 string; free with `lw_core_free_string`.
#[no_mangle]
pub unsafe extern "C" fn lw_core_scrub_privacy(input: *const c_char) -> *mut c_char {
    if input.is_null() {
        return std::ptr::null_mut();
    }
    let text = CStr::from_ptr(input).to_string_lossy();
    let scrubbed = sentry_privacy::scrub(&text);
    CString::new(scrubbed)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn lw_core_is_stat(raw: *const c_char) -> bool {
    if raw.is_null() {
        return false;
    }
    let text = CStr::from_ptr(raw).to_string_lossy();
    artist_helper::is_play_count_or_stat(&text)
}

/// Allocates a canonical release-type string or returns null; free with `lw_core_free_string`.
#[no_mangle]
pub unsafe extern "C" fn lw_core_canonical_release_type(raw: *const c_char) -> *mut c_char {
    if raw.is_null() {
        return std::ptr::null_mut();
    }
    let text = CStr::from_ptr(raw).to_string_lossy();
    artist_helper::canonical_release_type(&text)
        .and_then(|s| CString::new(s).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Allocates the primary artist name; free with `lw_core_free_string`.
#[no_mangle]
pub unsafe extern "C" fn lw_core_primary_artist(raw: *const c_char) -> *mut c_char {
    if raw.is_null() {
        return std::ptr::null_mut();
    }
    let text = CStr::from_ptr(raw).to_string_lossy();
    CString::new(artist_helper::primary_artist(&text))
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Allocates the normalized `"title|artist"` discovery key; free with `lw_core_free_string`.
#[no_mangle]
pub unsafe extern "C" fn lw_core_normalized_discovery_key(
    title: *const c_char,
    artist: *const c_char,
) -> *mut c_char {
    if title.is_null() || artist.is_null() {
        return std::ptr::null_mut();
    }
    let t = CStr::from_ptr(title).to_string_lossy();
    let a = CStr::from_ptr(artist).to_string_lossy();
    CString::new(scrobble_meta::normalized_discovery_key(&t, &a))
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
pub unsafe extern "C" fn lw_core_generate_playlist_name(seed: u64) -> *mut c_char {
    CString::new(playlist_namer::generate_unique_name(&[], seed))
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
pub unsafe extern "C" fn lw_core_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}
