// Copyright (C) 2026 LastWave Authors (https://github.com/Clash-Projects/LastWave-Native)
// SPDX-License-Identifier: GPL-3.0-only

//! Single-producer / single-consumer lock-free ring buffer.
//!
//! Direct Rust port of `app/src/main/cpp/LockFreeRingBuffer.h`. Indices are
//! monotonic `u64` values with `Acquire`/`Release` ordering so all `capacity`
//! slots remain usable without sacrificing a sentinel element.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU64, Ordering};

#[repr(C, align(64))]
struct CachePadded<T>(T);

pub struct LockFreeRingBuffer<T: Copy + Default> {
    capacity: usize,
    data: Box<[UnsafeCell<T>]>,
    write_index: CachePadded<AtomicU64>,
    read_index: CachePadded<AtomicU64>,
}

// SAFETY: The buffer contract requires strictly one producer calling `write`
// and one consumer calling `read`/`peek`/`discard`. Disjoint slot indices are
// synchronized via `Acquire`/`Release` on `write_index` and `read_index`.
unsafe impl<T: Copy + Default + Send> Send for LockFreeRingBuffer<T> {}
unsafe impl<T: Copy + Default + Send> Sync for LockFreeRingBuffer<T> {}

impl<T: Copy + Default> LockFreeRingBuffer<T> {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(2);
        let data = (0..cap)
            .map(|_| UnsafeCell::new(T::default()))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            capacity: cap,
            data,
            write_index: CachePadded(AtomicU64::new(0)),
            read_index: CachePadded(AtomicU64::new(0)),
        }
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn available_to_read(&self) -> usize {
        let read = self.read_index.0.load(Ordering::Relaxed);
        let write = self.write_index.0.load(Ordering::Acquire);
        write.wrapping_sub(read) as usize
    }

    #[inline]
    pub fn available_to_write(&self) -> usize {
        let write = self.write_index.0.load(Ordering::Relaxed);
        let read = self.read_index.0.load(Ordering::Acquire);
        self.capacity.saturating_sub(write.wrapping_sub(read) as usize)
    }

    /// Writes as many elements from `source` as currently fit.
    ///
    /// # Safety
    /// Must only be called from the single producer thread.
    pub unsafe fn write_spsc(&self, source: &[T]) -> usize {
        if source.is_empty() {
            return 0;
        }
        let write = self.write_index.0.load(Ordering::Relaxed);
        let read = self.read_index.0.load(Ordering::Acquire);
        let used = write.wrapping_sub(read) as usize;
        let writable = source.len().min(self.capacity.saturating_sub(used));
        if writable == 0 {
            return 0;
        }
        let offset = (write % self.capacity as u64) as usize;
        let first = writable.min(self.capacity - offset);
        let base = self.data.as_ptr() as *mut T;
        // SAFETY: Slots `[offset, offset + first)` and `[0, writable - first)`
        // are unowned by the consumer until the release store below.
        std::ptr::copy_nonoverlapping(source.as_ptr(), base.add(offset), first);
        let second = writable - first;
        if second > 0 {
            std::ptr::copy_nonoverlapping(source.as_ptr().add(first), base, second);
        }
        self.write_index
            .0
            .store(write.wrapping_add(writable as u64), Ordering::Release);
        writable
    }

    /// Reads up to `destination.len()` elements into `destination`.
    ///
    /// # Safety
    /// Must only be called from the single consumer thread.
    pub unsafe fn read_spsc(&self, destination: &mut [T]) -> usize {
        if destination.is_empty() {
            return 0;
        }
        let read = self.read_index.0.load(Ordering::Relaxed);
        let write = self.write_index.0.load(Ordering::Acquire);
        let readable = destination.len().min(write.wrapping_sub(read) as usize);
        if readable == 0 {
            return 0;
        }
        let offset = (read % self.capacity as u64) as usize;
        let first = readable.min(self.capacity - offset);
        let base = self.data.as_ptr() as *const T;
        // SAFETY: Acquire load of `write_index` guarantees producer writes to
        // these slots happened-before this copy.
        std::ptr::copy_nonoverlapping(base.add(offset), destination.as_mut_ptr(), first);
        let second = readable - first;
        if second > 0 {
            std::ptr::copy_nonoverlapping(base, destination.as_mut_ptr().add(first), second);
        }
        self.read_index
            .0
            .store(read.wrapping_add(readable as u64), Ordering::Release);
        readable
    }

    /// Copies up to `destination.len()` elements without advancing `read_index`.
    ///
    /// # Safety
    /// Must only be called from the single consumer thread.
    pub unsafe fn peek_spsc(&self, destination: &mut [T]) -> usize {
        if destination.is_empty() {
            return 0;
        }
        let read = self.read_index.0.load(Ordering::Relaxed);
        let write = self.write_index.0.load(Ordering::Acquire);
        let readable = destination.len().min(write.wrapping_sub(read) as usize);
        if readable == 0 {
            return 0;
        }
        let offset = (read % self.capacity as u64) as usize;
        let first = readable.min(self.capacity - offset);
        let base = self.data.as_ptr() as *const T;
        std::ptr::copy_nonoverlapping(base.add(offset), destination.as_mut_ptr(), first);
        let second = readable - first;
        if second > 0 {
            std::ptr::copy_nonoverlapping(base, destination.as_mut_ptr().add(first), second);
        }
        readable
    }

    /// Discards up to `count` buffered elements without copying them.
    ///
    /// # Safety
    /// Must only be called from the single consumer thread.
    pub unsafe fn discard_spsc(&self, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let read = self.read_index.0.load(Ordering::Relaxed);
        let write = self.write_index.0.load(Ordering::Acquire);
        let readable = count.min(write.wrapping_sub(read) as usize);
        self.read_index
            .0
            .store(read.wrapping_add(readable as u64), Ordering::Release);
        readable
    }

    /// Drops all buffered samples by advancing `read_index` to `write_index`.
    ///
    /// Advancing `read_index` (instead of zeroing both) avoids racing any
    /// in-flight read against overwritten slots, matching the C++ contract.
    ///
    /// # Safety
    /// The producer must be quiesced and the consumer parked on another buffer.
    pub unsafe fn clear_spsc(&self) {
        let write = self.write_index.0.load(Ordering::Acquire);
        self.read_index.0.store(write, Ordering::Release);
    }

    /// Convenience single-owner write when calling with `&mut self`.
    pub fn write(&mut self, source: &[T]) -> usize {
        // SAFETY: `&mut self` proves exclusive access.
        unsafe { self.write_spsc(source) }
    }

    /// Convenience single-owner read when calling with `&mut self`.
    pub fn read(&mut self, destination: &mut [T]) -> usize {
        // SAFETY: `&mut self` proves exclusive access.
        unsafe { self.read_spsc(destination) }
    }

    /// Convenience single-owner peek when calling with `&mut self`.
    pub fn peek(&mut self, destination: &mut [T]) -> usize {
        // SAFETY: `&mut self` proves exclusive access.
        unsafe { self.peek_spsc(destination) }
    }

    /// Convenience single-owner discard when calling with `&mut self`.
    pub fn discard(&mut self, count: usize) -> usize {
        // SAFETY: `&mut self` proves exclusive access.
        unsafe { self.discard_spsc(count) }
    }

    /// Convenience single-owner clear when calling with `&mut self`.
    pub fn clear(&mut self) {
        // SAFETY: `&mut self` proves exclusive access.
        unsafe { self.clear_spsc() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn wrap_around_preserves_full_capacity_and_order() {
        let mut ring = LockFreeRingBuffer::<i32>::new(4);
        assert_eq!(ring.capacity(), 4);
        assert_eq!(ring.write(&[1, 2, 3, 4, 5]), 4);
        assert_eq!(ring.available_to_read(), 4);
        assert_eq!(ring.available_to_write(), 0);

        let mut peeked = [0; 2];
        assert_eq!(ring.peek(&mut peeked), 2);
        assert_eq!(peeked, [1, 2]);
        assert_eq!(ring.available_to_read(), 4);

        let mut out = [0; 3];
        assert_eq!(ring.read(&mut out), 3);
        assert_eq!(out, [1, 2, 3]);
        assert_eq!(ring.write(&[5, 6, 7]), 3);
        assert_eq!(ring.available_to_read(), 4);

        let mut all = [0; 4];
        assert_eq!(ring.read(&mut all), 4);
        assert_eq!(all, [4, 5, 6, 7]);
        assert_eq!(ring.discard(2), 0);
    }

    #[test]
    fn minimum_capacity_is_two_and_clear_empties() {
        let mut ring = LockFreeRingBuffer::<u8>::new(0);
        assert_eq!(ring.capacity(), 2);
        assert_eq!(ring.write(&[9, 8]), 2);
        ring.clear();
        assert_eq!(ring.available_to_read(), 0);
        assert_eq!(ring.available_to_write(), 2);
    }

    #[test]
    fn threaded_spsc_transfers_exact_stream() {
        const TOTAL: usize = 50_000;
        let ring = Arc::new(LockFreeRingBuffer::<u32>::new(257));
        let producer_ring = Arc::clone(&ring);

        let producer = thread::spawn(move || {
            let mut next = 0u32;
            let mut chunk = [0u32; 37];
            while (next as usize) < TOTAL {
                let n = chunk.len().min(TOTAL - next as usize);
                for (i, slot) in chunk[..n].iter_mut().enumerate() {
                    *slot = next + i as u32;
                }
                // SAFETY: Dedicated single producer thread.
                let written = unsafe { producer_ring.write_spsc(&chunk[..n]) };
                next += written as u32;
                if written == 0 {
                    thread::yield_now();
                }
            }
        });

        let mut received = 0u32;
        let mut out = [0u32; 53];
        while (received as usize) < TOTAL {
            // SAFETY: Dedicated single consumer thread.
            let n = unsafe { ring.read_spsc(&mut out) };
            for &v in &out[..n] {
                assert_eq!(v, received);
                received += 1;
            }
            if n == 0 {
                thread::yield_now();
            }
        }
        producer.join().unwrap();
    }
}
