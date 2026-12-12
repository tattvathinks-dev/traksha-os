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
