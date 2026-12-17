use crate::discovery::{BootMode, HardwareProfile};

pub const PAGE_SIZE: u64 = 4096;
const BITMAP_WORDS: usize = 16384; // 16384 * 64 = 1,048,576 pages (4 GiB max tracked)

// 1 bit per 4 KiB page: 1 = free, 0 = used/reserved
static mut FRAME_BITMAP: [u64; BITMAP_WORDS] = [0; BITMAP_WORDS];

pub struct BumpPoolAllocator {
    next_addr: u64,
    limit_addr: u64,
    allocated_frames: u64,
    total_frames: u64,
}

impl BumpPoolAllocator {
    fn new(profile: &HardwareProfile) -> Self {
        let mut best_base = 0;
        let mut best_len = 0;
        let mut total_frames = 0;

        for i in 0..profile.usable_region_count {
            let r = profile.usable_regions[i];
            if r.base >= 0x10_0000 && r.length > best_len {
                best_base = r.base;
                best_len = r.length;
            }
            if r.base >= 0x10_0000 {
                total_frames += r.length / PAGE_SIZE;
            }
        }

        let aligned_base = (best_base + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        Self {
            next_addr: aligned_base,
            limit_addr: best_base + best_len,
            allocated_frames: 0,
            total_frames,
        }
    }

    pub fn alloc_frame(&mut self) -> Option<u64> {
        if self.next_addr + PAGE_SIZE <= self.limit_addr {
            let addr = self.next_addr;
            self.next_addr += PAGE_SIZE;
            self.allocated_frames += 1;
            Some(addr)
        } else {
            None
        }
    }

    pub fn free_frames(&self) -> u64 {
        self.total_frames.saturating_sub(self.allocated_frames)
    }
}

pub struct BitmapFrameAllocator {
    total_frames: u64,
    free_frames: u64,
    max_frame_idx: usize,
}

impl BitmapFrameAllocator {
    fn new(profile: &HardwareProfile) -> Self {
        let mut free_frames: u64 = 0;
        let mut max_frame_idx: usize = 0;

        unsafe {
            for word in (*core::ptr::addr_of_mut!(FRAME_BITMAP)).iter_mut() {
                *word = 0;
            }

            for i in 0..profile.usable_region_count {
                let r = profile.usable_regions[i];
                let start = core::cmp::max(r.base, 0x10_0000);
                let end = r.base.saturating_add(r.length);
                if end <= start {
                    continue;
                }

                let first_page = ((start + PAGE_SIZE - 1) / PAGE_SIZE) as usize;
                let last_page = (end / PAGE_SIZE) as usize;

                for page in first_page..last_page {
                    let word = page / 64;
                    if word >= BITMAP_WORDS {
                        break;
                    }
                    let bit = page % 64;
                    FRAME_BITMAP[word] |= 1u64 << bit;
                    free_frames += 1;
                    if page > max_frame_idx {
                        max_frame_idx = page;
                    }
                }
            }
        }

        Self {
            total_frames: free_frames,
            free_frames,
            max_frame_idx,
        }
    }

    pub fn alloc_frame(&mut self) -> Option<u64> {
        let max_word = (self.max_frame_idx / 64) + 1;
        unsafe {
            for word in 0..core::cmp::min(max_word, BITMAP_WORDS) {
                let val = FRAME_BITMAP[word];
                if val != 0 {
                    let bit = val.trailing_zeros() as usize;
                    FRAME_BITMAP[word] &= !(1u64 << bit);
                    self.free_frames -= 1;
                    let page_idx = (word * 64) + bit;
                    return Some((page_idx as u64) * PAGE_SIZE);
                }
            }
        }
        None
    }

    #[allow(dead_code)]
    pub fn free_frame(&mut self, phys_addr: u64) {
        let page = (phys_addr / PAGE_SIZE) as usize;
        let word = page / 64;
        if word < BITMAP_WORDS {
            let bit = page % 64;
            unsafe {
                if (FRAME_BITMAP[word] & (1u64 << bit)) == 0 {
                    FRAME_BITMAP[word] |= 1u64 << bit;
                    self.free_frames += 1;
                }
            }
        }
    }
}

pub enum AdaptiveMemoryManager {
    Embedded(BumpPoolAllocator),
    Compute(BitmapFrameAllocator),
}

impl AdaptiveMemoryManager {
    pub fn init(profile: &HardwareProfile) -> Self {
        match profile.boot_mode {
            BootMode::Embedded => Self::Embedded(BumpPoolAllocator::new(profile)),
            BootMode::ComputeStandard | BootMode::ComputeFullParallel => {
                Self::Compute(BitmapFrameAllocator::new(profile))
            }
        }
    }

    #[allow(dead_code)]
    pub fn allocator_name(&self) -> &'static str {
        match self {
            Self::Embedded(_) => "Embedded Bump-Pool Allocator (Zero-Bitmap)",
            Self::Compute(_) => "Compute 4 KiB Bitmap Frame Allocator",
        }
    }

    pub fn alloc_frame(&mut self) -> Option<u64> {
        match self {
            Self::Embedded(a) => a.alloc_frame(),
            Self::Compute(a) => a.alloc_frame(),
        }
    }

    #[allow(dead_code)]
    pub fn free_frame(&mut self, phys_addr: u64) -> bool {
        match self {
            Self::Embedded(_) => false,
            Self::Compute(a) => {
                a.free_frame(phys_addr);
                true
            }
        }
    }

    pub fn stats(&self) -> (u64, u64) {
        match self {
            Self::Embedded(a) => (a.free_frames(), a.total_frames),
            Self::Compute(a) => (a.free_frames, a.total_frames),
        }
    }
}
