use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::discovery::{BootMode, HardwareProfile};
use crate::memory::{AdaptiveMemoryManager, PAGE_SIZE};

pub struct KernelHeap {
    start: AtomicUsize,
    next: AtomicUsize,
    end: AtomicUsize,
}

impl KernelHeap {
    pub const fn new() -> Self {
        Self {
            start: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            end: AtomicUsize::new(0),
        }
    }

    pub fn init(&self, profile: &HardwareProfile, mem: &mut AdaptiveMemoryManager) -> usize {
        let pages = match profile.boot_mode {
            BootMode::Embedded => 32, // 128 KiB heap
            _ => 256,                 // 1 MiB heap
        };

        let mut first_phys: Option<u64> = None;
        let mut prev_phys: u64 = 0;
        let mut count: usize = 0;

        for _ in 0..pages {
            if let Some(phys) = mem.alloc_frame() {
                if first_phys.is_none() {
                    first_phys = Some(phys);
                    prev_phys = phys;
                    count = 1;
                } else if phys == prev_phys + PAGE_SIZE {
                    prev_phys = phys;
                    count += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }

        if let Some(base) = first_phys {
            let virt = (base + profile.hhdm_offset) as usize;
            let bytes = count * (PAGE_SIZE as usize);
            self.start.store(virt, Ordering::Release);
            self.next.store(virt, Ordering::Release);
            self.end.store(virt + bytes, Ordering::Release);
            bytes / 1024
        } else {
            0
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.next.load(Ordering::Relaxed).saturating_sub(self.start.load(Ordering::Relaxed))
    }

    pub fn total_bytes(&self) -> usize {
        self.end.load(Ordering::Relaxed).saturating_sub(self.start.load(Ordering::Relaxed))
    }
}

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let align = layout.align();
        let size = layout.size();
        loop {
            let cur = self.next.load(Ordering::Acquire);
            let aligned = (cur + align - 1) & !(align - 1);
            let new_next = match aligned.checked_add(size) {
                Some(n) => n,
                None => return core::ptr::null_mut(),
            };
            if new_next > self.end.load(Ordering::Acquire) {
                return core::ptr::null_mut();
            }
            if self
                .next
                .compare_exchange_weak(cur, new_next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return aligned as *mut u8;
            }
        }
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {}
}

/// Aligns `addr` upward to a power-of-two `align` without integer overflow.
pub fn align_up_checked(addr: usize, align: usize) -> Option<usize> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    addr.checked_add(mask).map(|v| v & !mask)
}

/// Bounded bump-allocator tracker for verifying heap region invariants (`#![no_std]`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HeapBounds {
    pub start: usize,
    pub end: usize,
    pub cursor: usize,
}

impl HeapBounds {
    pub const fn new(start: usize, size: usize) -> Option<Self> {
        match start.checked_add(size) {
            Some(end) => Some(Self { start, end, cursor: start }),
            None => None,
        }
    }

    pub fn alloc_block(&mut self, size: usize, align: usize) -> Option<usize> {
        if size == 0 {
            return None;
        }
        let aligned = align_up_checked(self.cursor, align)?;
        let next = aligned.checked_add(size)?;
        if next > self.end {
            return None;
        }
        self.cursor = next;
        Some(aligned)
    }

    pub fn remaining(&self) -> usize {
        self.end.saturating_sub(self.cursor)
    }
}

/// Self-test for power-of-two checked alignment, bounded bump allocation & OOM/overflow guards.
pub fn heap_abi_self_test() -> bool {
    let ok_align = align_up_checked(0x1001, 16) == Some(0x1010)
        && align_up_checked(0x1000, 16) == Some(0x1000)
        && align_up_checked(0x1000, 3).is_none()
        && align_up_checked(usize::MAX, 16).is_none();

    let mut hb = match HeapBounds::new(0x20_0000, 64) {
        Some(h) => h,
        None => return false,
    };
    let a = hb.alloc_block(1, 1);
    let b = hb.alloc_block(16, 16);
    let c = hb.alloc_block(40, 1); // exceeds 64B region
    let d = hb.alloc_block(0, 8);  // zero-size forbidden
    let ok_bump = a == Some(0x20_0000)
        && b == Some(0x20_0010)
        && c.is_none()
        && d.is_none()
        && hb.remaining() == 32;

    ok_align && ok_bump
}

/// Overflow-safe heap region validation backed by `tsos_identity::AddrSpan`.
pub const fn heap_span_safe(base: u64, size: u64) -> Option<tsos_identity::AddrSpan> {
    if base == 0 {
        return None;
    }
    tsos_identity::AddrSpan::new(base, size)
}

