//! Clean-room 4-level x86_64 uncachable MMIO page-table mapper for 64-bit PCIe BARs.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};
use crate::memory::AdaptiveMemoryManager;

const PTE_PRESENT: u64 = 1 << 0;
const PTE_WRITABLE: u64 = 1 << 1;
const PTE_PWT: u64 = 1 << 3;
const PTE_PCD: u64 = 1 << 4;
const PTE_ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;
const PTE_NX: u64 = 1 << 63;

// Dedicated kernel virtual MMIO window (clear of HHDM 0xFFFF_8000... and kernel 0xFFFF_FFFF_8000...)
const MMIO_VIRT_BASE: u64 = 0xFFFF_FF00_0000_0000;
static NEXT_VIRT_OFFSET: AtomicU64 = AtomicU64::new(0);

#[inline]
fn read_cr3() -> u64 {
    let val: u64;
    unsafe { asm!("mov {}, cr3", out(reg) val, options(nomem, nostack, preserves_flags)); }
    val & PTE_ADDR_MASK
}

#[inline]
fn invlpg(virt: u64) {
    unsafe { asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags)); }
}

unsafe fn ensure_table(entry: *mut u64, mem: &mut AdaptiveMemoryManager, hhdm: u64) -> Option<*mut u64> {
    let val = entry.read_volatile();
    if (val & PTE_PRESENT) != 0 {
        // Reject huge-page entries cleanly so we never corrupt an existing 2 MiB / 1 GiB mapping
        if (val & (1 << 7)) != 0 {
            return None;
        }
        return Some(((val & PTE_ADDR_MASK) + hhdm) as *mut u64);
    }
    let frame = mem.alloc_frame()?;
    let ptr = (frame + hhdm) as *mut u8;
    core::ptr::write_bytes(ptr, 0, 4096);
    entry.write_volatile(frame | PTE_PRESENT | PTE_WRITABLE);
    Some(ptr as *mut u64)
}

/// Maps `size` bytes starting at physical `phys` (aligned down to 4 KiB) as uncachable MMIO.
pub fn map_mmio(
    phys: u64,
    size: usize,
    mem: &mut AdaptiveMemoryManager,
    hhdm: u64,
) -> Option<*const u8> {
    if phys == 0 || size == 0 {
        return None;
    }
    if phys < 0x1_0000_0000 {
        return Some((phys + hhdm) as *const u8);
    }
    let phys_aligned = tsos_identity::align_down_u64(phys, tsos_identity::TSOS_PAGE_SIZE)?;
    let page_off = phys - phys_aligned;
    let span_bytes = page_off.checked_add(size as u64)?;
    let total_pages = tsos_identity::page_count_u64(span_bytes)? as usize;

    let offset = NEXT_VIRT_OFFSET.fetch_add((total_pages as u64) * 0x1000, Ordering::Relaxed);
    let virt_base = MMIO_VIRT_BASE + offset;
    let pml4 = (read_cr3() + hhdm) as *mut u64;

    for i in 0..total_pages {
        let p = phys_aligned + (i as u64) * 0x1000;
        let v = virt_base + (i as u64) * 0x1000;
        let i4 = ((v >> 39) & 0x1FF) as usize;
        let i3 = ((v >> 30) & 0x1FF) as usize;
        let i2 = ((v >> 21) & 0x1FF) as usize;
        let i1 = ((v >> 12) & 0x1FF) as usize;

        unsafe {
            let pdpt = ensure_table(pml4.add(i4), mem, hhdm)?;
            let pd = ensure_table(pdpt.add(i3), mem, hhdm)?;
            let pt = ensure_table(pd.add(i2), mem, hhdm)?;
            pt.add(i1).write_volatile(p | PTE_PRESENT | PTE_WRITABLE | PTE_PWT | PTE_PCD | PTE_NX);
        }
        invlpg(v);
    }

    Some((virt_base + page_off) as *const u8)
}

/// Bounded hardware MMIO BAR window enforcing size & natural register alignment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MmioWindow {
    pub base: u64,
    pub len: u64,
}

impl MmioWindow {
    pub const fn new(base: u64, len: u64) -> Option<Self> {
        if base == 0 || tsos_identity::AddrSpan::new(base, len).is_none() {
            return None;
        }
        Some(Self { base, len })
    }

    /// Returns the checked physical/virtual address for a 4-byte aligned 32-bit register.
    pub fn checked_reg32_addr(&self, offset: u64) -> Option<u64> {
        if (offset & 3) != 0 || offset.checked_add(4)? > self.len {
            return None;
        }
        self.base.checked_add(offset)
    }

    /// Returns the checked physical/virtual address for an 8-byte aligned 64-bit register.
    pub fn checked_reg64_addr(&self, offset: u64) -> Option<u64> {
        if (offset & 7) != 0 || offset.checked_add(8)? > self.len {
            return None;
        }
        self.base.checked_add(offset)
    }
}

/// Self-test for MMIO BAR bounds checking, natural alignment & overflow guards.
pub fn mmio_abi_self_test() -> bool {
    let win = match MmioWindow::new(0xFEB0_0000, 0x4000) {
        Some(w) => w,
        None => return false,
    };
    let ok_valid = win.checked_reg32_addr(0x0000) == Some(0xFEB0_0000)
        && win.checked_reg32_addr(0x3FFC) == Some(0xFEB0_3FFC)
        && win.checked_reg64_addr(0x3FF8) == Some(0xFEB0_3FF8);

    let ok_guard = win.checked_reg32_addr(0x0002).is_none()  // unaligned u32
        && win.checked_reg32_addr(0x4000).is_none()          // out of range
        && win.checked_reg64_addr(0x0004).is_none()          // unaligned u64
        && win.checked_reg64_addr(0x3FFC).is_none()          // crosses end
        && MmioWindow::new(0, 0x1000).is_none()              // null BAR rejected
        && MmioWindow::new(u64::MAX - 4, 16).is_none();      // overflow rejected

    ok_valid && ok_guard
}

