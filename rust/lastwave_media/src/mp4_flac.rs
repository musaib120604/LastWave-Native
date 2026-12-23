// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Lossless fMP4 FLAC remuxer (`dfLa` + `mdat` -> standalone `.flac`).
//!
//! Direct Rust port of `data/download/Mp4FlacRemuxer.kt`.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const FLAC_MAGIC: &[u8; 4] = b"fLaC";
const STREAMINFO_TYPE: u8 = 0;
const STREAMINFO_LENGTH: usize = 34;
const LAST_METADATA_BLOCK_FLAG: u8 = 0x80;
const MAX_MOOV_BYTES: u64 = 8 * 1024 * 1024;
const SPATIAL_BOXES: &[&[u8; 4]] = &[b"ec-3", b"dec3", b"ac-4", b"dac4"];
const COPY_BUFFER: usize = 64 * 1024;

pub struct Mp4Layout {
    pub moov: Option<Vec<u8>>,
    pub mdat_ranges: Vec<(u64, u64)>,
}

pub fn read_layout<R: Read + Seek>(reader: &mut R, total_len: u64) -> io::Result<Mp4Layout> {
    let mut moov: Option<Vec<u8>> = None;
    let mut mdat_ranges = Vec::new();
    let mut header = [0u8; 16];
    let mut pos = 0u64;

    while pos.saturating_add(8) <= total_len {
        reader.seek(SeekFrom::Start(pos))?;
        if reader.read(&mut header[..8])? < 8 {
            break;
        }
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let box_type: [u8; 4] = [header[4], header[5], header[6], header[7]];
        let (box_size, header_size) = if size32 == 1 {
            if reader.read(&mut header[8..16])? < 8 {
                break;
            }
            (
                u64::from_be_bytes(header[8..16].try_into().expect("8 bytes")),
                16u64,
            )
        } else if size32 == 0 {
            (total_len - pos, 8u64)
        } else {
            (size32 as u64, 8u64)
        };
        if box_size < header_size {
            break;
        }
        let payload_start = pos + header_size;
        let payload_size = box_size - header_size;
        if payload_start.checked_add(payload_size).is_none_or(|e| e > total_len) {
            break;
        }
        if &box_type == b"moov" && moov.is_none() && (1..=MAX_MOOV_BYTES).contains(&payload_size) {
            let mut buf = vec![0u8; payload_size as usize];
            reader.seek(SeekFrom::Start(payload_start))?;
            reader.read_exact(&mut buf)?;
            moov = Some(buf);
        } else if &box_type == b"mdat" && payload_size > 0 {
            mdat_ranges.push((payload_start, payload_size));
        }
        pos += box_size;
    }
    Ok(Mp4Layout { moov, mdat_ranges })
}

pub fn find_metadata_blocks(moov: &[u8]) -> Option<Vec<u8>> {
    let mut from = 0usize;
    while let Some(rel) = find_bytes(&moov[from..], b"dfLa") {
        let tag_index = from + rel;
        if tag_index >= 4 {
            let box_start = tag_index - 4;
            let declared = u32::from_be_bytes([
                moov[box_start],
                moov[box_start + 1],
                moov[box_start + 2],
                moov[box_start + 3],
            ]) as usize;
            let box_end = if declared >= 12 && box_start + declared <= moov.len() {
                box_start + declared
            } else {
                moov.len()
            };
            let payload_start = tag_index + 4;
            if payload_start < box_end {
                let payload = &moov[payload_start..box_end];
                if let Some(chain) = parse_metadata_chain(payload, 0) {
                    return Some(chain);
                }
                if let Some(chain) = parse_metadata_chain(payload, 4) {
                    return Some(chain);
                }
            }
        }
        from = tag_index + 4;
    }
    None
}

