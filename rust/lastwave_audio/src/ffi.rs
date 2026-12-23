// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! C ABI exports for `lastwave_audio`, matching `rust/include/lastwave_rust.h`.

use std::slice;

use crate::dsd::DsdDecimator;
use crate::dsp::{DspProcessor, CLARITY_TRIM_COUNT, EQUALIZER_BAND_COUNT};
use crate::parametric_eq::{self, ParametricEq};
use crate::pcm::{self, PcmFormat};
use crate::ring_buffer::LockFreeRingBuffer;
use crate::secrets::{self, SecretFragment};

// ── LockFreeRingBuffer<f32> ──────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn lw_ring_f32_create(capacity: usize) -> *mut LockFreeRingBuffer<f32> {
    Box::into_raw(Box::new(LockFreeRingBuffer::new(capacity)))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_destroy(handle: *mut LockFreeRingBuffer<f32>) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_capacity(handle: *const LockFreeRingBuffer<f32>) -> usize {
    handle.as_ref().map_or(0, LockFreeRingBuffer::capacity)
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_available_read(
    handle: *const LockFreeRingBuffer<f32>,
) -> usize {
    handle
        .as_ref()
        .map_or(0, LockFreeRingBuffer::available_to_read)
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_available_write(
    handle: *const LockFreeRingBuffer<f32>,
) -> usize {
    handle
        .as_ref()
        .map_or(0, LockFreeRingBuffer::available_to_write)
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_write(
    handle: *const LockFreeRingBuffer<f32>,
    src: *const f32,
    count: usize,
) -> usize {
    let (Some(ring), false) = (handle.as_ref(), src.is_null() || count == 0) else {
        return 0;
    };
    ring.write_spsc(slice::from_raw_parts(src, count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_read(
    handle: *const LockFreeRingBuffer<f32>,
    dst: *mut f32,
    count: usize,
) -> usize {
    let (Some(ring), false) = (handle.as_ref(), dst.is_null() || count == 0) else {
        return 0;
    };
    ring.read_spsc(slice::from_raw_parts_mut(dst, count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_peek(
    handle: *const LockFreeRingBuffer<f32>,
    dst: *mut f32,
    count: usize,
) -> usize {
    let (Some(ring), false) = (handle.as_ref(), dst.is_null() || count == 0) else {
        return 0;
    };
    ring.peek_spsc(slice::from_raw_parts_mut(dst, count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_discard(
    handle: *const LockFreeRingBuffer<f32>,
    count: usize,
) -> usize {
    handle.as_ref().map_or(0, |r| r.discard_spsc(count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_f32_clear(handle: *const LockFreeRingBuffer<f32>) {
    if let Some(ring) = handle.as_ref() {
        ring.clear_spsc();
    }
}

// ── LockFreeRingBuffer<u8> (used by DirectOutputStream) ──────────────────────

#[no_mangle]
pub extern "C" fn lw_ring_u8_create(capacity: usize) -> *mut LockFreeRingBuffer<u8> {
    Box::into_raw(Box::new(LockFreeRingBuffer::new(capacity)))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_u8_destroy(handle: *mut LockFreeRingBuffer<u8>) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_u8_available_read(handle: *const LockFreeRingBuffer<u8>) -> usize {
    handle
        .as_ref()
        .map_or(0, LockFreeRingBuffer::available_to_read)
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_u8_write(
    handle: *const LockFreeRingBuffer<u8>,
    src: *const u8,
    count: usize,
) -> usize {
    let (Some(ring), false) = (handle.as_ref(), src.is_null() || count == 0) else {
        return 0;
    };
    ring.write_spsc(slice::from_raw_parts(src, count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_u8_read(
    handle: *const LockFreeRingBuffer<u8>,
    dst: *mut u8,
    count: usize,
) -> usize {
    let (Some(ring), false) = (handle.as_ref(), dst.is_null() || count == 0) else {
        return 0;
    };
    ring.read_spsc(slice::from_raw_parts_mut(dst, count))
}

#[no_mangle]
pub unsafe extern "C" fn lw_ring_u8_clear(handle: *const LockFreeRingBuffer<u8>) {
    if let Some(ring) = handle.as_ref() {
        ring.clear_spsc();
    }
}

// ── PcmConverter ─────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn lw_pcm_bytes_per_sample(format: i32) -> usize {
    PcmFormat::from_i32(format).map_or(0, PcmFormat::bytes_per_sample)
}

#[no_mangle]
pub unsafe extern "C" fn lw_pcm_to_float(
    input: *const u8,
    sample_count: usize,
    format: i32,
    output: *mut f32,
) -> bool {
    let Some(fmt) = PcmFormat::from_i32(format) else {
        return false;
    };
    if input.is_null() || output.is_null() {
        return false;
    }
    if sample_count == 0 {
        return true;
    }
    let Some(in_bytes) = sample_count.checked_mul(fmt.bytes_per_sample()) else {
        return false;
    };
    if fmt == PcmFormat::Float32 && input == output as *const u8 {
        pcm::sanitize_float_in_place(slice::from_raw_parts_mut(output, sample_count));
        return true;
    }
    pcm::to_float(
        slice::from_raw_parts(input, in_bytes),
        fmt,
        slice::from_raw_parts_mut(output, sample_count),
    )
}

// ── ParametricEq ─────────────────────────────────────────────────────────────

#[no_mangle]
pub unsafe extern "C" fn lw_peq_publish(
    enabled: bool,
    preamp_db: f32,
    types: *const i32,
    frequencies_hz: *const f32,
    gains_db: *const f32,
    qs: *const f32,
    filter_enabled: *const u8,
    count: usize,
) {
    if count == 0 || types.is_null() || frequencies_hz.is_null() || gains_db.is_null() || qs.is_null()
    {
        parametric_eq::publish_arrays(false, 0.0, &[], &[], &[], &[], None);
        return;
    }
    let on = if filter_enabled.is_null() {
        None
    } else {
        Some(slice::from_raw_parts(filter_enabled, count))
    };
    parametric_eq::publish_arrays(
        enabled,
        preamp_db,
        slice::from_raw_parts(types, count),
        slice::from_raw_parts(frequencies_hz, count),
        slice::from_raw_parts(gains_db, count),
        slice::from_raw_parts(qs, count),
        on,
    );
}

#[no_mangle]
pub extern "C" fn lw_peq_is_engaged() -> bool {
    parametric_eq::is_engaged()
}

#[no_mangle]
pub extern "C" fn lw_peq_response_db(sample_rate: f64, frequency_hz: f64) -> f64 {
    parametric_eq::response_db(sample_rate, frequency_hz)
}

#[no_mangle]
pub extern "C" fn lw_peq_create() -> *mut ParametricEq {
    Box::into_raw(Box::new(ParametricEq::new()))
}

#[no_mangle]
pub unsafe extern "C" fn lw_peq_destroy(handle: *mut ParametricEq) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_peq_configure(
    handle: *mut ParametricEq,
    sample_rate: f64,
    channels: i32,
) {
    if let Some(eq) = handle.as_mut() {
        eq.configure(sample_rate, channels);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_peq_reset(handle: *mut ParametricEq) {
    if let Some(eq) = handle.as_mut() {
        eq.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_peq_process_float(
    handle: *mut ParametricEq,
    samples: *mut f32,
    frame_count: i32,
    channel_count: i32,
) -> bool {
    let Some(eq) = handle.as_mut() else {
        return false;
    };
    if samples.is_null() || frame_count <= 0 || channel_count <= 0 {
        return false;
    }
    let Some(total) = (frame_count as usize).checked_mul(channel_count as usize) else {
        return false;
    };
    eq.process(
        slice::from_raw_parts_mut(samples, total),
        frame_count,
        channel_count,
    )
}

#[no_mangle]
pub unsafe extern "C" fn lw_peq_process_pcm(
    handle: *mut ParametricEq,
    data: *mut u8,
    byte_count: usize,
    encoding: i32,
) -> bool {
    let Some(eq) = handle.as_mut() else {
        return false;
    };
    if data.is_null() || byte_count == 0 {
        return false;
    }
    eq.process_pcm(slice::from_raw_parts_mut(data, byte_count), encoding)
}

// ── DsdDecimator ─────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn lw_dsd_create(
    channel_count: i32,
    decimation_factor: i32,
    lsb_first: bool,
) -> *mut DsdDecimator {
    Box::into_raw(Box::new(DsdDecimator::new(
        channel_count,
        decimation_factor,
        lsb_first,
    )))
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_destroy(handle: *mut DsdDecimator) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_reset(handle: *mut DsdDecimator) {
    if let Some(dec) = handle.as_mut() {
        dec.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_channel_count(handle: *const DsdDecimator) -> i32 {
    handle.as_ref().map_or(0, DsdDecimator::channel_count)
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_max_output_frames(
    handle: *const DsdDecimator,
    input_byte_frames: usize,
) -> usize {
    handle
        .as_ref()
        .map_or(0, |d| d.max_output_frames(input_byte_frames))
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_process_interleaved(
    handle: *mut DsdDecimator,
    input: *const u8,
    frame_bytes: usize,
    out_pcm: *mut f32,
    out_float_capacity: usize,
) -> usize {
    let Some(dec) = handle.as_mut() else {
        return 0;
    };
    if input.is_null() || out_pcm.is_null() || frame_bytes == 0 {
        return 0;
    }
    let channels = dec.channel_count() as usize;
    let Some(in_len) = frame_bytes.checked_mul(channels) else {
        return 0;
    };
    dec.process_interleaved(
        slice::from_raw_parts(input, in_len),
        frame_bytes,
        slice::from_raw_parts_mut(out_pcm, out_float_capacity),
    )
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsd_process_planar(
    handle: *mut DsdDecimator,
    planes: *const *const u8,
    block_bytes: usize,
    out_pcm: *mut f32,
    out_float_capacity: usize,
) -> usize {
    let Some(dec) = handle.as_mut() else {
        return 0;
    };
    if planes.is_null() || out_pcm.is_null() || block_bytes == 0 {
        return 0;
    }
    let channels = dec.channel_count() as usize;
    let raw_planes = slice::from_raw_parts(planes, channels);
    let mut slices: Vec<Option<&[u8]>> = Vec::with_capacity(channels);
    for &p in raw_planes {
        slices.push(if p.is_null() {
            None
        } else {
            Some(slice::from_raw_parts(p, block_bytes))
        });
    }
    dec.process_planar(
        &slices,
        block_bytes,
        slice::from_raw_parts_mut(out_pcm, out_float_capacity),
    )
}

// ── DspProcessor ─────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn lw_dsp_create() -> *mut DspProcessor {
    Box::into_raw(Box::new(DspProcessor::new()))
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_destroy(handle: *mut DspProcessor) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_configure(handle: *mut DspProcessor, sample_rate: f64) {
    if let Some(dsp) = handle.as_mut() {
        dsp.configure(sample_rate);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_reset(handle: *mut DspProcessor) {
    if let Some(dsp) = handle.as_mut() {
        dsp.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_set_studio_master_clarity(
    handle: *const DspProcessor,
    enabled: bool,
) {
    if let Some(dsp) = handle.as_ref() {
        dsp.set_studio_master_clarity(enabled);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_set_bit_perfect(handle: *const DspProcessor, enabled: bool) {
    if let Some(dsp) = handle.as_ref() {
        dsp.set_bit_perfect(enabled);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_is_bit_perfect(handle: *const DspProcessor) -> bool {
    handle.as_ref().is_some_and(DspProcessor::is_bit_perfect_enabled)
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_set_peak_protection(handle: *const DspProcessor, enabled: bool) {
    if let Some(dsp) = handle.as_ref() {
        dsp.set_peak_protection_enabled(enabled);
    }
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_set_equalizer(
    handle: *const DspProcessor,
    enabled: bool,
    gains_db: *const f32,
    gain_count: usize,
) {
    if let Some(dsp) = handle.as_ref() {
        let gains = if !gains_db.is_null() && gain_count == EQUALIZER_BAND_COUNT {
            Some(slice::from_raw_parts(gains_db, gain_count))
        } else {
            None
        };
        dsp.set_equalizer(enabled, gains);
    }
}

#[no_mangle]
pub extern "C" fn lw_dsp_broadcast_clarity_wet(wet: f32) {
    DspProcessor::broadcast_clarity_wet(wet);
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_broadcast_clarity_trims(trims_db: *const f32, trim_count: usize) {
    if !trims_db.is_null() && trim_count == CLARITY_TRIM_COUNT {
        DspProcessor::broadcast_clarity_trims(slice::from_raw_parts(trims_db, trim_count));
    }
}

#[no_mangle]
pub extern "C" fn lw_dsp_broadcast_clarity_preset(preset: i32) {
    DspProcessor::broadcast_clarity_preset(preset);
}

#[no_mangle]
pub extern "C" fn lw_dsp_broadcast_clarity_atmos_bypass(bypass: bool) {
    DspProcessor::broadcast_clarity_atmos_bypass(bypass);
}

#[no_mangle]
pub unsafe extern "C" fn lw_dsp_process(
    handle: *mut DspProcessor,
    samples: *mut f32,
    frame_count: i32,
    channel_count: i32,
) {
    let Some(dsp) = handle.as_mut() else {
        return;
    };
    if samples.is_null() || frame_count <= 0 || channel_count <= 0 {
        return;
    }
    let Some(total) = (frame_count as usize).checked_mul(channel_count as usize) else {
        return;
    };
    dsp.process(
        slice::from_raw_parts_mut(samples, total),
        frame_count,
        channel_count,
    );
}

// ── Secrets / Crypto ─────────────────────────────────────────────────────────

#[repr(C)]
pub struct LwSecretFragment {
    pub data: *const u8,
    pub len: u8,
    pub mask: u8,
}

#[no_mangle]
pub unsafe extern "C" fn lw_sha256(data: *const u8, len: usize, out_32: *mut u8) -> bool {
    if out_32.is_null() || (data.is_null() && len > 0) {
        return false;
    }
    let input = if len == 0 {
        &[]
    } else {
        slice::from_raw_parts(data, len)
    };
    let digest = secrets::sha256(input);
    slice::from_raw_parts_mut(out_32, 32).copy_from_slice(&digest);
    true
}

#[no_mangle]
pub unsafe extern "C" fn lw_hmac_sha256(
    key: *const u8,
    key_len: usize,
    msg: *const u8,
    msg_len: usize,
    out_32: *mut u8,
) -> bool {
    if out_32.is_null() || (key.is_null() && key_len > 0) || (msg.is_null() && msg_len > 0) {
        return false;
    }
    let k = if key_len == 0 {
        &[]
    } else {
        slice::from_raw_parts(key, key_len)
    };
    let m = if msg_len == 0 {
        &[]
    } else {
        slice::from_raw_parts(msg, msg_len)
    };
    let mac = secrets::hmac_sha256(k, m);
    slice::from_raw_parts_mut(out_32, 32).copy_from_slice(&mac);
    true
}

#[no_mangle]
pub unsafe extern "C" fn lw_secrets_reconstruct(
    cert_hash_32: *const u8,
    salt_16: *const u8,
    total_len: usize,
    fragments: *const LwSecretFragment,
    fragment_count: usize,
    out_secret_128: *mut u8,
) -> usize {
    if cert_hash_32.is_null()
        || salt_16.is_null()
        || fragments.is_null()
        || out_secret_128.is_null()
        || fragment_count == 0
    {
        return 0;
    }
    let cert: &[u8; 32] = slice::from_raw_parts(cert_hash_32, 32)
        .try_into()
        .expect("len 32");
    let salt: &[u8; 16] = slice::from_raw_parts(salt_16, 16)
        .try_into()
        .expect("len 16");
    let raw_frags = slice::from_raw_parts(fragments, fragment_count);
    let mut borrowed = Vec::with_capacity(fragment_count);
    for f in raw_frags {
        if f.data.is_null() && f.len > 0 {
            return 0;
        }
        let data = if f.len == 0 {
            &[]
        } else {
            slice::from_raw_parts(f.data, f.len as usize)
        };
        borrowed.push(SecretFragment { data, mask: f.mask });
    }
    let mut buf = [0u8; 128];
    let written = secrets::reconstruct_client_secret(cert, salt, total_len, &borrowed, &mut buf);
    if written > 0 {
        slice::from_raw_parts_mut(out_secret_128, written).copy_from_slice(&buf[..written]);
    }
    secrets::zeroize(&mut buf);
    written
}

#[no_mangle]
pub unsafe extern "C" fn lw_zeroize(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        secrets::zeroize(slice::from_raw_parts_mut(ptr, len));
    }
}

// ── DspMath ──────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn lw_amplitude_to_dbfs(linear: f32) -> f32 {
    crate::dsp_math::amplitude_to_dbfs(linear)
}

#[no_mangle]
pub extern "C" fn lw_db_to_gain(gain_db: f64) -> f64 {
    crate::dsp_math::db_to_gain(gain_db)
}

#[no_mangle]
pub extern "C" fn lw_gain_to_db(gain: f64) -> f64 {
    crate::dsp_math::gain_to_db(gain)
}
