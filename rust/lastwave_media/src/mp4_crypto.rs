// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! ISO-BMFF (MP4/fMP4) CENC sample-encryption scanner.
//!
//! Direct Rust port of `data/download/Mp4EncryptionScanner.kt`. Walks the box
//! structure instead of scanning raw ciphertext; malformed or truncated files
//! fail closed (`true`) toward the DRM path.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const CONTAINERS: &[&[u8; 4]] = &[
    b"moov", b"trak", b"mdia", b"minf", b"stbl", b"moof", b"traf", b"mfra", b"edts", b"mvex",
    b"strk", b"sinf", b"schi",
];
const PROTECTION_BOXES: &[&[u8; 4]] = &[b"senc", b"saiz", b"saio", b"sbgp", b"sgpd"];

pub fn is_encrypted_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let Ok(mut file) = File::open(path) else {
        return true;
    };
    walk(&mut file, 0, meta.len()).unwrap_or(true)
}

pub fn is_encrypted_reader<R: Read + Seek>(reader: &mut R, total_len: u64) -> bool {
    if total_len == 0 {
        return false;
    }
    walk(reader, 0, total_len).unwrap_or(true)
}

fn walk<R: Read + Seek>(reader: &mut R, start: u64, end: u64) -> io::Result<bool> {
    let mut off = start;
    let mut header = [0u8; 16];
    while off.saturating_add(8) <= end {
        reader.seek(SeekFrom::Start(off))?;
        reader.read_exact(&mut header[..8])?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let box_type: [u8; 4] = [header[4], header[5], header[6], header[7]];
        let (size, header_size) = if size32 == 1 {
            if off.saturating_add(16) > end {
                return Ok(true);
            }
            reader.read_exact(&mut header[8..16])?;
            let size64 = u64::from_be_bytes(header[8..16].try_into().expect("8 bytes"));
            (size64, 16u64)
        } else if size32 == 0 {
            (end - off, 8u64)
        } else {
            (size32 as u64, 8u64)
        };
        if size < header_size || off.checked_add(size).is_none_or(|e| e > end) {
            return Ok(true);
        }
        if PROTECTION_BOXES.contains(&&box_type) {
            return Ok(true);
        }
        if CONTAINERS.contains(&&box_type) && size > header_size {
            if walk(reader, off + header_size, off + size)? {
                return Ok(true);
            }
        }
        if size == 0 {
            break;
        }
        off += size;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn make_box(ty: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(ty);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn detects_cenc_box_and_ignores_clear_mdat() {
        let clear = make_box(b"mdat", b"randomsencbytes");
        assert!(!is_encrypted_reader(
            &mut Cursor::new(&clear),
            clear.len() as u64
        ));

        let senc = make_box(b"senc", &[0; 8]);
        let traf = make_box(b"traf", &senc);
        let moof = make_box(b"moof", &traf);
        assert!(is_encrypted_reader(
            &mut Cursor::new(&moof),
            moof.len() as u64
        ));

        let truncated = [0, 0, 0, 20, b'm', b'o', b'o', b'v'];
        assert!(is_encrypted_reader(
            &mut Cursor::new(&truncated),
            truncated.len() as u64
        ));
    }
}
