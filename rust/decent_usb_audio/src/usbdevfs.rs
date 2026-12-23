// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Linux / Android `usbdevfs` isochronous URB ring driver.
//!
//! Direct Rust port of `audio/decent-usb-audio-driver/src/main/jni/usb-audio-output.cpp`.
//! Uses zero external crates; links only against Android's standard libc symbols.

use std::ffi::c_void;
#[cfg(any(target_os = "android", target_os = "linux"))]
use std::ptr;
#[cfg(any(target_os = "android", target_os = "linux"))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(target_os = "android", target_os = "linux"))]
use crate::pcm_pad::{
    buffer_urb_count, calibrate_fpmf, compute_slot_bytes, convert_f32_to_i16, convert_f32_to_i24,
    convert_f32_to_i32, convert_raw_bit_depth, is_supported_usb_speed, packet_period_microframes,
    plan_urb_packets, UrbPlanResult, MAX_BUFFER_MS, USB_AUDIO_PACKETS_PER_URB,
    USB_AUDIO_URB_BUFFER_SIZE,
};

// Linux usbdevfs ioctl encoding (_IOC(dir, 'U', nr, size)).
const IOC_NRBITS: usize = 8;
const IOC_TYPEBITS: usize = 8;
const IOC_SIZEBITS: usize = 14;
const IOC_TYPESHIFT: usize = IOC_NRBITS;
const IOC_SIZESHIFT: usize = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: usize = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_NONE: usize = 0;
const IOC_WRITE: usize = 1;
const IOC_READ: usize = 2;

