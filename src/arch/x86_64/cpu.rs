//! CPU talimatlari: port I/O, rdtsc, hlt, cpuid, IRQ bayragi, spin-lock.
//! Port islemleri `asm!` ile volatile — derleyici siralamayi bozmaz.

use core::arch::asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

#[inline(always)]
pub unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value,
         options(nomem, nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    asm!("in al, dx", out("al") v, in("dx") port,
         options(nomem, nostack, preserves_flags));
    v
}

#[inline(always)]
pub unsafe fn outw(port: u16, value: u16) {
    asm!("out dx, ax", in("dx") port, in("ax") value,
         options(nomem, nostack, preserves_flags));
}

/// Eski donanim icin port-yazimi sonrasi kisa gecikme (PIC gibi).
#[inline(always)]
pub unsafe fn outb_wait(port: u16, value: u8) {
    outb(port, value);
    asm!("out 0x80, al", in("al") 0u8, options(nomem, nostack, preserves_flags));
}

#[inline(always)]
pub fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe { asm!("rdtsc", out("eax") lo, out("edx") hi,
                  options(nostack, preserves_flags)) };
    ((hi as u64) << 32) | lo as u64
}

#[inline(always)]
pub fn hlt() {
    unsafe { asm!("hlt", options(nomem, nostack)) };
}

#[inline(always)]
pub fn halt_loop() -> ! {
    loop {
        hlt();
    }
}

#[inline(always)]
pub fn disable_irq() {
    unsafe { asm!("cli", options(nomem, nostack)) };
}

#[inline(always)]
pub fn enable_irq() {
    unsafe { asm!("sti", options(nomem, nostack)) };
}

/// rflags'i oku (IRQ durumunu kaydetmek icin)
#[inline(always)]
pub fn save_flags() -> usize {
    let f: usize;
    unsafe { asm!("pushfq; pop {}", out(reg) f, options(nomem, preserves_flags)) };
    f
}

#[inline(always)]
pub fn restore_flags(f: usize) {
    unsafe { asm!("push {}; popfq", in(reg) f, options(nomem, preserves_flags)) };
}

#[inline(always)]
pub fn cr4_read() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr4", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v
}

#[inline(always)]
pub unsafe fn cr4_write(v: u64) {
    asm!("mov cr4, {}", in(reg) v, options(nostack, preserves_flags));
}

#[inline(always)]
pub unsafe fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi,
         options(nomem, nostack, preserves_flags));
    ((hi as u64) << 32) | lo as u64
}

#[inline(always)]
pub unsafe fn wrmsr(msr: u32, value: u64) {
    asm!("wrmsr", in("ecx") msr, in("eax") value as u32,
         in("edx") (value >> 32) as u32,
         options(nomem, nostack, preserves_flags));
}

/// cpuid yiginı: donduren (eax, ebx, ecx, edx)
pub fn cpuid(leaf: u32, ecx: u32) -> (u32, u32, u32, u32) {
    // rbx LLVM tarafindan rezerve — asm icinde koruyup disari register'a kopyala
    let (a, b, c, d): (u32, u32, u32, u32);
    unsafe {
        asm!(
            "push rbx",
            "cpuid",
            "mov {b:e}, ebx",
            "pop rbx",
            b = out(reg) b,
            inlateout("eax") leaf => a,
            inlateout("ecx") ecx => c,
            lateout("edx") d,
            options(preserves_flags)
        );
    }
    (a, b, c, d)
}

/// islemci marka stringi (leaf 0x8000_0002..=4), NUL öncesi kadar
pub fn cpu_brand() -> ([u8; 48], usize) {
    let mut buf = [0u8; 48];
    let mut len = 0usize;
    for i in 0..3u32 {
        let (a, b, c, d) = cpuid(0x8000_0002 + i, 0);
        for w in [a, b, c, d] {
            buf[len..len + 4].copy_from_slice(&w.to_le_bytes());
            len += 4;
        }
    }
    if let Some(z) = buf.iter().position(|&b| b == 0) {
        len = z;
    }
    (buf, len)
}

// ---------------------------------------------------------------------------
// IRQ-guvenli spin-lock: kilitlerken IRQ kapatilir => ISR de ayni kilidi
// kullanabilir, olu kilit olmaz. Cache-satiri hizali (false sharing yok).
// ---------------------------------------------------------------------------

#[repr(C, align(64))]
pub struct SpinIrqSafe<T> {
    locked: AtomicBool,
    _pad: [u8; 62],
    data: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for SpinIrqSafe<T> {}
unsafe impl<T: Send> Sync for SpinIrqSafe<T> {}

pub struct SpinGuard<'a, T> {
    lock: &'a SpinIrqSafe<T>,
    flags: usize,
}

impl<T> SpinIrqSafe<T> {
    pub const fn new(v: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            _pad: [0; 62],
            data: UnsafeCell::new(v),
        }
    }

    #[inline]
    pub fn lock(&self) -> SpinGuard<'_, T> {
        let flags = save_flags();
        disable_irq();
        while self.locked.swap(true, Ordering::Acquire) {
            unsafe { asm!("pause", options(nomem, nostack)) };
        }
        SpinGuard { lock: self, flags }
    }

    /// Yalnizca IRQ kapalioldugundan emin olunan yerlerden (ISR icinden)
    #[inline]
    pub unsafe fn force_inner(&self) -> &mut T {
        core::hint::black_box(&mut *self.data.get())
    }
}

impl<'a, T> core::ops::Deref for SpinGuard<'a, T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        // Optimizasyon bariyeri: ayni adresten uretilen art arda & uretecleri
        // LLVM icin "noalias" kanitlanabilir olur; UnsafeCell iceren statiklerde
        // bu, yanlis CSE/hoisting'e yol acabilir. black_box pointer kimligini
        // optimizer icin opaklastirir.
        core::hint::black_box(unsafe { &*self.lock.data.get() })
    }
}

impl<'a, T> core::ops::DerefMut for SpinGuard<'a, T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        core::hint::black_box(unsafe { &mut *self.lock.data.get() })
    }
}

impl<'a, T> Drop for SpinGuard<'a, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
        restore_flags(self.flags);
    }
}
