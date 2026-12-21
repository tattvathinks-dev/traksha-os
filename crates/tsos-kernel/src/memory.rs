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


/// Per-process user virtual address-space descriptor enforcing W^X and non-overlapping regions.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct UserAddrSpace {
    pub cr3_phys: u64,
    pub code_base: u64,
    pub code_len: u64,
    pub heap_base: u64,
    pub heap_brk: u64,
    pub heap_limit: u64,
    pub stack_top: u64,
}

#[allow(dead_code)]
impl UserAddrSpace {
    pub const fn new(
        cr3_phys: u64,
        code_base: u64,
        code_len: u64,
        heap_base: u64,
        heap_limit: u64,
        stack_top: u64,
    ) -> Self {
        Self {
            cr3_phys,
            code_base,
            code_len,
            heap_base,
            heap_brk: heap_base,
            heap_limit,
            stack_top,
        }
    }

    /// Validates alignment, CR3 page alignment, W^X flags, and non-overlapping user regions.
    pub fn validate_layout(&self) -> bool {
        let ro_exec = 0x01u64;
        let rw_nx = (1u64 << 63) | 0x03u64;
        if self.cr3_phys == 0 || !tsos_identity::is_page_aligned_u64(self.cr3_phys) {
            return false;
        }
        if !validate_user_map_span(self.code_base, self.code_len, ro_exec) {
            return false;
        }
        let Some(code_end) = self.code_base.checked_add(self.code_len) else {
            return false;
        };
        if self.heap_base < code_end || self.heap_limit <= self.heap_base {
            return false;
        }
        if self.heap_brk < self.heap_base || self.heap_brk > self.heap_limit {
            return false;
        }
        let heap_span = self.heap_limit - self.heap_base;
        if !validate_user_map_span(self.heap_base, heap_span, rw_nx) {
            return false;
        }
        // Require at least one guard page between heap_limit and stack_top.
        let Some(guard_end) = self.heap_limit.checked_add(PAGE_SIZE) else {
            return false;
        };
        self.stack_top > guard_end
            && tsos_identity::is_page_aligned_u64(self.stack_top)
            && self.stack_top < 0x0000_8000_0000_0000
    }

    /// Advances the process heap break by a page-aligned `delta`; returns the previous break.
    pub fn grow_heap(&mut self, delta: u64) -> Option<u64> {
        if delta == 0 || !tsos_identity::is_page_aligned_u64(delta) {
            return None;
        }
        let next = self.heap_brk.checked_add(delta)?;
        if next > self.heap_limit {
            return None;
        }
        let rw_nx = (1u64 << 63) | 0x03u64;
        if !validate_user_map_span(self.heap_brk, delta, rw_nx) {
            return None;
        }
        let old = self.heap_brk;
        self.heap_brk = next;
        Some(old)
    }
}

/// Merge-ready self-test for `UserAddrSpace` layout validation and checked heap growth.
#[allow(dead_code)]
pub fn mem_user_addr_space_self_test() -> bool {
    let mut aspace = UserAddrSpace::new(
        0x0020_0000,
        0x0040_0000,
        0x2000,
        0x0060_0000,
        0x0060_4000,
        0x0080_0000,
    );
    let ok_layout = aspace.validate_layout();
    let ok_g1 = aspace.grow_heap(0x2000) == Some(0x0060_0000) && aspace.heap_brk == 0x0060_2000;
    let ok_unaligned = aspace.grow_heap(0x123).is_none();
    let ok_overflow = aspace.grow_heap(0x3000).is_none();
    let ok_g2 = aspace.grow_heap(0x2000) == Some(0x0060_2000) && aspace.heap_brk == 0x0060_4000;
    let ok_full = aspace.grow_heap(0x1000).is_none();
    let bad_cr3 = !UserAddrSpace::new(0x1234, 0x0040_0000, 0x2000, 0x0060_0000, 0x0060_4000, 0x0080_0000).validate_layout();
    let bad_overlap = !UserAddrSpace::new(0x0020_0000, 0x0040_0000, 0x2000, 0x0040_1000, 0x0060_0000, 0x0080_0000).validate_layout();
    ok_layout && ok_g1 && ok_unaligned && ok_overflow && ok_g2 && ok_full && bad_cr3 && bad_overlap
}


