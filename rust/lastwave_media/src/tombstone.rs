// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Minimal AOSP `tombstone.proto` protobuf wire decoder for native-crash summaries.
//!
//! Direct Rust port of `diagnostics/TombstoneSummary.kt`.

use std::collections::BTreeMap;

const MAX_FRAMES: usize = 48;

struct Frame {
    rel_pc: u64,
    function: String,
    offset: u64,
    file: String,
}

struct ThreadInfo {
    id: i32,
    name: String,
    frames: Vec<Frame>,
}

pub fn format_tombstone(bytes: &[u8]) -> Option<String> {
    let mut tid = -1i32;
    let mut signal = String::new();
    let mut signal_code = String::new();
    let mut fault_address: Option<u64> = None;
    let mut abort_message = String::new();
    let mut page_size = 0u64;
    let mut compat_16kb = false;
    let mut causes = Vec::new();
    let mut threads: BTreeMap<i32, ThreadInfo> = BTreeMap::new();

    Reader::new(bytes)
        .for_each_field(|field, r| match field {
            6 => {
                tid = r.varint()? as i32;
                Some(())
            }
            10 => r.message()?.for_each_field(|f, sr| match f {
                2 => {
                    signal = sr.string()?;
                    Some(())
                }
                4 => {
                    signal_code = sr.string()?;
                    Some(())
                }
                9 => {
                    fault_address = Some(sr.varint()?);
                    Some(())
                }
                _ => sr.skip(),
            }),
            14 => {
                abort_message = r.string()?;
                Some(())
            }
            15 => r.message()?.for_each_field(|f, sr| {
                if f == 1 {
                    causes.push(sr.string()?);
                    Some(())
                } else {
                    sr.skip()
                }
            }),
            16 => r.message()?.for_each_field(|f, sr| {
                if f == 2 {
                    if let Some(info) = parse_thread(sr.message()?) {
                        threads.insert(info.id, info);
                    }
                    Some(())
                } else {
                    sr.skip()
                }
            }),
            22 => {
                page_size = r.varint()?;
                Some(())
            }
            23 => {
                compat_16kb = r.varint()? != 0;
                Some(())
            }
            _ => r.skip(),
        })?;

    if signal.trim().is_empty() && threads.is_empty() {
        return None;
    }

    let mut out = String::new();
    out.push_str(&format!("Signal      : {signal} ({signal_code})"));
    if let Some(addr) = fault_address {
        out.push_str(&format!("  fault addr 0x{addr:x}"));
    }
    out.push('\n');
    if !abort_message.trim().is_empty() {
        out.push_str(&format!("Abort       : {abort_message}\n"));
    }
    for cause in causes {
        out.push_str(&format!("Cause       : {cause}\n"));
    }
    if page_size > 0 {
        out.push_str(&format!("Page size   : {page_size}"));
        if compat_16kb {
            out.push_str("  (ran in 16 KB compatibility mode)");
        }
        out.push('\n');
    }
    let crashing = threads.get(&tid);
    let thread_name = crashing.map_or("?", |t| t.name.as_str());
    out.push_str(&format!("Thread      : {thread_name} (tid={tid})"));
    if let Some(t) = crashing {
        for (idx, frame) in t.frames.iter().take(MAX_FRAMES).enumerate() {
            let sym = if frame.function.trim().is_empty() {
                String::new()
            } else {
                format!(" ({}+{})", frame.function, frame.offset)
            };
            out.push_str(&format!(
                "\n  #{idx:02} pc {:016x}  {}{sym}",
                frame.rel_pc, frame.file
            ));
        }
    }
    Some(out)
}

