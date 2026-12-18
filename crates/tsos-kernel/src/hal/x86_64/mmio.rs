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
    let page_off = phys & 0xFFF;
    let phys_aligned = phys & !0xFFF;
    let total_pages = ((page_off as usize + size) + 0xFFF) / 0x1000;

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
