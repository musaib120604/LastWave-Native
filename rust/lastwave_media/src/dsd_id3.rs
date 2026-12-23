// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Lightweight ID3v2 reader for DSF / DFF 1-bit DSD audio files.
//!
//! Direct Rust port of `playback/dsd/DsdMetadataReader.kt`.

use std::io::{self, Read, Seek, SeekFrom};

const MAX_TAG_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DsdMetadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub artwork_bytes: Option<Vec<u8>>,
}

pub fn read_dsd_metadata<R: Read + Seek>(reader: &mut R, total_len: u64) -> Option<DsdMetadata> {
    if total_len < 28 {
        return None;
    }
    let mut header = [0u8; 28];
    reader.seek(SeekFrom::Start(0)).ok()?;
    reader.read_exact(&mut header).ok()?;

    let metadata_offset = if &header[0..4] == b"DSD " {
        i64::from_le_bytes(header[20..28].try_into().ok()?)
    } else if &header[0..3] == b"ID3" {
        0
    } else {
        return None;
    };
    if metadata_offset < 0 || (metadata_offset as u64) >= total_len {
        return None;
    }

    reader.seek(SeekFrom::Start(metadata_offset as u64)).ok()?;
    let mut id3_head = [0u8; 10];
    reader.read_exact(&mut id3_head).ok()?;
    if &id3_head[0..3] != b"ID3" {
        return None;
    }
    let major = id3_head[3];
    let flags = id3_head[5];
    let tag_size = read_synchsafe(&id3_head[6..10]);
    if tag_size == 0 {
        return None;
    }
    let to_read = (tag_size as u64).min(MAX_TAG_BYTES).min(total_len - metadata_offset as u64 - 10);
    let mut tag_bytes = vec![0u8; to_read as usize];
    read_some(reader, &mut tag_bytes).ok()?;
    Some(parse_id3_frames(&tag_bytes, major, flags))
}

fn read_some<R: Read>(reader: &mut R, mut buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0usize;
    while !buf.is_empty() {
        let n = reader.read(buf)?;
        if n == 0 {
            break;
        }
        total += n;
        buf = &mut buf[n..];
    }
    Ok(total)
}

#[inline]
fn read_synchsafe(bytes: &[u8]) -> usize {
    (((bytes[0] & 0x7F) as usize) << 21)
        | (((bytes[1] & 0x7F) as usize) << 14)
        | (((bytes[2] & 0x7F) as usize) << 7)
        | ((bytes[3] & 0x7F) as usize)
}

