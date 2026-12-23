// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

pub mod release_checks;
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
pub unsafe extern "C" fn lw_core_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}
