// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Cryptographic primitives and addon request signing vault.
//!
//! Direct Rust port of `app/src/main/cpp/SecretsBridge.cpp` (pure-Rust
//! SHA-256, HMAC-SHA256, constant-time compare, fragment reconstruction,
//! volatile buffer scrubbing, URL parsing, and package allowlist).
//! No secret material is embedded in this source file.

use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
    0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
    0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
    0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
    0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
    0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
    0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
    0xc671_78f2,
];

fn sha256_process_block(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            block[i * 4],
            block[i * 4 + 1],
            block[i * 4 + 2],
            block[i * 4 + 3],
        ]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

/// Streaming SHA-256 hasher (also reused by `lastwave_core` for file digests).
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub const fn new() -> Self {
        Self {
            state: [
                0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c,
                0x1f83_d9ab, 0x5be0_cd19,
            ],
            buffer: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            if data.len() < need {
                self.buffer[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
                self.buf_len += data.len();
                return;
            }
            self.buffer[self.buf_len..64].copy_from_slice(&data[..need]);
            let block = self.buffer;
            sha256_process_block(&mut self.state, &block);
            self.buf_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("slice length is 64");
            sha256_process_block(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let total_bits = self.total_len.wrapping_mul(8);
        let mut tail = [0u8; 128];
        tail[..self.buf_len].copy_from_slice(&self.buffer[..self.buf_len]);
        let mut rem = self.buf_len;
        tail[rem] = 0x80;
        rem += 1;
        let pad_to = if rem <= 56 { 56 } else { 120 };
        tail[pad_to..pad_to + 8].copy_from_slice(&total_bits.to_be_bytes());
        for chunk in tail[..pad_to + 8].chunks_exact(64) {
            let block: &[u8; 64] = chunk.try_into().expect("chunk length is 64");
            sha256_process_block(&mut self.state, block);
        }
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let h = sha256(key);
        k_block[..32].copy_from_slice(&h);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = k_block[i] ^ 0x36;
        opad[i] = k_block[i] ^ 0x5c;
    }

    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(&inner_hash);
    let result = outer.finalize();

    zeroize(&mut k_block);
    zeroize(&mut ipad);
    zeroize(&mut opad);
    result
}

/// Volatile zeroize that resists dead-store elimination.
#[inline]
pub fn zeroize(buf: &mut [u8]) {
    for byte in buf {
        // SAFETY: `byte` is a valid aligned mutable reference.
        unsafe { ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Constant-time equality comparison for fixed-length secrets / hex digests.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        // SAFETY: `read_volatile` prevents early-exit short-circuiting.
        diff |= unsafe { ptr::read_volatile(&x) ^ ptr::read_volatile(&y) };
    }
    diff == 0
}

pub fn hex_encode_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Official package allowlist (standard client + vivo Origin Island build).
#[inline]
pub fn is_allowed_package(package_name: &str) -> bool {
    package_name == "com.lastwave.app" || package_name == "com.tencent.qqmusic"
}

pub fn derive_keystream(key: &[u8], salt: &[u8], out: &mut [u8]) {
    let mut generated = 0usize;
    let mut counter = 0u32;
    let mut msg = Vec::with_capacity(salt.len() + 4);
    while generated < out.len() {
        msg.clear();
        msg.extend_from_slice(salt);
        msg.extend_from_slice(&counter.to_be_bytes());
        let block = hmac_sha256(key, &msg);
        let to_copy = block.len().min(out.len() - generated);
        out[generated..generated + to_copy].copy_from_slice(&block[..to_copy]);
        generated += to_copy;
        counter = counter.wrapping_add(1);
    }
}

/// Borrowed XOR-masked fragment mirroring `PrepareNativeBridgeTask`.
#[derive(Clone, Copy)]
pub struct SecretFragment<'a> {
    pub data: &'a [u8],
    pub mask: u8,
}

/// Reconstructs a client secret from XOR fragments encrypted under
/// `HMAC-SHA256(cert_hash, salt || counter)`. Returns the secret length written
/// into `out_secret`.
pub fn reconstruct_client_secret(
    cert_hash: &[u8; 32],
    salt: &[u8; 16],
    total_len: usize,
    fragments: &[SecretFragment<'_>],
    out_secret: &mut [u8; 128],
) -> usize {
    if fragments.is_empty() || total_len == 0 || total_len > 128 {
        return 0;
    }
    let mut ciphertext = [0u8; 128];
    let mut offset = 0usize;
    for frag in fragments {
        for &b in frag.data {
            if offset < ciphertext.len() {
                ciphertext[offset] = b ^ frag.mask;
                offset += 1;
            }
        }
    }
    if offset < total_len {
        zeroize(&mut ciphertext);
        return 0;
    }
    let mut keystream = [0u8; 128];
    derive_keystream(cert_hash, salt, &mut keystream[..total_len]);
    for i in 0..total_len {
        out_secret[i] = ciphertext[i] ^ keystream[i];
    }
    zeroize(&mut ciphertext);
    zeroize(&mut keystream);
    total_len
}

/// Parses an addon request URL into `(path, token)`. Matches C++ `parseAddonUrl`.
pub fn parse_addon_url(url: &str) -> Option<(&str, &str)> {
    let path_start = match url.find("://") {
        Some(scheme) => url[scheme + 3..].find('/').map(|i| scheme + 3 + i),
        None => url.find('/'),
    };
    let path = match path_start {
        None => "/",
        Some(start) => {
            let tail = &url[start..];
            match tail.find(['?', '#']) {
                Some(end) => &tail[..end],
                None => tail,
            }
        }
    };
    let a_pos = path.find("/a/")?;
    let tok_tail = &path[a_pos + 3..];
    let token = match tok_tail.find('/') {
        Some(end) => &tok_tail[..end],
        None => tok_tail,
    };
    if token.is_empty() {
        None
    } else {
        Some((path, token))
    }
}

/// Signs an addon request with the provided secret bytes: `"<ts>|<hex_hmac>"`.
pub fn sign_addon_request_with_secret(
    secret: &[u8],
    url: &str,
    method: &str,
    unix_timestamp_secs: i64,
) -> Option<String> {
    if secret.is_empty() {
        return None;
    }
    let (path, token) = parse_addon_url(url)?;
    let verb = if method.is_empty() {
        "GET".to_owned()
    } else {
        method.to_ascii_uppercase()
    };
    let ts = unix_timestamp_secs.to_string();
    let message = format!("{ts}\n{verb}\n{path}\n{token}");
    let sig = hmac_sha256(secret, message.as_bytes());
    Some(format!("{ts}|{}", hex_encode_lower(&sig)))
}

pub fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn is_being_debugged() -> bool {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return false;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("TracerPid:") {
            return rest.trim().parse::<i32>().unwrap_or(0) != 0;
        }
    }
    false
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
pub fn is_being_debugged() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_match_rfc_vectors() {
        assert_eq!(
            hex_encode_lower(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 test case 2.
        assert_eq!(
            hex_encode_lower(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn round_trips_fragmented_secret_and_signs_addon_url() {
        let cert_hash = sha256(b"LASTWAVE_DEV_FALLBACK_KEY");
        let salt = [0x11u8; 16];
        let plain = b"test-addon-secret-value";
        let mut ks = [0u8; 128];
        derive_keystream(&cert_hash, &salt, &mut ks[..plain.len()]);
        let cipher: Vec<u8> = plain
            .iter()
            .zip(ks.iter())
            .map(|(p, k)| p ^ k)
            .collect();
        let frag0: Vec<u8> = cipher[..10].iter().map(|b| b ^ 0x3A).collect();
        let frag1: Vec<u8> = cipher[10..].iter().map(|b| b ^ 0xC5).collect();

        let mut recovered = [0u8; 128];
        let len = reconstruct_client_secret(
            &cert_hash,
            &salt,
            plain.len(),
            &[
                SecretFragment {
                    data: &frag0,
                    mask: 0x3A,
                },
                SecretFragment {
                    data: &frag1,
                    mask: 0xC5,
                },
            ],
            &mut recovered,
        );
        assert_eq!(len, plain.len());
        assert_eq!(&recovered[..len], plain);

        let signed = sign_addon_request_with_secret(
            &recovered[..len],
            "https://example.com/a/tok123/stream?q=1#frag",
            "post",
            1_700_000_000,
        )
        .unwrap();
        let expected_sig = hmac_sha256(plain, b"1700000000\nPOST\n/a/tok123/stream\ntok123");
        assert_eq!(
            signed,
            format!("1700000000|{}", hex_encode_lower(&expected_sig))
        );
        assert!(parse_addon_url("https://example.com/no-addon").is_none());
        assert!(is_allowed_package("com.lastwave.app"));
        assert!(is_allowed_package("com.tencent.qqmusic"));
        assert!(!is_allowed_package("com.example.clone"));
        assert!(constant_time_eq(b"abcd", b"abcd"));
        assert!(!constant_time_eq(b"abcd", b"abce"));
    }
}