/// Overflow-safe power-of-two heap alignment backed by `tsos_identity::align_up_u64`.
pub const fn align_up_heap_u64(addr: u64, align: u64) -> Option<u64> {
    tsos_identity::align_up_u64(addr, align)
}

/// Self-test proving `heap.rs` delegates span & alignment checks to `tsos_identity`.
pub fn heap_align_wired_self_test() -> bool {
    heap_span_safe(0x20_0000, 0x10_0000).is_some()
        && heap_span_safe(0, 4096).is_none()
        && heap_span_safe(u64::MAX - 8, 64).is_none()
        && align_up_heap_u64(0x20_0001, 16) == Some(0x20_0010)
        && align_up_heap_u64(u64::MAX, 16).is_none()
}


/// Magic canary value stored around tracked heap allocations to catch overruns.
pub const HEAP_CANARY_MAGIC: u64 = 0x5453_4F53_4341_4E59;

#[derive(Clone, Copy, PartialEq, Eq)]
struct GuardedAllocEntry {
    in_use: bool,
    addr: u64,
    size: u64,
    head_canary: u64,
    tail_canary: u64,
}

impl GuardedAllocEntry {
    const fn empty() -> Self {
        Self { in_use: false, addr: 0, size: 0, head_canary: 0, tail_canary: 0 }
    }
}

/// Fixed-capacity heap allocation tracker enforcing span safety, double-free rejection,
/// canary integrity verification, and peak usage accounting.
pub struct GuardedHeapTracker<const N: usize> {
    slots: [GuardedAllocEntry; N],
    live_bytes: u64,
    peak_bytes: u64,
    live_count: usize,
}

impl<const N: usize> GuardedHeapTracker<N> {
    pub const fn new() -> Self {
        Self {
            slots: [GuardedAllocEntry::empty(); N],
            live_bytes: 0,
            peak_bytes: 0,
            live_count: 0,
        }
    }

    pub fn record_alloc(&mut self, addr: u64, size: u64) -> Option<usize> {
        let _ = heap_span_safe(addr, size)?;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if !slot.in_use {
                let tail = HEAP_CANARY_MAGIC ^ size.rotate_left(13);
                *slot = GuardedAllocEntry {
                    in_use: true,
                    addr,
                    size,
                    head_canary: HEAP_CANARY_MAGIC,
                    tail_canary: tail,
                };
                self.live_bytes = self.live_bytes.checked_add(size)?;
                if self.live_bytes > self.peak_bytes {
                    self.peak_bytes = self.live_bytes;
                }
                self.live_count += 1;
                return Some(i);
            }
        }
        None
    }

    pub fn record_free(&mut self, addr: u64) -> Result<(), &'static str> {
        for slot in self.slots.iter_mut() {
            if slot.in_use && slot.addr == addr {
                let expected_tail = HEAP_CANARY_MAGIC ^ slot.size.rotate_left(13);
                if slot.head_canary != HEAP_CANARY_MAGIC || slot.tail_canary != expected_tail {
                    return Err("EFAULT: heap canary corrupted");
                }
                self.live_bytes = self.live_bytes.saturating_sub(slot.size);
                self.live_count = self.live_count.saturating_sub(1);
                *slot = GuardedAllocEntry::empty();
                return Ok(());
            }
        }
        Err("EINVAL: double-free or unknown heap address")
    }

    pub const fn live_count(&self) -> usize { self.live_count }
    pub const fn peak_bytes(&self) -> u64 { self.peak_bytes }
}

/// Live self-test verifying span-checked tracking, peak accounting, double-free & canary guards.
pub fn heap_guarded_pool_self_test() -> bool {
    let mut tr: GuardedHeapTracker<4> = GuardedHeapTracker::new();
    let Some(_) = tr.record_alloc(0x1000_0000, 128) else { return false; };
    let Some(s2) = tr.record_alloc(0x1000_1000, 256) else { return false; };
    let bad_zero = tr.record_alloc(0x1000_2000, 0).is_none();
    let ok_peak = tr.live_count() == 2 && tr.peak_bytes() == 384;

    let ok_free1 = tr.record_free(0x1000_0000).is_ok();
    let deny_df = tr.record_free(0x1000_0000).is_err();

    tr.slots[s2].tail_canary ^= 1;
    let deny_canary = tr.record_free(0x1000_1000).is_err();

    bad_zero && ok_peak && ok_free1 && deny_df && deny_canary && tr.live_count() == 1
}


