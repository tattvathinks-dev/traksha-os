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

/// x86_64 4-level paging indices extracted from a canonical 48-bit virtual address.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PageIndices {
    pub pml4: u16,
    pub pdpt: u16,
    pub pd: u16,
    pub pt: u16,
    pub offset: u16,
}

/// Returns `true` if `va` is a valid 48-bit sign-extended canonical x86_64 address.
pub fn is_canonical_va(va: u64) -> bool {
    let sign = (va >> 47) & 1;
    let upper = va >> 48;
    if sign == 0 { upper == 0 } else { upper == 0xFFFF }
}

/// Splits a canonical virtual address into `(pml4, pdpt, pd, pt, offset)`.
pub fn decode_va_indices(va: u64) -> Option<PageIndices> {
    if !is_canonical_va(va) {
        return None;
    }
    Some(PageIndices {
        pml4: ((va >> 39) & 0x1FF) as u16,
        pdpt: ((va >> 30) & 0x1FF) as u16,
        pd: ((va >> 21) & 0x1FF) as u16,
        pt: ((va >> 12) & 0x1FF) as u16,
        offset: (va & 0xFFF) as u16,
    })
}

/// Enforces hardware `W^X` policy on a PTE: a present page cannot be both writable and executable.
pub fn pte_is_wx_safe(pte: u64) -> bool {
    let present = (pte & 1) != 0;
    if !present {
        return true;
    }
    let writable = (pte & (1 << 1)) != 0;
    let no_exec = (pte & (1u64 << 63)) != 0;
    !(writable && !no_exec)
}

/// Self-test for canonical 48-bit VA guard, 4-level index decoding & hardware PTE W^X policy.
pub fn paging_abi_self_test() -> bool {
    let ok_user = decode_va_indices(0x0000_0000_0040_1234)
        .map(|i| i.pml4 == 0 && i.pdpt == 0 && i.pd == 2 && i.pt == 1 && i.offset == 0x234)
        .unwrap_or(false);

    let ok_kern = decode_va_indices(0xFFFF_8000_0000_0000)
        .map(|i| i.pml4 == 256 && i.pdpt == 0 && i.pd == 0 && i.pt == 0 && i.offset == 0)
        .unwrap_or(false);

    // Non-canonical hole address must be rejected
    let ok_hole = decode_va_indices(0x0001_0000_0000_0000).is_none()
        && decode_va_indices(0xFFFE_0000_0000_0000).is_none();

    // W^X checks: RO+Exec OK, RW+NX OK, not-present OK, RW+Exec REJECTED
    let ok_wx = pte_is_wx_safe(0x01)
        && pte_is_wx_safe((1u64 << 63) | 0x03)
        && pte_is_wx_safe(0x02)
        && !pte_is_wx_safe(0x03);

    ok_user && ok_kern && ok_hole && ok_wx
}

/// Validates a user-space mapping span: page-aligned, non-overflowing, canonical, and W^X-safe.
pub fn validate_user_map_span(va: u64, bytes: u64, pte_flags: u64) -> bool {
    if va == 0 || !tsos_identity::is_page_aligned_u64(va) || !tsos_identity::is_page_aligned_u64(bytes) {
        return false;
    }
    let Some(span) = tsos_identity::AddrSpan::new(va, bytes) else {
        return false;
    };
    let Some(end) = span.end() else {
        return false;
    };
    // Canonical lower-half user VA check (both start and last byte).
    decode_va_indices(va).is_some()
        && decode_va_indices(end - 1).is_some()
        && va < 0x0000_8000_0000_0000
        && end <= 0x0000_8000_0000_0000
        && pte_is_wx_safe(pte_flags)
}

/// Self-test proving `memory.rs` combines `tsos_identity` span/align guards with W^X checks.
pub fn mem_span_wx_wired_self_test() -> bool {
    let ro_exec = 0x01u64;
    let rw_nx = (1u64 << 63) | 0x03u64;
    let rw_exec = 0x03u64;
    validate_user_map_span(0x0040_0000, 0x2000, ro_exec)
        && validate_user_map_span(0x0040_0000, 0x2000, rw_nx)
        && !validate_user_map_span(0x0040_0000, 0x2000, rw_exec) // W+X forbidden
        && !validate_user_map_span(0x0040_0001, 0x1000, ro_exec) // unaligned
        && !validate_user_map_span(0xFFFF_8000_0000_0000, 0x1000, rw_nx) // kernel VA
}