pub fn parse_metadata_chain(payload: &[u8], start: usize) -> Option<Vec<u8>> {
    if payload.len().saturating_sub(start) < 4 {
        return None;
    }
    let mut cursor = start;
    let mut first = true;
    let mut last_block_start: Option<usize> = None;

    while cursor + 4 <= payload.len() {
        let first_byte = payload[cursor];
        let block_type = first_byte & 0x7F;
        let block_len = ((payload[cursor + 1] as usize) << 16)
            | ((payload[cursor + 2] as usize) << 8)
            | (payload[cursor + 3] as usize);
        if first && (block_type != STREAMINFO_TYPE || block_len != STREAMINFO_LENGTH) {
            return None;
        }
        if cursor + 4 + block_len > payload.len() {
            return None;
        }
        last_block_start = Some(cursor);
        first = false;
        cursor += 4 + block_len;
        if (first_byte & LAST_METADATA_BLOCK_FLAG) != 0 {
            break;
        }
    }
    let last_start = last_block_start?;
    let end = cursor.min(payload.len());
    if end <= start {
        return None;
    }
    let mut blocks = payload[start..end].to_vec();
    let rel_last = last_start - start;
    if rel_last < blocks.len() {
        blocks[rel_last] |= LAST_METADATA_BLOCK_FLAG;
    }
    Some(blocks)
}

pub fn is_mp4_flac_reader<R: Read + Seek>(reader: &mut R, total_len: u64) -> bool {
    read_layout(reader, total_len)
        .ok()
        .and_then(|l| l.moov)
        .and_then(|m| find_metadata_blocks(&m))
        .is_some()
}

pub fn is_mp4_spatial_reader<R: Read + Seek>(reader: &mut R, total_len: u64) -> bool {
    read_layout(reader, total_len)
        .ok()
        .and_then(|l| l.moov)
        .is_some_and(|m| SPATIAL_BOXES.iter().any(|tag| find_bytes(&m, *tag).is_some()))
}

pub fn remux_reader<R: Read + Seek, W: Write>(
    reader: &mut R,
    total_len: u64,
    writer: &mut W,
) -> io::Result<bool> {
    let layout = read_layout(reader, total_len)?;
    let Some(moov) = layout.moov else {
        return Ok(false);
    };
    let Some(metadata_blocks) = find_metadata_blocks(&moov) else {
        return Ok(false);
    };
    if layout.mdat_ranges.is_empty() {
        return Ok(false);
    }
    writer.write_all(FLAC_MAGIC)?;
    writer.write_all(&metadata_blocks)?;
    let mut buf = vec![0u8; COPY_BUFFER];
    for (offset, mut remaining) in layout.mdat_ranges {
        reader.seek(SeekFrom::Start(offset))?;
        while remaining > 0 {
            let chunk = remaining.min(buf.len() as u64) as usize;
            let n = reader.read(&mut buf[..chunk])?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            remaining -= n as u64;
        }
    }
    writer.flush()?;
    Ok(true)
}

pub fn remux_file(input: &Path, output: &Path) -> bool {
    if input == output {
        return false;
    }
    let Ok(meta) = std::fs::metadata(input) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if std::fs::metadata(output).is_ok_and(|m| m.len() > 0) {
        return false;
    }
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() && std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let Ok(mut src) = File::open(input) else {
        return false;
    };
    let Ok(mut dst) = File::create(output) else {
        return false;
    };
    match remux_reader(&mut src, meta.len(), &mut dst) {
        Ok(true) => std::fs::metadata(output).is_ok_and(|m| m.len() > 0),
        _ => {
            let _ = std::fs::remove_file(output);
            false
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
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
    fn remuxes_dfla_and_mdat_into_standalone_flac() {
        let mut streaminfo = vec![0x00u8, 0x00, 0x00, 34]; // non-last STREAMINFO, len=34
        streaminfo.extend_from_slice(&[0x10; 34]);
        let mut dfla_payload = vec![0u8; 4]; // FullBox version/flags
        dfla_payload.extend_from_slice(&streaminfo);
        let dfla = make_box(b"dfLa", &dfla_payload);
        let moov = make_box(b"moov", &dfla);
        let frame_data = b"\xFF\xF8testframe";
        let mdat = make_box(b"mdat", frame_data);

        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&moov);
        mp4.extend_from_slice(&mdat);

        assert!(is_mp4_flac_reader(&mut Cursor::new(&mp4), mp4.len() as u64));
        assert!(!is_mp4_spatial_reader(&mut Cursor::new(&mp4), mp4.len() as u64));

        let mut flac = Vec::new();
        assert!(remux_reader(&mut Cursor::new(&mp4), mp4.len() as u64, &mut flac).unwrap());
        assert_eq!(&flac[..4], b"fLaC");
        assert_eq!(flac[4], 0x80); // LAST flag forced on final metadata block
        assert_eq!(&flac[4 + 38..], frame_data);
    }
}