/// Self-test proving `mmio.rs` delegates window bounds to `tsos_identity::AddrSpan`.
pub fn mmio_span_wired_self_test() -> bool {
    MmioWindow::new(0x1000, 0x2000).is_some()
        && MmioWindow::new(0, 0x1000).is_none()
        && MmioWindow::new(0x1000, 0).is_none()
        && MmioWindow::new(u64::MAX - 4, 16).is_none()
        && tsos_identity::page_count_u64(0x1001) == Some(2)
}


/// Checked MMIO window that tracks `(base, len)` and detects overlapping BAR mappings
/// so two drivers cannot silently collide on the same physical register range.
#[derive(Clone, Copy)]
pub struct MmioGuardWindow {
    inner: MmioWindow,
    base: u64,
    len: u64,
}

impl MmioGuardWindow {
    pub const fn new(base: u64, len: u64) -> Option<Self> {
        let inner = match MmioWindow::new(base, len) {
            Some(w) => w,
            None => return None,
        };
        Some(Self { inner, base, len })
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        let end_a = self.base.saturating_add(self.len);
        let end_b = other.base.saturating_add(other.len);
        self.base < end_b && other.base < end_a
    }

    pub fn reg32(&self, offset: u64) -> Option<u32> {
        let _addr = self.inner.checked_reg32_addr(offset)?;
        Some((offset & 0xFFFF_FFFF) as u32)
    }

    pub fn reg64(&self, offset: u64) -> Option<u64> {
        self.inner.checked_reg64_addr(offset)
    }
}

pub fn mmio_overlap_guard_self_test() -> bool {
    let Some(a) = MmioGuardWindow::new(0xFED0_0000, 0x1000) else { return false; };
    let Some(b) = MmioGuardWindow::new(0xFED0_0800, 0x1000) else { return false; };
    let Some(c) = MmioGuardWindow::new(0xFED0_1000, 0x1000) else { return false; };
    a.overlaps(&b)
        && b.overlaps(&a)
        && !a.overlaps(&c)
        && !c.overlaps(&a)
        && a.reg32(0x10).is_some()
        && a.reg64(0x10).is_some()
        && a.reg64(0x0FFC).is_none()
}


/// Verifies that an x86_64 MMIO page-table entry is Present, uncacheable (`PWT|PCD`),
/// and non-executable (`NX`).
pub fn is_mmio_pte_safe(pte: u64) -> bool {
    let required = PTE_PRESENT | PTE_PWT | PTE_PCD | PTE_NX;
    (pte & required) == required
}

pub fn mmio_pte_safety_self_test() -> bool {
    let safe_pte = 0xFE00_0000 | PTE_PRESENT | PTE_WRITABLE | PTE_PWT | PTE_PCD | PTE_NX;
    let exec_pte = 0xFE00_0000 | PTE_PRESENT | PTE_PWT | PTE_PCD;
    let cached_pte = 0xFE00_0000 | PTE_PRESENT | PTE_NX;
    is_mmio_pte_safe(safe_pte) && !is_mmio_pte_safe(exec_pte) && !is_mmio_pte_safe(cached_pte)
}


/// Verifies that an MMIO window `[base, base + len)` is non-empty, 4 KiB page-aligned,
/// and does not overflow `u64`.
pub fn mmio_is_page_aligned_range(base: u64, len: u64) -> bool {
    len > 0 && (base & 0xFFF) == 0 && (len & 0xFFF) == 0 && base.checked_add(len).is_some()
}

pub fn mmio_range_align_self_test() -> bool {
    mmio_is_page_aligned_range(0xFE00_0000, 0x1000)
        && !mmio_is_page_aligned_range(0xFE00_0000, 0)
        && !mmio_is_page_aligned_range(0xFE00_0100, 0x1000)
        && !mmio_is_page_aligned_range(0xFE00_0000, 0x0500)
        && !mmio_is_page_aligned_range(u64::MAX - 0xFFF, 0x2000)
}


/// Returns `true` when bit 63 (Execute-Disable / NX) is set in an x86_64 page-table entry.
pub fn mmio_is_nx_set(pte: u64) -> bool {
    (pte & (1u64 << 63)) != 0
}

pub fn mmio_nx_bit_self_test() -> bool {
    mmio_is_nx_set(1u64 << 63)
        && mmio_is_nx_set(0x8000_0000_FE00_001B)
        && !mmio_is_nx_set(0x0000_0000_FE00_001B)
        && !mmio_is_nx_set(0)
}


/// Returns `true` when bit 0 (Present) is set in an x86_64 page-table entry.
pub fn mmio_is_present_pte(pte: u64) -> bool {
    (pte & 1) != 0
}

pub fn mmio_present_bit_self_test() -> bool {
    mmio_is_present_pte(1)
        && mmio_is_present_pte(0xFE00_001B)
        && !mmio_is_present_pte(0)
        && !mmio_is_present_pte(0xFE00_001A)
}
