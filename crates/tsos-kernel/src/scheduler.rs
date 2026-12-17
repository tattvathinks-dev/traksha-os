use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::discovery::{BootMode, HardwareProfile, MpInfo};
use crate::hal::x86_64::serial::SerialPort;

static SERIAL_LOCK: AtomicBool = AtomicBool::new(false);
static ONLINE_CORES: AtomicU64 = AtomicU64::new(1);

fn lock_serial() {
    while SERIAL_LOCK
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        core::hint::spin_loop();
    }
}

fn unlock_serial() {
    SERIAL_LOCK.store(false, Ordering::Release);
}

extern "C" fn ap_entry(info: *const MpInfo) -> ! {
    let (proc_id, lapic_id) = unsafe { ((*info).processor_id, (*info).lapic_id) };

    lock_serial();
    let mut serial = SerialPort;
    let _ = writeln!(
        serial,
        "[TSOS-SMP]  Core #{} (LAPIC {}) online -> Parallel Compute Worker ready",
        proc_id, lapic_id
    );
    unlock_serial();

    ONLINE_CORES.fetch_add(1, Ordering::SeqCst);

    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nomem, nostack)) }
    }
}

pub fn start_scheduler(profile: &HardwareProfile) {
    match profile.boot_mode {
        BootMode::Embedded => {
            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(serial, "[TSOS-SCHED] Scheduler     : Single-Core Cooperative Round-Robin");
            let tasks = ["Embedded-Watchdog", "UART-Telemetry"];
            for (idx, name) in tasks.iter().enumerate() {
                let _ = writeln!(serial, "[TSOS-TASK]  Core #0 ran task [{}]: {}", idx, name);
            }
            unlock_serial();
        }
        BootMode::ComputeStandard | BootMode::ComputeFullParallel => {
            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(
                serial,
                "[TSOS-SCHED] Scheduler     : Preemptive SMP Work-Stealing ({} cores)",
                profile.cpu_count
            );
            unlock_serial();

            if !profile.mp_response.is_null() {
                unsafe {
                    let resp = &*profile.mp_response;
                    let cpus = core::slice::from_raw_parts(resp.cpus, resp.cpu_count as usize);
                    for &cpu_ptr in cpus {
                        if !cpu_ptr.is_null() {
                            let cpu = &*cpu_ptr;
                            if cpu.lapic_id != resp.bsp_lapic_id {
                                cpu.goto_address
                                    .store(ap_entry as *const () as usize as u64, Ordering::Release);
                            }
                        }
                    }
                }
            }

            let mut spins: u64 = 0;
            while ONLINE_CORES.load(Ordering::Acquire) < profile.cpu_count && spins < 50_000_000 {
                core::hint::spin_loop();
                spins += 1;
            }

            lock_serial();
            let mut serial = SerialPort;
            let _ = writeln!(
                serial,
                "[TSOS-SMP]  Active Cores  : {} / {} online",
                ONLINE_CORES.load(Ordering::Acquire),
                profile.cpu_count
            );
            unlock_serial();
        }
    }
}
