// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

pub mod pcm_pad;
pub mod usbdevfs;

use std::slice;

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pad_i16_to_i24(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pad_i16_to_i24(
        slice::from_raw_parts(src, num_samples * 2),
        slice::from_raw_parts_mut(dst, num_samples * 3),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pad_i16_to_i32(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pad_i16_to_i32(
        slice::from_raw_parts(src, num_samples * 2),
        slice::from_raw_parts_mut(dst, num_samples * 4),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pad_i24_to_i32(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pad_i24_to_i32(
        slice::from_raw_parts(src, num_samples * 3),
        slice::from_raw_parts_mut(dst, num_samples * 4),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_shift_i32_from_24(
    src: *const u8,
    dst: *mut u8,
    num_samples: usize,
) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::shift_i32_from_24(
        slice::from_raw_parts(src, num_samples * 4),
        slice::from_raw_parts_mut(dst, num_samples * 4),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pack_i32_to_i24(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pack_i32_to_i24(
        slice::from_raw_parts(src, num_samples * 4),
        slice::from_raw_parts_mut(dst, num_samples * 3),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pack_i24_to_i16(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pack_i24_to_i16(
        slice::from_raw_parts(src, num_samples * 3),
        slice::from_raw_parts_mut(dst, num_samples * 2),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_pack_i32_to_i16(src: *const u8, dst: *mut u8, num_samples: usize) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::pack_i32_to_i16(
        slice::from_raw_parts(src, num_samples * 4),
        slice::from_raw_parts_mut(dst, num_samples * 2),
        num_samples,
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_convert_f32_to_i16(
    src: *const f32,
    dst: *mut u8,
    num_samples: usize,
) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::convert_f32_to_i16(
        slice::from_raw_parts(src, num_samples),
        slice::from_raw_parts_mut(dst, num_samples * 2),
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_convert_f32_to_i24(
    src: *const f32,
    dst: *mut u8,
    num_samples: usize,
) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::convert_f32_to_i24(
        slice::from_raw_parts(src, num_samples),
        slice::from_raw_parts_mut(dst, num_samples * 3),
    );
}

#[no_mangle]
pub unsafe extern "C" fn lw_usb_convert_f32_to_i32(
    src: *const f32,
    dst: *mut u8,
    num_samples: usize,
) {
    if src.is_null() || dst.is_null() || num_samples == 0 {
        return;
    }
    pcm_pad::convert_f32_to_i32(
        slice::from_raw_parts(src, num_samples),
        slice::from_raw_parts_mut(dst, num_samples * 4),
    );
}

#[cfg(any(target_os = "android", target_os = "linux"))]
mod linux_ffi {
    use std::slice;

    use crate::usbdevfs::{self, UsbAudioContext};

    #[no_mangle]
    pub extern "C" fn lw_usb_create(
        fd: i32,
        interface_id: i32,
        endpoint_out: i32,
        endpoint_feedback: i32,
        sample_rate: i32,
        channel_count: i32,
        bit_depth: i32,
        max_packet_size: i32,
        data_interval: i32,
        feedback_packet_size: i32,
        feedback_interval: i32,
        continuous_feedback: bool,
        buffer_ms: i32,
    ) -> *mut UsbAudioContext {
        match UsbAudioContext::create(
            fd,
            interface_id,
            endpoint_out,
            endpoint_feedback,
            sample_rate,
            channel_count,
            bit_depth,
            max_packet_size,
            data_interval,
            feedback_packet_size,
            feedback_interval,
            continuous_feedback,
            buffer_ms,
        ) {
            Some(ctx) => Box::into_raw(Box::new(ctx)),
            None => std::ptr::null_mut(),
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_destroy(handle: *mut UsbAudioContext) {
        if !handle.is_null() {
            drop(Box::from_raw(handle));
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_set_buffer_duration(
        handle: *mut UsbAudioContext,
        buffer_ms: i32,
    ) {
        if let Some(ctx) = handle.as_mut() {
            ctx.set_buffer_duration(buffer_ms);
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_set_alt_setting(
        handle: *const UsbAudioContext,
        alt_setting: i32,
    ) -> bool {
        handle.as_ref().is_some_and(|c| c.set_alt_setting(alt_setting))
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_set_sample_rate(
        handle: *mut UsbAudioContext,
        rate: i32,
    ) -> bool {
        handle.as_mut().is_some_and(|c| c.set_sample_rate(rate))
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_start(handle: *mut UsbAudioContext) -> bool {
        handle.as_mut().is_some_and(UsbAudioContext::start)
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_stop(handle: *const UsbAudioContext) {
        if let Some(ctx) = handle.as_ref() {
            ctx.stop();
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_flush(handle: *mut UsbAudioContext) {
        if let Some(ctx) = handle.as_mut() {
            ctx.flush();
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_pump(handle: *mut UsbAudioContext) {
        if let Some(ctx) = handle.as_mut() {
            ctx.pump();
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_drain_urbs(handle: *mut UsbAudioContext) -> bool {
        handle.as_mut().is_none_or(UsbAudioContext::drain_urbs)
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_is_running(handle: *const UsbAudioContext) -> bool {
        handle.as_ref().is_some_and(UsbAudioContext::is_running)
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_frames_written(handle: *const UsbAudioContext) -> i64 {
        handle.as_ref().map_or(0, UsbAudioContext::frames_written)
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_write_f32(
        handle: *mut UsbAudioContext,
        samples: *const f32,
        num_samples: usize,
    ) {
        let Some(ctx) = handle.as_mut() else {
            return;
        };
        if samples.is_null() || num_samples == 0 {
            return;
        }
        ctx.write_f32(slice::from_raw_parts(samples, num_samples));
    }

    #[no_mangle]
    pub unsafe extern "C" fn lw_usb_write_raw(
        handle: *mut UsbAudioContext,
        bytes: *const u8,
        byte_len: usize,
        input_bit_depth: i32,
    ) {
        let Some(ctx) = handle.as_mut() else {
            return;
        };
        if bytes.is_null() || byte_len == 0 {
            return;
        }
        ctx.write_raw(slice::from_raw_parts(bytes, byte_len), input_bit_depth);
    }

    #[no_mangle]
    pub extern "C" fn lw_usb_speed(fd: i32) -> i32 {
        usbdevfs::usb_speed(fd)
    }

    #[no_mangle]
    pub extern "C" fn lw_usb_attach_kernel_driver(fd: i32, interface_num: i32) -> i32 {
        usbdevfs::usb_attach_kernel_driver(fd, interface_num)
    }

    #[no_mangle]
    pub extern "C" fn lw_usb_reset(fd: i32) -> i32 {
        usbdevfs::usb_reset(fd)
    }
}
