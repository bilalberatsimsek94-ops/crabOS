//! 8254 PIT — 1000 Hz sistem tik sinyali (preemptive zamanlayici).

use super::cpu::{outb_wait, outb};

pub static mut TICKS: u64 = 0;

/// Hz cinsinden frekans
pub fn init(hz: u32) {
    const PIT_BASE: u32 = 1_193_182;
    let divisor = (PIT_BASE / hz).max(1).min(0xFFFF) as u16;
    unsafe {
        outb_wait(0x43, 0x36); // ch0, lo/hi, square wave, binary
        outb_wait(0x40, divisor as u8);
        outb(0x40, (divisor >> 8) as u8);
    }
}

#[inline]
pub fn ticks() -> u64 {
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(TICKS)) }
}

/// ISR tarafindan tik sayacini artir
#[inline]
pub fn tick() {
    unsafe {
        let p = core::ptr::addr_of_mut!(TICKS);
        core::ptr::write_volatile(p, core::ptr::read_volatile(p) + 1);
    }
}

/// Yaklasik Hz (boot zamaninda TSC kalibrasyonu icin) — PIT ch2/gate yolu
/// yerine sabit deger: QEMU PIT tam 1.193182 MHz'ten calisir.
pub const FREQUENCY_HZ: u32 = 1000;
