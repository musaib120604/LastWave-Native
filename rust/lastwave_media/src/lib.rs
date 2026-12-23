// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

pub mod dsd_id3;
pub mod lrc;
pub mod mp4_crypto;
pub mod mp4_flac;
pub mod ogg_opus;
pub mod tombstone;

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::Path;
use std::slice;

#[no_mangle]
pub unsafe extern "C" fn lw_media_mp4_is_encrypted(path: *const c_char) -> bool {
    if path.is_null() {
        return true;
    }
    let Ok(p) = CStr::from_ptr(path).to_str() else {
        return true;
    };
    mp4_crypto::is_encrypted_file(Path::new(p))
}

#[no_mangle]
pub unsafe extern "C" fn lw_media_mp4_flac_remux(
    input_path: *const c_char,
    output_path: *const c_char,
) -> bool {
    if input_path.is_null() || output_path.is_null() {
        return false;
    }
    let (Ok(inp), Ok(out)) = (
        CStr::from_ptr(input_path).to_str(),
        CStr::from_ptr(output_path).to_str(),
    ) else {
        return false;
    };
    mp4_flac::remux_file(Path::new(inp), Path::new(out))
}

#[no_mangle]
pub unsafe extern "C" fn lw_media_opus_packet_samples(packet: *const u8, len: usize) -> i32 {
    if packet.is_null() || len == 0 {
        return -1;
    }
    ogg_opus::opus_packet_duration_samples(slice::from_raw_parts(packet, len)).unwrap_or(-1)
}

#[no_mangle]
pub unsafe extern "C" fn lw_media_ogg_crc(data: *const u8, len: usize) -> u32 {
    if data.is_null() && len > 0 {
        return 0;
    }
    let buf = if len == 0 {
        &[]
    } else {
        slice::from_raw_parts(data, len)
    };
    ogg_opus::ogg_crc(buf)
}

/// Allocates a formatted tombstone summary string; free with `lw_media_free_string`.
#[no_mangle]
pub unsafe extern "C" fn lw_media_format_tombstone(bytes: *const u8, len: usize) -> *mut c_char {
    if bytes.is_null() || len == 0 {
        return std::ptr::null_mut();
    }
    let Some(summary) = tombstone::format_tombstone(slice::from_raw_parts(bytes, len)) else {
        return std::ptr::null_mut();
    };
    CString::new(summary)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn lw_media_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}