const fn ioc(dir: usize, ty: u8, nr: u8, size: usize) -> usize {
    (dir << IOC_DIRSHIFT) | ((ty as usize) << IOC_TYPESHIFT) | (nr as usize) | (size << IOC_SIZESHIFT)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct UsbdevfsIsoPacketDesc {
    pub length: u32,
    pub actual_length: u32,
    pub status: u32,
}

#[repr(C)]
pub struct UsbdevfsUrb {
    pub typ: u8,
    pub endpoint: u8,
    pub status: i32,
    pub flags: u32,
    pub buffer: *mut c_void,
    pub buffer_length: i32,
    pub actual_length: i32,
    pub start_frame: i32,
    pub number_of_packets: i32,
    pub error_count: i32,
    pub signr: u32,
    pub usercontext: *mut c_void,
}

#[repr(C)]
pub struct UsbdevfsSetInterface {
    pub interface: u32,
    pub altsetting: u32,
}

#[repr(C)]
pub struct UsbdevfsIoctl {
    pub ifno: i32,
    pub ioctl_code: i32,
    pub data: *mut c_void,
}

pub const USBDEVFS_URB_TYPE_ISO: u8 = 0;
pub const USBDEVFS_URB_ISO_ASAP: u32 = 0x02;

pub const USBDEVFS_SETINTERFACE: usize =
    ioc(IOC_READ, b'U', 4, std::mem::size_of::<UsbdevfsSetInterface>());
pub const USBDEVFS_SUBMITURB: usize =
    ioc(IOC_READ, b'U', 10, std::mem::size_of::<UsbdevfsUrb>());
pub const USBDEVFS_DISCARDURB: usize = ioc(IOC_NONE, b'U', 11, 0);
pub const USBDEVFS_REAPURBNDELAY: usize =
    ioc(IOC_WRITE, b'U', 13, std::mem::size_of::<*mut c_void>());
pub const USBDEVFS_IOCTL: usize =
    ioc(IOC_READ | IOC_WRITE, b'U', 18, std::mem::size_of::<UsbdevfsIoctl>());
pub const USBDEVFS_RESET: usize = ioc(IOC_NONE, b'U', 20, 0);
pub const USBDEVFS_CONNECT: usize = ioc(IOC_NONE, b'U', 23, 0);
pub const USBDEVFS_GET_SPEED: usize = ioc(IOC_NONE, b'U', 31, 0);

#[cfg(any(target_os = "android", target_os = "linux"))]
const EINTR: i32 = 4;
#[cfg(any(target_os = "android", target_os = "linux"))]
const EAGAIN: i32 = 11;
#[cfg(any(target_os = "android", target_os = "linux"))]
const EBUSY: i32 = 16;

#[cfg(any(target_os = "android", target_os = "linux"))]
const URB_SLOT_SIZE: usize = std::mem::size_of::<UsbdevfsUrb>()
    + USB_AUDIO_PACKETS_PER_URB * std::mem::size_of::<UsbdevfsIsoPacketDesc>();
#[cfg(any(target_os = "android", target_os = "linux"))]
const FEEDBACK_URB_SIZE: usize =
    std::mem::size_of::<UsbdevfsUrb>() + std::mem::size_of::<UsbdevfsIsoPacketDesc>();

#[cfg(any(target_os = "android", target_os = "linux"))]
#[repr(C, align(8))]
struct UrbSlot([u8; URB_SLOT_SIZE]);

#[cfg(any(target_os = "android", target_os = "linux"))]
impl Default for UrbSlot {
    fn default() -> Self {
        Self([0u8; URB_SLOT_SIZE])
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
impl UrbSlot {
    fn urb_mut(&mut self) -> *mut UsbdevfsUrb {
        self.0.as_mut_ptr() as *mut UsbdevfsUrb
    }

    fn clear_for_packets(&mut self, num_packets: usize) {
        let len = std::mem::size_of::<UsbdevfsUrb>()
            + num_packets * std::mem::size_of::<UsbdevfsIsoPacketDesc>();
        self.0[..len].fill(0);
    }

    unsafe fn packet_desc_mut(&mut self, index: usize) -> *mut UsbdevfsIsoPacketDesc {
        let base = self.0.as_mut_ptr().add(std::mem::size_of::<UsbdevfsUrb>())
            as *mut UsbdevfsIsoPacketDesc;
        base.add(index)
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
#[repr(C, align(8))]
struct FeedbackUrbStorage([u8; FEEDBACK_URB_SIZE]);

#[cfg(any(target_os = "android", target_os = "linux"))]
impl Default for FeedbackUrbStorage {
    fn default() -> Self {
        Self([0u8; FEEDBACK_URB_SIZE])
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
impl FeedbackUrbStorage {
    fn urb_mut(&mut self) -> *mut UsbdevfsUrb {
        self.0.as_mut_ptr() as *mut UsbdevfsUrb
    }

    unsafe fn packet_desc_mut(&mut self) -> *mut UsbdevfsIsoPacketDesc {
        self.0.as_mut_ptr().add(std::mem::size_of::<UsbdevfsUrb>()) as *mut UsbdevfsIsoPacketDesc
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
mod sys {
    use std::ffi::c_void;

    #[cfg(target_os = "android")]
    extern "C" {
        pub fn ioctl(fd: i32, request: usize, ...) -> i32;
        pub fn usleep(usec: u32) -> i32;
        pub fn __errno() -> *mut i32;
    }

    #[cfg(all(target_os = "linux", not(target_os = "android")))]
    extern "C" {
        pub fn ioctl(fd: i32, request: usize, ...) -> i32;
        pub fn usleep(usec: u32) -> i32;
        pub fn __errno_location() -> *mut i32;
    }

    #[inline]
    pub unsafe fn last_errno() -> i32 {
        #[cfg(target_os = "android")]
        {
            *__errno()
        }
        #[cfg(all(target_os = "linux", not(target_os = "android")))]
        {
            *__errno_location()
        }
    }

    #[inline]
    pub unsafe fn usb_ioctl_ptr(fd: i32, req: usize, arg: *mut c_void) -> i32 {
        ioctl(fd, req, arg)
    }

    #[inline]
    pub unsafe fn usb_ioctl_zero(fd: i32, req: usize) -> i32 {
        ioctl(fd, req, 0i32)
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub struct UsbAudioContext {
    pub fd: i32,
    pub interface_id: i32,
    pub endpoint_out: i32,
    pub endpoint_feedback: i32,
    pub sample_rate: i32,
    pub channel_count: i32,
    pub bit_depth: i32,
    pub bytes_per_sample: usize,
    pub bytes_per_frame: usize,
    pub max_packet_size: i32,
    pub data_interval: i32,
    pub feedback_packet_size: usize,
    pub feedback_interval: i32,
    pub usb_speed: i32,
    pub running: AtomicBool,
    pub transfer_buffer: Vec<u8>,
    pub frames_written: i64,
    ring: Vec<UrbSlot>,
    ring_pcm: Vec<u8>,
    slot_bytes: usize,
    ring_capacity: usize,
    target_urbs: usize,
    submit_idx: usize,
    reap_idx: usize,
    urbs_in_flight: usize,
    frame_accumulator: f64,
    calibrated_fpmf: f64,
    residual_buffer: Vec<u8>,
    residual_len: usize,
    feedback_urb: Box<FeedbackUrbStorage>,
    feedback_buffer: [u8; 4],
    feedback_in_flight: bool,
    continuous_feedback: bool,
}

#[cfg(any(target_os = "android", target_os = "linux"))]
impl UsbAudioContext {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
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
    ) -> Option<Self> {
        // SAFETY: Querying USB speed on caller-owned usbdevfs file descriptor.
        let usb_speed = unsafe { sys::usb_ioctl_zero(fd, USBDEVFS_GET_SPEED) };
        if !is_supported_usb_speed(usb_speed) {
            return None;
        }
        if sample_rate <= 0 || channel_count <= 0 || !matches!(bit_depth, 16 | 24 | 32) {
            return None;
        }
        let bytes_per_sample = (bit_depth / 8) as usize;
        let bytes_per_frame = bytes_per_sample * (channel_count as usize);
        let safe_data_interval = if data_interval > 0 { data_interval } else { 1 };
        let safe_fb_pkt = if feedback_packet_size == 3 || feedback_packet_size == 4 {
            feedback_packet_size as usize
        } else {
            4
        };
        let safe_fb_interval = if feedback_interval > 0 {
            feedback_interval
        } else {
            safe_data_interval
        };
        let ring_capacity = buffer_urb_count(usb_speed, safe_data_interval, MAX_BUFFER_MS).max(1);
        let target_urbs = buffer_urb_count(usb_speed, safe_data_interval, buffer_ms)
            .max(1)
            .min(ring_capacity);
        let slot_bytes = compute_slot_bytes(max_packet_size);
        let ring = (0..ring_capacity).map(|_| UrbSlot::default()).collect();
        let ring_pcm = vec![0u8; ring_capacity.checked_mul(slot_bytes)?];
        let calibrated_fpmf =
            (sample_rate as f64) * (packet_period_microframes(usb_speed, safe_data_interval) as f64)
                / 8000.0;

        Some(Self {
            fd,
            interface_id,
            endpoint_out,
            endpoint_feedback,
            sample_rate,
            channel_count,
            bit_depth,
            bytes_per_sample,
            bytes_per_frame,
            max_packet_size,
            data_interval: safe_data_interval,
            feedback_packet_size: safe_fb_pkt,
            feedback_interval: safe_fb_interval,
            usb_speed,
            running: AtomicBool::new(false),
            transfer_buffer: Vec::new(),
            frames_written: 0,
            ring,
            ring_pcm,
            slot_bytes,
            ring_capacity,
            target_urbs,
            submit_idx: 0,
            reap_idx: 0,
            urbs_in_flight: 0,
            frame_accumulator: 0.0,
            calibrated_fpmf,
            residual_buffer: vec![0u8; USB_AUDIO_URB_BUFFER_SIZE],
            residual_len: 0,
            feedback_urb: Box::new(FeedbackUrbStorage::default()),
            feedback_buffer: [0u8; 4],
            feedback_in_flight: false,
            continuous_feedback: continuous_feedback && endpoint_feedback > 0,
        })
    }

    pub fn set_buffer_duration(&mut self, buffer_ms: i32) {
        self.target_urbs = buffer_urb_count(self.usb_speed, self.data_interval, buffer_ms)
            .max(1)
            .min(self.ring_capacity);
    }

    pub fn set_alt_setting(&self, alt_setting: i32) -> bool {
        let mut si = UsbdevfsSetInterface {
            interface: self.interface_id as u32,
            altsetting: alt_setting as u32,
        };
        // SAFETY: `si` stays valid for the duration of the ioctl.
        unsafe { sys::usb_ioctl_ptr(self.fd, USBDEVFS_SETINTERFACE, (&mut si as *mut _) as *mut c_void) >= 0 }
    }

    pub fn set_sample_rate(&mut self, rate: i32) -> bool {
        if rate <= 0 {
            return false;
        }
        self.sample_rate = rate;
        true
    }

    pub fn start(&mut self) -> bool {
        if self.urbs_in_flight > 0 || self.feedback_in_flight {
            return false;
        }
        self.running.store(true, Ordering::Release);
        self.frames_written = 0;
        self.submit_idx = 0;
        self.reap_idx = 0;
        self.urbs_in_flight = 0;
        self.frame_accumulator = 0.0;
        self.residual_len = 0;
        self.calibrated_fpmf = (self.sample_rate as f64)
            * (packet_period_microframes(self.usb_speed, self.data_interval) as f64)
            / 8000.0;
        self.submit_feedback_urb();
        true
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Release);
    }

    pub fn flush(&mut self) {
        self.frame_accumulator = 0.0;
        self.residual_len = 0;
        self.residual_buffer.fill(0);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn frames_written(&self) -> i64 {
        self.frames_written
    }

    fn submit_feedback_urb(&mut self) -> bool {
        if !self.continuous_feedback || self.endpoint_feedback <= 0 || self.feedback_in_flight {
            return false;
        }
        self.feedback_urb.0.fill(0);
        // SAFETY: `feedback_urb` is boxed and stays pinned in memory while in flight.
        unsafe {
            let u = self.feedback_urb.urb_mut();
            (*u).typ = USBDEVFS_URB_TYPE_ISO;
            (*u).flags = USBDEVFS_URB_ISO_ASAP;
            (*u).endpoint = self.endpoint_feedback as u8;
            (*u).buffer = self.feedback_buffer.as_mut_ptr() as *mut c_void;
            (*u).buffer_length = self.feedback_packet_size as i32;
            (*u).number_of_packets = 1;
            (*self.feedback_urb.packet_desc_mut()).length = self.feedback_packet_size as u32;
            if sys::usb_ioctl_ptr(self.fd, USBDEVFS_SUBMITURB, u as *mut c_void) < 0 {
                return false;
            }
        }
        self.feedback_in_flight = true;
        true
    }

    fn handle_feedback_completion(&mut self) {
        self.feedback_in_flight = false;
        let actual_len = unsafe { (*self.feedback_urb.packet_desc_mut()).actual_length as usize };
        if actual_len >= self.feedback_packet_size {
            if let Some(fpmf) = calibrate_fpmf(
                &self.feedback_buffer,
                self.feedback_packet_size,
                self.usb_speed,
                self.data_interval,
                self.sample_rate,
            ) {
                self.calibrated_fpmf = fpmf;
            }
        }
        if self.running.load(Ordering::Acquire) {
            self.submit_feedback_urb();
        }
    }

    fn submit_ring_urb(
        &mut self,
        pkt_sizes: &[i32; USB_AUDIO_PACKETS_PER_URB],
        total_bytes: usize,
    ) -> bool {
        let idx = self.submit_idx;
        let slot_offset = idx * self.slot_bytes;
        let pcm_ptr = unsafe { self.ring_pcm.as_mut_ptr().add(slot_offset) };
        let slot = &mut self.ring[idx];
        slot.clear_for_packets(USB_AUDIO_PACKETS_PER_URB);
        unsafe {
            let u = slot.urb_mut();
            (*u).typ = USBDEVFS_URB_TYPE_ISO;
            (*u).flags = USBDEVFS_URB_ISO_ASAP;
            (*u).endpoint = self.endpoint_out as u8;
            (*u).buffer = pcm_ptr as *mut c_void;
            (*u).buffer_length = total_bytes as i32;
            (*u).number_of_packets = USB_AUDIO_PACKETS_PER_URB as i32;
            for (i, &sz) in pkt_sizes.iter().enumerate() {
                (*slot.packet_desc_mut(i)).length = sz as u32;
            }
            if sys::usb_ioctl_ptr(self.fd, USBDEVFS_SUBMITURB, u as *mut c_void) < 0 {
                return false;
            }
        }
        self.submit_idx = (idx + 1) % self.ring_capacity;
        self.urbs_in_flight += 1;
        true
    }

    fn reap_oldest_urb(&mut self, timeout_ms: i32) -> i32 {
        let iterations = timeout_ms.max(1) * 8;
        let fb_ptr = self.feedback_urb.urb_mut();
        for _ in 0..iterations {
            let mut completed: *mut UsbdevfsUrb = ptr::null_mut();
            let ret = unsafe {
                sys::usb_ioctl_ptr(
                    self.fd,
                    USBDEVFS_REAPURBNDELAY,
                    (&mut completed as *mut *mut UsbdevfsUrb) as *mut c_void,
                )
            };
            if ret == 0 && !completed.is_null() {
                if completed == fb_ptr {
                    self.handle_feedback_completion();
                    continue;
                }
                self.reap_idx = (self.reap_idx + 1) % self.ring_capacity;
                if self.urbs_in_flight > 0 {
                    self.urbs_in_flight -= 1;
                }
                return 0;
            }
            if ret < 0 {
                let err = unsafe { sys::last_errno() };
                if err == EINTR {
                    continue;
                }
                if err != EAGAIN {
                    return -1;
                }
            }
            unsafe { sys::usleep(125) };
        }
        -2
    }

    pub fn pump(&mut self) {
        if !self.running.load(Ordering::Acquire) {
            return;
        }
        let fb_ptr = self.feedback_urb.urb_mut();
        for _ in 0..32 {
            if self.urbs_in_flight == 0 && !self.feedback_in_flight {
                break;
            }
            let mut completed: *mut UsbdevfsUrb = ptr::null_mut();
            let ret = unsafe {
                sys::usb_ioctl_ptr(
                    self.fd,
                    USBDEVFS_REAPURBNDELAY,
                    (&mut completed as *mut *mut UsbdevfsUrb) as *mut c_void,
                )
            };
            if ret == 0 && !completed.is_null() {
                if completed == fb_ptr {
                    self.handle_feedback_completion();
                } else {
                    self.reap_idx = (self.reap_idx + 1) % self.ring_capacity;
                    if self.urbs_in_flight > 0 {
                        self.urbs_in_flight -= 1;
                    }
                }
            } else {
                break;
            }
        }
    }

    pub fn drain_urbs(&mut self) -> bool {
        self.running.store(false, Ordering::Release);
        let fb_ptr = self.feedback_urb.urb_mut();
        if self.feedback_in_flight {
            unsafe {
                sys::usb_ioctl_ptr(self.fd, USBDEVFS_DISCARDURB, fb_ptr as *mut c_void);
            }
        }
        while self.urbs_in_flight > 0 && self.reap_oldest_urb(500) == 0 {}
        for i in 0..self.urbs_in_flight {
            let slot_idx = (self.reap_idx + i) % self.ring_capacity;
            unsafe {
                sys::usb_ioctl_ptr(
                    self.fd,
                    USBDEVFS_DISCARDURB,
                    self.ring[slot_idx].urb_mut() as *mut c_void,
                );
            }
        }
        let mut idle_waits = 0;
        while self.urbs_in_flight > 0 || self.feedback_in_flight {
            let mut completed: *mut UsbdevfsUrb = ptr::null_mut();
            let ret = unsafe {
                sys::usb_ioctl_ptr(
                    self.fd,
                    USBDEVFS_REAPURBNDELAY,
                    (&mut completed as *mut *mut UsbdevfsUrb) as *mut c_void,
                )
            };
            if ret == 0 {
                if self.feedback_in_flight && completed == fb_ptr {
                    self.feedback_in_flight = false;
                } else if !completed.is_null() && self.urbs_in_flight > 0 {
                    self.urbs_in_flight -= 1;
                }
                continue;
            }
            let err = unsafe { sys::last_errno() };
            if err != EAGAIN && err != EINTR {
                return false;
            }
            idle_waits += 1;
            if idle_waits >= 500 {
                return false;
            }
            unsafe { sys::usleep(1000) };
        }
        true
    }

    pub fn submit_pcm(&mut self, pcm_data: &[u8]) {
        if pcm_data.is_empty() || !self.running.load(Ordering::Acquire) {
            return;
        }
        let merged: Vec<u8>;
        let data: &[u8] = if self.residual_len > 0 {
            let mut tmp = Vec::with_capacity(self.residual_len + pcm_data.len());
            tmp.extend_from_slice(&self.residual_buffer[..self.residual_len]);
            tmp.extend_from_slice(pcm_data);
            self.residual_len = 0;
            merged = tmp;
            &merged
        } else {
            pcm_data
        };

        let mut offset = 0usize;
        while offset < data.len() && self.running.load(Ordering::Acquire) {
            match plan_urb_packets(
                &mut self.frame_accumulator,
                self.calibrated_fpmf,
                self.bytes_per_frame,
                self.max_packet_size,
                self.slot_bytes,
                data.len() - offset,
            ) {
                UrbPlanResult::NeedMoreData => break,
                UrbPlanResult::PacketTooLarge { .. } => {
                    self.running.store(false, Ordering::Release);
                    return;
                }
                UrbPlanResult::Ready {
                    packet_sizes,
                    total_bytes,
                } => {
                    while self.running.load(Ordering::Acquire)
                        && self.urbs_in_flight >= self.target_urbs
                    {
                        let mut result = self.reap_oldest_urb(200);
                        if result == -2 && self.running.load(Ordering::Acquire) {
                            result = self.reap_oldest_urb(300);
                        }
                        if result < 0 && result != -2 {
                            self.running.store(false, Ordering::Release);
                            return;
                        }
                    }
                    if !self.running.load(Ordering::Acquire) {
                        return;
                    }
                    let slot_offset = self.submit_idx * self.slot_bytes;
                    self.ring_pcm[slot_offset..slot_offset + total_bytes]
                        .copy_from_slice(&data[offset..offset + total_bytes]);
                    if !self.submit_ring_urb(&packet_sizes, total_bytes) {
                        self.running.store(false, Ordering::Release);
                        return;
                    }
                    offset += total_bytes;
                }
            }
        }

        let leftover = data.len() - offset;
        if leftover > 0 && leftover <= self.residual_buffer.len() {
            self.residual_buffer[..leftover].copy_from_slice(&data[offset..]);
            self.residual_len = leftover;
        }
    }

    pub fn write_f32(&mut self, samples: &[f32]) {
        if samples.is_empty() || !self.running.load(Ordering::Acquire) {
            return;
        }
        let total_bytes = samples.len() * self.bytes_per_sample;
        let mut scratch = std::mem::take(&mut self.transfer_buffer);
        if scratch.len() < total_bytes {
            scratch.resize(total_bytes, 0);
        }
        match self.bit_depth {
            16 => convert_f32_to_i16(samples, &mut scratch[..total_bytes]),
            24 => convert_f32_to_i24(samples, &mut scratch[..total_bytes]),
            32 => convert_f32_to_i32(samples, &mut scratch[..total_bytes]),
            _ => {
                self.transfer_buffer = scratch;
                return;
            }
        }
        self.submit_pcm(&scratch[..total_bytes]);
        self.transfer_buffer = scratch;
        self.frames_written += (samples.len() / self.channel_count as usize) as i64;
    }

    pub fn write_raw(&mut self, raw_bytes: &[u8], input_bit_depth: i32) {
        if raw_bytes.is_empty() || !self.running.load(Ordering::Acquire) {
            return;
        }
        let input_bps = match input_bit_depth {
            16 => 2usize,
            24 => 3,
            32 => 4,
            _ => return,
        };
        let total_samples = raw_bytes.len() / input_bps;
        let output_bytes = total_samples * self.bytes_per_sample;
        let mut scratch = std::mem::take(&mut self.transfer_buffer);
        if scratch.len() < output_bytes {
            scratch.resize(output_bytes, 0);
        }
        if !convert_raw_bit_depth(
            raw_bytes,
            &mut scratch[..output_bytes],
            input_bit_depth,
            self.bit_depth,
            total_samples,
        ) {
            self.transfer_buffer = scratch;
            return;
        }
        self.submit_pcm(&scratch[..output_bytes]);
        self.transfer_buffer = scratch;
        self.frames_written += (total_samples / self.channel_count as usize) as i64;
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn usb_speed(fd: i32) -> i32 {
    unsafe { sys::usb_ioctl_zero(fd, USBDEVFS_GET_SPEED) }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn usb_attach_kernel_driver(fd: i32, interface_num: i32) -> i32 {
    let mut ctrl = UsbdevfsIoctl {
        ifno: interface_num,
        ioctl_code: USBDEVFS_CONNECT as i32,
        data: ptr::null_mut(),
    };
    let ret = unsafe {
        sys::usb_ioctl_ptr(fd, USBDEVFS_IOCTL, (&mut ctrl as *mut _) as *mut c_void)
    };
    if ret < 0 {
        let err = unsafe { sys::last_errno() };
        if err != EBUSY {
            return ret;
        }
    }
    0
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn usb_reset(fd: i32) -> i32 {
    unsafe { sys::usb_ioctl_zero(fd, USBDEVFS_RESET) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usbdevfs_struct_sizes_match_linux_abi() {
        assert_eq!(std::mem::size_of::<UsbdevfsIsoPacketDesc>(), 12);
        assert_eq!(std::mem::size_of::<UsbdevfsSetInterface>(), 8);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::size_of::<UsbdevfsUrb>(), 56);
            assert_eq!(std::mem::size_of::<UsbdevfsIoctl>(), 16);
        }
        #[cfg(target_pointer_width = "32")]
        {
            assert_eq!(std::mem::size_of::<UsbdevfsUrb>(), 44);
            assert_eq!(std::mem::size_of::<UsbdevfsIoctl>(), 12);
        }
    }
}