/// Validated 4-level x86_64 page-table walk plan for a user-space virtual address.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PageTableWalkPlan {
    pub va: u64,
    pub indices: PageIndices,
    pub page_aligned: bool,
    pub pte_flags: u64,
}

/// Validates a user-space canonical VA (`< 0x0000_8000_0000_0000`), enforces W^X safety
/// on `pte_flags`, and decodes the 4-level page-table indices.
pub fn plan_user_pt_walk(va: u64, pte_flags: u64) -> Option<PageTableWalkPlan> {
    if !is_canonical_va(va) || va >= 0x0000_8000_0000_0000 || !pte_is_wx_safe(pte_flags) {
        return None;
    }
    let indices = decode_va_indices(va)?;
    Some(PageTableWalkPlan {
        va,
        indices,
        page_aligned: (va & (PAGE_SIZE - 1)) == 0,
        pte_flags,
    })
}

pub fn mem_pt_walk_plan_self_test() -> bool {
    // Valid user-space read+write+NX page (P=1, RW=1, U=1, NX=1<<63)
    let rw_nx = (1u64 << 63) | 0x7;
    // Valid user-space read+exec page (P=1, U=1, RW=0, NX=0)
    let rx = 0x5;
    // Forbidden W+X page (P=1, RW=1, U=1, NX=0)
    let wx = 0x7;
    let Some(p1) = plan_user_pt_walk(0x0000_0000_0040_1000, rw_nx) else { return false; };
    let Some(p2) = plan_user_pt_walk(0x0000_0000_0040_1020, rx) else { return false; };
    let bad_wx = plan_user_pt_walk(0x0000_0000_0040_1000, wx).is_none();
    let bad_kern = plan_user_pt_walk(0xFFFF_8000_0000_1000, rw_nx).is_none();
    let bad_noncanon = plan_user_pt_walk(0x0001_0000_0000_0000, rw_nx).is_none();
    p1.page_aligned && !p2.page_aligned && bad_wx && bad_kern && bad_noncanon
}


/// Computes the ceiling count of 4 KiB physical page frames needed for `len` bytes.
/// Returns `Some(0)` for zero bytes and `None` on `u64` overflow.
pub fn frame_count_for_bytes(len: u64) -> Option<u64> {
    if len == 0 {
        return Some(0);
    }
    let rounded = len.checked_add(PAGE_SIZE - 1)?;
    Some(rounded / PAGE_SIZE)
}

pub fn mem_frame_count_self_test() -> bool {
    frame_count_for_bytes(0) == Some(0)
        && frame_count_for_bytes(1) == Some(1)
        && frame_count_for_bytes(4096) == Some(1)
        && frame_count_for_bytes(4097) == Some(2)
        && frame_count_for_bytes(u64::MAX).is_none()
}


/// Returns `true` when physical or virtual address `addr` is 4 KiB page-aligned.
pub fn mem_is_page_aligned_addr(addr: u64) -> bool {
    (addr & 0xFFF) == 0
}

pub fn mem_page_align_self_test() -> bool {
    mem_is_page_aligned_addr(0)
        && mem_is_page_aligned_addr(0x1000)
        && mem_is_page_aligned_addr(0xFFFF_8000_0000_0000)
        && !mem_is_page_aligned_addr(0x1001)
        && !mem_is_page_aligned_addr(0xFFF)
}


/// Converts a byte count to whole mebibytes (MiB) rounding down.
pub fn mem_bytes_to_mib_floor(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

pub fn mem_bytes_mib_self_test() -> bool {
    mem_bytes_to_mib_floor(0) == 0
        && mem_bytes_to_mib_floor(1024 * 1024 - 1) == 0
        && mem_bytes_to_mib_floor(1024 * 1024) == 1
        && mem_bytes_to_mib_floor(512 * 1024 * 1024) == 512
}


/// Returns the number of 4 KiB pages required to cover `bytes` (ceiling, overflow-safe).
pub fn mem_pages_for_bytes_ceil(bytes: usize) -> usize {
    bytes.div_ceil(4096)
}

pub fn mem_pages_ceil_self_test() -> bool {
    mem_pages_for_bytes_ceil(0) == 0
        && mem_pages_for_bytes_ceil(1) == 1
        && mem_pages_for_bytes_ceil(4096) == 1
        && mem_pages_for_bytes_ceil(4097) == 2
        && mem_pages_for_bytes_ceil(usize::MAX) == (usize::MAX / 4096) + 1
}