fn parse_thread(mut reader: Reader<'_>) -> Option<ThreadInfo> {
    let mut id = -1i32;
    let mut name = String::new();
    let mut frames = Vec::new();
    reader.for_each_field(|field, r| match field {
        1 => {
            id = r.varint()? as i32;
            Some(())
        }
        2 => {
            name = r.string()?;
            Some(())
        }
        4 => {
            let mut rel_pc = 0u64;
            let mut function = String::new();
            let mut offset = 0u64;
            let mut file = String::new();
            r.message()?.for_each_field(|f, fr| match f {
                1 => {
                    rel_pc = fr.varint()?;
                    Some(())
                }
                4 => {
                    function = fr.string()?;
                    Some(())
                }
                5 => {
                    offset = fr.varint()?;
                    Some(())
                }
                6 => {
                    file = fr.string()?;
                    Some(())
                }
                _ => fr.skip(),
            })?;
            frames.push(Frame {
                rel_pc,
                function,
                offset,
                file,
            });
            Some(())
        }
        _ => r.skip(),
    })?;
    if id >= 0 {
        Some(ThreadInfo { id, name, frames })
    } else {
        None
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    wire_type: u64,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            wire_type: 0,
        }
    }

    fn for_each_field(&mut self, mut f: impl FnMut(u64, &mut Self) -> Option<()>) -> Option<()> {
        while self.pos < self.bytes.len() {
            let key = self.varint()?;
            self.wire_type = key & 7;
            let field = key >> 3;
            f(field, self)?;
        }
        Some(())
    }

    fn varint(&mut self) -> Option<u64> {
        let mut result = 0u64;
        let mut shift = 0u32;
        loop {
            if self.pos >= self.bytes.len() || shift >= 64 {
                return None;
            }
            let b = self.bytes[self.pos] as u64;
            self.pos += 1;
            result |= (b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Some(result);
            }
            shift += 7;
        }
    }

    fn length_delimited(&mut self) -> Option<&'a [u8]> {
        let len = self.varint()? as usize;
        let end = self.pos.checked_add(len)?;
        if end > self.bytes.len() {
            return None;
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn string(&mut self) -> Option<String> {
        let bytes = self.length_delimited()?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    fn message(&mut self) -> Option<Reader<'a>> {
        Some(Reader::new(self.length_delimited()?))
    }

    fn skip(&mut self) -> Option<()> {
        match self.wire_type {
            0 => {
                self.varint()?;
            }
            1 => {
                self.pos = self.pos.checked_add(8)?;
            }
            2 => {
                self.length_delimited()?;
            }
            5 => {
                self.pos = self.pos.checked_add(4)?;
            }
            _ => return None,
        }
        if self.pos <= self.bytes.len() {
            Some(())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint_enc(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn field_varint(field: u64, v: u64, out: &mut Vec<u8>) {
        varint_enc(field << 3, out);
        varint_enc(v, out);
    }

    fn field_bytes(field: u64, data: &[u8], out: &mut Vec<u8>) {
        varint_enc((field << 3) | 2, out);
        varint_enc(data.len() as u64, out);
        out.extend_from_slice(data);
    }

    #[test]
    fn decodes_minimal_tombstone_proto() {
        let mut sig = Vec::new();
        field_bytes(2, b"SIGSEGV", &mut sig);
        field_bytes(4, b"SEGV_MAPERR", &mut sig);
        field_varint(9, 0xdeadbeef, &mut sig);

        let mut frame = Vec::new();
        field_varint(1, 0x1234, &mut frame);
        field_bytes(4, b"audio_cb", &mut frame);
        field_varint(5, 16, &mut frame);
        field_bytes(6, b"liblastwave_audio.so", &mut frame);

        let mut thread = Vec::new();
        field_varint(1, 42, &mut thread);
        field_bytes(2, b"AudioThread", &mut thread);
        field_bytes(4, &frame, &mut thread);

        let mut threads_entry = Vec::new();
        field_bytes(2, &thread, &mut threads_entry);

        let mut root = Vec::new();
        field_varint(6, 42, &mut root);
        field_bytes(10, &sig, &mut root);
        field_bytes(16, &threads_entry, &mut root);
        field_varint(22, 16384, &mut root);
        field_varint(23, 1, &mut root);

        let formatted = format_tombstone(&root).unwrap();
        assert!(formatted.contains("SIGSEGV (SEGV_MAPERR)  fault addr 0xdeadbeef"));
        assert!(formatted.contains("Page size   : 16384  (ran in 16 KB compatibility mode)"));
        assert!(formatted.contains("Thread      : AudioThread (tid=42)"));
        assert!(formatted.contains("#00 pc 0000000000001234  liblastwave_audio.so (audio_cb+16)"));
    }
}
