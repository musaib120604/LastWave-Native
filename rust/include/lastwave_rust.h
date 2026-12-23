/*
 * Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * C ABI declarations for the Rust static libraries under `rust/`.
 */

#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LwRingF32 LwRingF32;
typedef struct LwRingU8 LwRingU8;
typedef struct LwParametricEq LwParametricEq;
typedef struct LwDsdDecimator LwDsdDecimator;
typedef struct LwDspProcessor LwDspProcessor;
typedef struct LwUsbAudioContext LwUsbAudioContext;

typedef struct LwSecretFragment {
    const uint8_t* data;
    uint8_t len;
    uint8_t mask;
} LwSecretFragment;

/* ── LockFreeRingBuffer<float> ─────────────────────────────────────────── */
LwRingF32* lw_ring_f32_create(size_t capacity);
void lw_ring_f32_destroy(LwRingF32* handle);
size_t lw_ring_f32_capacity(const LwRingF32* handle);
size_t lw_ring_f32_available_read(const LwRingF32* handle);
size_t lw_ring_f32_available_write(const LwRingF32* handle);
size_t lw_ring_f32_write(const LwRingF32* handle, const float* src, size_t count);
size_t lw_ring_f32_read(const LwRingF32* handle, float* dst, size_t count);
size_t lw_ring_f32_peek(const LwRingF32* handle, float* dst, size_t count);
size_t lw_ring_f32_discard(const LwRingF32* handle, size_t count);
void lw_ring_f32_clear(const LwRingF32* handle);

/* ── LockFreeRingBuffer<uint8_t> ───────────────────────────────────────── */
LwRingU8* lw_ring_u8_create(size_t capacity);
void lw_ring_u8_destroy(LwRingU8* handle);
size_t lw_ring_u8_available_read(const LwRingU8* handle);
size_t lw_ring_u8_write(const LwRingU8* handle, const uint8_t* src, size_t count);
size_t lw_ring_u8_read(const LwRingU8* handle, uint8_t* dst, size_t count);
void lw_ring_u8_clear(const LwRingU8* handle);

/* ── PcmConverter ──────────────────────────────────────────────────────── */
size_t lw_pcm_bytes_per_sample(int32_t format);
bool lw_pcm_to_float(const uint8_t* input, size_t sample_count, int32_t format, float* output);

/* ── ParametricEq ──────────────────────────────────────────────────────── */
void lw_peq_publish(
    bool enabled,
    float preamp_db,
    const int32_t* types,
    const float* frequencies_hz,
    const float* gains_db,
    const float* qs,
    const uint8_t* filter_enabled,
    size_t count);
bool lw_peq_is_engaged(void);
double lw_peq_response_db(double sample_rate, double frequency_hz);
LwParametricEq* lw_peq_create(void);
void lw_peq_destroy(LwParametricEq* handle);
void lw_peq_configure(LwParametricEq* handle, double sample_rate, int32_t channels);
void lw_peq_reset(LwParametricEq* handle);
bool lw_peq_process_float(LwParametricEq* handle, float* samples, int32_t frame_count, int32_t channel_count);
bool lw_peq_process_pcm(LwParametricEq* handle, uint8_t* data, size_t byte_count, int32_t encoding);

/* ── DsdDecimator ──────────────────────────────────────────────────────── */
LwDsdDecimator* lw_dsd_create(int32_t channel_count, int32_t decimation_factor, bool lsb_first);
void lw_dsd_destroy(LwDsdDecimator* handle);
void lw_dsd_reset(LwDsdDecimator* handle);
int32_t lw_dsd_channel_count(const LwDsdDecimator* handle);
size_t lw_dsd_max_output_frames(const LwDsdDecimator* handle, size_t input_byte_frames);
size_t lw_dsd_process_interleaved(
    LwDsdDecimator* handle,
    const uint8_t* input,
    size_t frame_bytes,
    float* out_pcm,
    size_t out_float_capacity);
size_t lw_dsd_process_planar(
    LwDsdDecimator* handle,
    const uint8_t* const* planes,
    size_t block_bytes,
    float* out_pcm,
    size_t out_float_capacity);

/* ── DspProcessor ──────────────────────────────────────────────────────── */
LwDspProcessor* lw_dsp_create(void);
void lw_dsp_destroy(LwDspProcessor* handle);
void lw_dsp_configure(LwDspProcessor* handle, double sample_rate);
void lw_dsp_reset(LwDspProcessor* handle);
void lw_dsp_set_studio_master_clarity(const LwDspProcessor* handle, bool enabled);
void lw_dsp_set_bit_perfect(const LwDspProcessor* handle, bool enabled);
bool lw_dsp_is_bit_perfect(const LwDspProcessor* handle);
void lw_dsp_set_peak_protection(const LwDspProcessor* handle, bool enabled);
void lw_dsp_set_equalizer(const LwDspProcessor* handle, bool enabled, const float* gains_db, size_t gain_count);
void lw_dsp_broadcast_clarity_wet(float wet);
void lw_dsp_broadcast_clarity_trims(const float* trims_db, size_t trim_count);
void lw_dsp_broadcast_clarity_preset(int32_t preset);
void lw_dsp_broadcast_clarity_atmos_bypass(bool bypass);
void lw_dsp_process(LwDspProcessor* handle, float* samples, int32_t frame_count, int32_t channel_count);

