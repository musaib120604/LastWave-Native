// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Ogg page framing, CRC-32, lacing, and Opus packet duration parsing.
//!
//! Direct Rust port of the pure codec/container logic in
//! `data/download/WebmOpusRemuxer.kt`.

pub const OGG_CAPTURE_PATTERN: &[u8; 4] = b"OggS";
pub const OPUS_HEAD: &[u8; 8] = b"OpusHead";
pub const OPUS_TAGS: &[u8; 8] = b"OpusTags";
pub const OGG_MAX_SEGMENTS: usize = 255;

const OGG_CRC_POLYNOMIAL: u32 = 0x04C1_1DB7;

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut rem = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            if (rem & 0x8000_0000) != 0 {
                rem = (rem << 1) ^ OGG_CRC_POLYNOMIAL;
            } else {
                rem <<= 1;
            }
            bit += 1;
        }
        table[i] = rem;
        i += 1;
    }
    table
}

const OGG_CRC_TABLE: [u32; 256] = build_crc_table();

pub fn ogg_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in bytes {
        let idx = (((crc >> 24) as u8) ^ b) as usize;
        crc = (crc << 8) ^ OGG_CRC_TABLE[idx];
    }
    crc
}

pub fn empty_opus_tags(vendor: &str) -> Vec<u8> {
    let vendor_bytes = vendor.as_bytes();
    let mut out = Vec::with_capacity(8 + 4 + vendor_bytes.len() + 4);
    out.extend_from_slice(OPUS_TAGS);
    out.extend_from_slice(&(vendor_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(vendor_bytes);
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

pub fn packet_lacing(packet_size: usize) -> Vec<u8> {
    let full_segments = packet_size / 255;
    let mut out = vec![255u8; full_segments + 1];
    out[full_segments] = (packet_size % 255) as u8;
    out
}

pub fn build_ogg_page(
    header_type: u8,
    granule_position: i64,
    serial_number: i32,
    sequence_number: u32,
    lacing: &[u8],
    data: &[u8],
) -> Option<Vec<u8>> {
    if lacing.len() > OGG_MAX_SEGMENTS {
        return None;
    }
    let laced_sum: usize = lacing.iter().map(|&b| b as usize).sum();
    if laced_sum != data.len() {
        return None;
    }
    let mut page = Vec::with_capacity(27 + lacing.len() + data.len());
    page.extend_from_slice(OGG_CAPTURE_PATTERN);
    page.push(0); // stream structure version
    page.push(header_type);
    page.extend_from_slice(&granule_position.to_le_bytes());
    page.extend_from_slice(&serial_number.to_le_bytes());
    page.extend_from_slice(&sequence_number.to_le_bytes());
    page.extend_from_slice(&0u32.to_le_bytes()); // CRC placeholder
    page.push(lacing.len() as u8);
    page.extend_from_slice(lacing);
    page.extend_from_slice(data);

    let crc = ogg_crc(&page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    Some(page)
}

/// Returns the duration (in 48 kHz samples) of one raw Opus packet.
pub fn opus_packet_duration_samples(packet: &[u8]) -> Option<i32> {
    if packet.is_empty() {
        return None;
    }
    let toc = packet[0];
    let configuration = toc >> 3;
    let samples_per_frame = if configuration < 12 {
        match configuration & 0x03 {
            0 => 480,
            1 => 960,
            2 => 1_920,
            _ => 2_880,
        }
    } else if configuration < 16 {
        if (configuration & 0x01) == 0 {
            480
        } else {
            960
        }
    } else {
        120 << (configuration & 0x03)
    };
    let frame_count = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        _ => {
            if packet.len() >= 2 {
                (packet[1] & 0x3F) as i32
            } else {
                return None;
            }
        }
    };
    if !(1..=48).contains(&frame_count) {
        return None;
    }
    let total = samples_per_frame * frame_count;
    if (120..=5_760).contains(&total) {
        Some(total)
    } else {
        None
    }
}

pub fn is_valid_ogg_bytes(bytes: &[u8]) -> bool {
    bytes.len() > 64 && bytes.starts_with(OGG_CAPTURE_PATTERN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_crc_checked_ogg_page_and_parses_opus_toc() {
        let tags = empty_opus_tags("LastWave");
        let lacing = packet_lacing(tags.len());
        let page = build_ogg_page(0x02, 0, 1234, 0, &lacing, &tags).unwrap();
        assert_eq!(&page[..4], b"OggS");
        assert_eq!(page[5], 0x02);

        let mut zeroed = page.clone();
        zeroed[22..26].fill(0);
        assert_eq!(
            u32::from_le_bytes(page[22..26].try_into().unwrap()),
            ogg_crc(&zeroed)
        );

        // CELT 20ms mono, 1 frame -> configuration 17 (<<3 = 0x88) => 240 * 2? Wait: 17 & 3 = 1 -> 240.
        assert_eq!(opus_packet_duration_samples(&[17 << 3]), Some(240));
        // SILK 20ms, 2 frames -> config 1, code 1 => 960 * 2 = 1920.
        assert_eq!(opus_packet_duration_samples(&[(1 << 3) | 1]), Some(1920));
        assert_eq!(opus_packet_duration_samples(&[]), None);
    }
}
