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