#[inline]
fn read_be32(bytes: &[u8]) -> usize {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

pub fn parse_id3_frames(tag_bytes: &[u8], major: u8, flags: u8) -> DsdMetadata {
    let total = tag_bytes.len();
    let mut offset = 0usize;

    if (flags & 0x40) != 0 && total >= 4 {
        let ext_size = if major == 4 {
            read_synchsafe(&tag_bytes[..4])
        } else {
            read_be32(&tag_bytes[..4]).saturating_add(4)
        };
        offset = ext_size.min(total);
    }

    let mut meta = DsdMetadata::default();
    let min_head = if major <= 2 { 6 } else { 10 };

    while offset + min_head <= total {
        if tag_bytes[offset] == 0 {
            break;
        }
        let (frame_id, frame_size) = if major <= 2 {
            let id = &tag_bytes[offset..offset + 3];
            let sz = ((tag_bytes[offset + 3] as usize) << 16)
                | ((tag_bytes[offset + 4] as usize) << 8)
                | (tag_bytes[offset + 5] as usize);
            offset += 6;
            (id, sz)
        } else {
            let id = &tag_bytes[offset..offset + 4];
            let sz = if major == 4 {
                read_synchsafe(&tag_bytes[offset + 4..offset + 8])
            } else {
                read_be32(&tag_bytes[offset + 4..offset + 8])
            };
            offset += 10;
            (id, sz)
        };
        if frame_size == 0 || offset.checked_add(frame_size).is_none_or(|e| e > total) {
            break;
        }
        let data = &tag_bytes[offset..offset + frame_size];
        offset += frame_size;

        match frame_id {
            b"TIT2" | b"TT2" => {
                if let Some(s) = decode_text(data).filter(|s| !s.trim().is_empty()) {
                    meta.title = Some(s);
                }
            }
            b"TPE1" | b"TP1" => {
                if let Some(s) = decode_text(data).filter(|s| !s.trim().is_empty()) {
                    meta.artist = Some(s);
                }
            }
            b"TALB" | b"TAL" => {
                if let Some(s) = decode_text(data).filter(|s| !s.trim().is_empty()) {
                    meta.album = Some(s);
                }
            }
            b"TPE2" | b"TP2" => {
                if let Some(s) = decode_text(data).filter(|s| !s.trim().is_empty()) {
                    meta.album_artist = Some(s);
                }
            }
            b"TRCK" | b"TRK" => {
                if let Some(idx) = decode_text(data).and_then(|s| parse_index_part(&s)) {
                    meta.track_number = Some(idx);
                }
            }
            b"TPOS" | b"TPA" => {
                if let Some(idx) = decode_text(data).and_then(|s| parse_index_part(&s)) {
                    meta.disc_number = Some(idx);
                }
            }
            b"APIC" | b"PIC" => {
                if meta.artwork_bytes.is_none() {
                    meta.artwork_bytes = decode_apic(data, major <= 2);
                }
            }
            _ => {}
        }
    }
    meta
}

fn decode_text(frame_data: &[u8]) -> Option<String> {
    if frame_data.is_empty() {
        return None;
    }
    let enc = frame_data[0];
    let body = &frame_data[1..];
    let raw = match enc {
        1 => decode_utf16_with_bom(body),
        2 => decode_utf16_be(body),
        3 => String::from_utf8(body.to_vec()).ok()?,
        _ => body.iter().map(|&b| b as char).collect(),
    };
    Some(raw.trim().trim_matches('\0').to_owned())
}

fn decode_utf16_with_bom(body: &[u8]) -> String {
    let (be, slice) = if body.starts_with(&[0xFE, 0xFF]) {
        (true, &body[2..])
    } else if body.starts_with(&[0xFF, 0xFE]) {
        (false, &body[2..])
    } else {
        (true, body)
    };
    let units: Vec<u16> = slice
        .chunks_exact(2)
        .map(|c| {
            if be {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_utf16_be(body: &[u8]) -> String {
    let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn parse_index_part(raw: &str) -> Option<i32> {
    let clean = raw
        .trim()
        .split('/')
        .next()?
        .split(' ')
        .next()?
        .trim();
    clean.parse::<i32>().ok().filter(|&v| v > 0)
}

fn decode_apic(frame_data: &[u8], is_v2: bool) -> Option<Vec<u8>> {
    if frame_data.len() < 6 {
        return None;
    }
    let enc = frame_data[0];
    let mut pos = 1usize;
    if is_v2 {
        pos += 3;
    } else {
        while pos < frame_data.len() && frame_data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if pos >= frame_data.len() {
        return None;
    }
    pos += 1; // picture type
    if enc == 1 || enc == 2 {
        while pos + 1 < frame_data.len() && !(frame_data[pos] == 0 && frame_data[pos + 1] == 0) {
            pos += 2;
        }
        pos += 2;
    } else {
        while pos < frame_data.len() && frame_data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if pos >= frame_data.len() {
        return None;
    }
    Some(frame_data[pos..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn id3_frame(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(10 + payload.len());
        out.extend_from_slice(id);
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn parses_dsf_id3v23_tags_and_apic() {
        let mut body = Vec::new();
        body.extend_from_slice(&id3_frame(b"TIT2", b"\x03Kind of Blue"));
        body.extend_from_slice(&id3_frame(b"TPE1", b"\x03Miles Davis"));
        body.extend_from_slice(&id3_frame(b"TRCK", b"\x033/9"));
        body.extend_from_slice(&id3_frame(b"APIC", b"\x00image/jpeg\x00\x03\x00\xFF\xD8\xFF"));

        let mut dsf = vec![0u8; 28];
        dsf[0..4].copy_from_slice(b"DSD ");
        dsf[20..28].copy_from_slice(&28u64.to_le_bytes());

        let sz = body.len() as u32;
        let ss = [
            ((sz >> 21) & 0x7F) as u8,
            ((sz >> 14) & 0x7F) as u8,
            ((sz >> 7) & 0x7F) as u8,
            (sz & 0x7F) as u8,
        ];
        dsf.extend_from_slice(b"ID3");
        dsf.push(3);
        dsf.push(0);
        dsf.push(0);
        dsf.extend_from_slice(&ss);
        dsf.extend_from_slice(&body);

        let meta = read_dsd_metadata(&mut Cursor::new(&dsf), dsf.len() as u64).unwrap();
        assert_eq!(meta.title.as_deref(), Some("Kind of Blue"));
        assert_eq!(meta.artist.as_deref(), Some("Miles Davis"));
        assert_eq!(meta.track_number, Some(3));
        assert_eq!(meta.artwork_bytes.as_deref(), Some(&[0xFF, 0xD8, 0xFF][..]));
    }
}