/* ── Secrets / Crypto ──────────────────────────────────────────────────── */
bool lw_sha256(const uint8_t* data, size_t len, uint8_t out_32[32]);
bool lw_hmac_sha256(const uint8_t* key, size_t key_len, const uint8_t* msg, size_t msg_len, uint8_t out_32[32]);
size_t lw_secrets_reconstruct(
    const uint8_t cert_hash_32[32],
    const uint8_t salt_16[16],
    size_t total_len,
    const LwSecretFragment* fragments,
    size_t fragment_count,
    uint8_t out_secret_128[128]);
void lw_zeroize(uint8_t* ptr, size_t len);

/* ── decent_usb_audio PCM padding & packing ────────────────────────────── */
void lw_usb_pad_i16_to_i24(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_pad_i16_to_i32(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_pad_i24_to_i32(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_shift_i32_from_24(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_pack_i32_to_i24(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_pack_i24_to_i16(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_pack_i32_to_i16(const uint8_t* src, uint8_t* dst, size_t num_samples);
void lw_usb_convert_f32_to_i16(const float* src, uint8_t* dst, size_t num_samples);
void lw_usb_convert_f32_to_i24(const float* src, uint8_t* dst, size_t num_samples);
void lw_usb_convert_f32_to_i32(const float* src, uint8_t* dst, size_t num_samples);

#if defined(__ANDROID__) || defined(__linux__)
/* ── decent_usb_audio usbdevfs driver ──────────────────────────────────── */
LwUsbAudioContext* lw_usb_create(
    int32_t fd,
    int32_t interface_id,
    int32_t endpoint_out,
    int32_t endpoint_feedback,
    int32_t sample_rate,
    int32_t channel_count,
    int32_t bit_depth,
    int32_t max_packet_size,
    int32_t data_interval,
    int32_t feedback_packet_size,
    int32_t feedback_interval,
    bool continuous_feedback,
    int32_t buffer_ms);
void lw_usb_destroy(LwUsbAudioContext* handle);
void lw_usb_set_buffer_duration(LwUsbAudioContext* handle, int32_t buffer_ms);
bool lw_usb_set_alt_setting(const LwUsbAudioContext* handle, int32_t alt_setting);
bool lw_usb_set_sample_rate(LwUsbAudioContext* handle, int32_t rate);
bool lw_usb_start(LwUsbAudioContext* handle);
void lw_usb_stop(const LwUsbAudioContext* handle);
void lw_usb_flush(LwUsbAudioContext* handle);
void lw_usb_pump(LwUsbAudioContext* handle);
bool lw_usb_drain_urbs(LwUsbAudioContext* handle);
bool lw_usb_is_running(const LwUsbAudioContext* handle);
int64_t lw_usb_frames_written(const LwUsbAudioContext* handle);
void lw_usb_write_f32(LwUsbAudioContext* handle, const float* samples, size_t num_samples);
void lw_usb_write_raw(LwUsbAudioContext* handle, const uint8_t* bytes, size_t byte_len, int32_t input_bit_depth);
int32_t lw_usb_speed(int32_t fd);
int32_t lw_usb_attach_kernel_driver(int32_t fd, int32_t interface_num);
int32_t lw_usb_reset(int32_t fd);
#endif

/* ── DspMath ───────────────────────────────────────────────────────────── */
float lw_amplitude_to_dbfs(float linear);
double lw_db_to_gain(double gain_db);
double lw_gain_to_db(double gain);

/* ── lastwave_media ────────────────────────────────────────────────────── */
bool lw_media_mp4_is_encrypted(const char* path);
bool lw_media_mp4_flac_remux(const char* input_path, const char* output_path);
int32_t lw_media_opus_packet_samples(const uint8_t* packet, size_t len);
uint32_t lw_media_ogg_crc(const uint8_t* data, size_t len);
char* lw_media_format_tombstone(const uint8_t* bytes, size_t len);
void lw_media_free_string(char* ptr);

/* ── lastwave_core ─────────────────────────────────────────────────────── */
bool lw_core_is_newer_version(const char* remote, const char* local);
bool lw_core_digest_matches_file(const char* path, const char* digest);
char* lw_core_scrub_privacy(const char* input);
bool lw_core_is_stat(const char* raw);
char* lw_core_canonical_release_type(const char* raw);
char* lw_core_primary_artist(const char* raw);
char* lw_core_normalized_discovery_key(const char* title, const char* artist);
char* lw_core_generate_playlist_name(uint64_t seed);
void lw_core_free_string(char* ptr);

#ifdef __cplusplus
}
#endif