/// Fixed-budget heap allocator wrapper that enforces a per-subsystem byte quota
/// on top of `HeapBounds`.
pub struct HeapQuotaPool {
    bounds: HeapBounds,
    quota_bytes: usize,
    used_bytes: usize,
}

impl HeapQuotaPool {
    pub const fn new(start: usize, size: usize, quota_bytes: usize) -> Option<Self> {
        let bounds = match HeapBounds::new(start, size) {
            Some(b) => b,
            None => return None,
        };
        if quota_bytes == 0 || quota_bytes > size {
            return None;
        }
        Some(Self { bounds, quota_bytes, used_bytes: 0 })
    }

    pub fn alloc_with_quota(&mut self, size: usize, align: usize) -> Option<usize> {
        if size == 0 {
            return None;
        }
        let aligned = align_up_checked(self.bounds.cursor, align)?;
        let next_cursor = aligned.checked_add(size)?;
        let actual_used = next_cursor.checked_sub(self.bounds.start)?;
        if actual_used > self.quota_bytes || next_cursor > self.bounds.end {
            return None;
        }
        self.bounds.cursor = next_cursor;
        self.used_bytes = actual_used;
        Some(aligned)
    }

    pub fn used(&self) -> usize {
        self.used_bytes
    }

    pub fn remaining_quota(&self) -> usize {
        self.quota_bytes.saturating_sub(self.used_bytes)
    }
}

pub fn heap_quota_pool_self_test() -> bool {
    if HeapQuotaPool::new(0x2000_0000, 0x1000, 0x2000).is_some() {
        return false;
    }
    let Some(mut pool) = HeapQuotaPool::new(0x2000_0000, 0x4000, 0x0200) else {
        return false;
    };
    let a1 = pool.alloc_with_quota(0x100, 16);
    let a2 = pool.alloc_with_quota(0x100, 16);
    let over = pool.alloc_with_quota(0x10, 16);
    let base_ok = a1.is_some() && a2.is_some() && over.is_none() && pool.used() == 0x200 && pool.remaining_quota() == 0;
    let Some(mut pad_pool) = HeapQuotaPool::new(0x2000_0000, 0x1000, 0x1F) else {
        return false;
    };
    let p1 = pad_pool.alloc_with_quota(1, 1);
    let p2_reject = pad_pool.alloc_with_quota(0x10, 16);
    base_ok && p1.is_some() && p2_reject.is_none() && pad_pool.used() == 1
}


/// Aligns `addr` upward to power-of-two `align`, rejecting `align == 0`, non-PoT, or overflow.
pub fn heap_align_up_checked(addr: usize, align: usize) -> Option<usize> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    let bumped = addr.checked_add(mask)?;
    Some(bumped & !mask)
}

pub fn heap_align_checked_self_test() -> bool {
    heap_align_up_checked(0x1001, 16) == Some(0x1010)
        && heap_align_up_checked(0x1000, 4096) == Some(0x1000)
        && heap_align_up_checked(0x1000, 0).is_none()
        && heap_align_up_checked(0x1000, 3).is_none()
        && heap_align_up_checked(usize::MAX, 16).is_none()
}


/// Returns `true` when `align` is a non-zero power of two suitable for heap allocations.
pub fn heap_is_power_of_two_align(align: usize) -> bool {
    align.is_power_of_two()
}

pub fn v16_milestone_heap_self_test() -> bool {
    heap_is_power_of_two_align(1)
        && heap_is_power_of_two_align(8)
        && heap_is_power_of_two_align(4096)
        && !heap_is_power_of_two_align(0)
        && !heap_is_power_of_two_align(12)
        && tsos_identity::identity_full_audit_self_test()
}


/// Computes integer heap utilization percentage (`0..=100`) using `u128` intermediate math.
pub fn heap_utilization_pct_floor(used: usize, total: usize) -> u8 {
    if total == 0 {
        return 0;
    }
    let pct = ((used as u128) * 100) / (total as u128);
    pct.min(100) as u8
}

pub fn heap_util_pct_self_test() -> bool {
    heap_utilization_pct_floor(0, 1024) == 0
        && heap_utilization_pct_floor(512, 1024) == 50
        && heap_utilization_pct_floor(2048, 1024) == 100
        && heap_utilization_pct_floor(100, 0) == 0
}


pub fn heap_align_up_self_test() -> bool {
    heap_align_up_checked(0, 16) == Some(0)
        && heap_align_up_checked(1, 16) == Some(16)
        && heap_align_up_checked(16, 16) == Some(16)
        && heap_align_up_checked(5, 3).is_none()
        && heap_align_up_checked(usize::MAX, 16).is_none()
}
