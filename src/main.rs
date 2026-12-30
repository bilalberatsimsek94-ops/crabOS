//! crabOS — saf Rust x86_64 cekirdegi (Multiboot v1, harici crate yok).

#![no_std]
#![no_main]
#![allow(internal_features)]

extern crate alloc;

#[macro_use]
pub mod console;
pub mod arch {
    pub mod x86_64 {
        pub mod boot;
        pub mod cpu;
        pub mod gdt;
        pub mod idt;
        pub mod keyboard;
        pub mod pit;
        pub mod rtc;
        pub mod serial;
        pub mod vga;
    }
}
pub mod mem {
    pub mod heap;
    pub mod phys;
}
pub mod fs;
pub mod shell;
pub mod task;

use arch::x86_64::{boot, cpu, gdt, idt, keyboard, pit, rtc, serial};
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

pub static CI_MODE: AtomicBool = AtomicBool::new(false);
/// QEMU isa-debug-exit portu (run scripti 0x500, iosize=4 ile acar)
pub const DEBUG_EXIT_PORT: u16 = 0x500;
pub const EXIT_SUCCESS: u8 = 0x10; // qemu cikis kodu (0x10<<1)|1 = 33
pub const EXIT_FAILURE: u8 = 0x11; // => 35

/// QEMU'yu temiz kapat (isa-debug-exit yoksa sessizce yok sayilir).
pub fn qemu_shutdown(code: u8) -> ! {
    unsafe {
        // isa-debug-exit cihaz KENDI kaydirir: host exit = (yazilan << 1) | 1
        cpu::outb(DEBUG_EXIT_PORT, code);
        // alternatif: ACPI güç kapama (i440fx / piix4)
        cpu::outw(0xB004, 0x2000);
        cpu::outw(0xB001, 0x2000);
    }
    cpu::halt_loop()
}

#[no_mangle]
pub fn kernel_main(info_phys: u64, magic: u32) -> ! {
    serial::Serial::init();
    kprintln_c!(0x0E, "crabOS v0.1 - saf Rust x86_64 cekirdegi (Multiboot v1)");

    if magic != boot::MEMORY_MAP_MAGIC {
        kprintln_c!(0x0C, "HATA: gecersiz multibook sihirbazi 0x{:08X}", magic);
        cpu::halt_loop();
    }

    // GDT/TSS + PIC + IDT
    gdt::init(0);
    idt::pic_remap(0xFC, 0xFF); // yalnizca PIT(0) + klavye(1) acik
    idt::init();
    // CR4.PGE: global sayfa etki alani (boot 2MiB map GLOBAL bitli)
    unsafe { cpu::cr4_write(cpu::cr4_read() | 0x80) };

    let info = unsafe { boot::MultibootInfo::new(info_phys) };

    // CPU bilgisi
    let (brand, blen) = cpu::cpu_brand();
    let brand_str = core::str::from_utf8(&brand[..blen]).unwrap_or("x86_64");
    kprintln!("CPU: {}", brand_str.trim());
    let t0 = cpu::rdtsc();

    // Bellek haritasi + fiziksel ayirici
    unsafe { mem::phys::init(&info) };
    let total_mb = mem::phys::managed_frames() * mem::phys::PAGE / (1024 * 1024);
    let free_mb = mem::phys::free_frames_count() * mem::phys::PAGE / (1024 * 1024);
    kprintln!("RAM: ~{} MiB yonetilen, {} MiB bos (< 1GiB identity map)", total_mb, free_mb);
    if let Some(mm) = info.mmap() {
        for e in mm.take(8) {
            kprintln!("  mmap: [{:#010X} +{:#08X}] tip={}", e.base, e.len, e.kind);
        }
    }

    // Komut satiri
    let cmdline = info.cmdline().unwrap_or("");
    if cmdline.contains("ci") {
        CI_MODE.store(true, Ordering::Relaxed);
        kprintln!("mod: CI (otomatik test + kapanis)");
    }

    // Saat
    if let Some(dt) = rtc::read() {
        kprintln!("RTC: {:04}-{:02}-{:02} {:02}:{:02}:{:02}", dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second);
    }

    // ---- RAMFS: /etc /boot /proc + multiboot modulleri (/initrd) ----
    fs::init(cmdline);
    let mods = info.modules();
    if !mods.is_empty() {
        kprintln!("multiboot: {} modul bulundu /boot'a baglaniyor", mods.len());
    }
    fs::mount_modules(&mods);

    // ---- Faz A: IRQ'suz senkron testler + benchmark ----
    shell::run_boot_tests();
    shell::run_bench(t0);

    // ---- Faz B: gorev dunyasi ----
    task::init_idle();
    pit::init(pit::FREQUENCY_HZ);
    cpu::enable_irq();
    // kisa isinma: PIT calisiyor mu diye 50 tik bekle
    let mut spin_ticks = 0u64;
    let cal0 = cpu::rdtsc();
    while pit::ticks() < 50 && cpu::rdtsc() - cal0 < 400_000_000 {
        spin_ticks += 1;
    }
    let _ = spin_ticks;
    if pit::ticks() == 0 {
        kprintln_c!(0x0C, "PIT/IRQ0 calismiyor - kapanis");
        if CI_MODE.load(Ordering::Relaxed) {
            qemu_shutdown(EXIT_FAILURE);
        }
    }

    task::spawn("busy", task_busy);
    task::spawn("ticker", task_ticker);
    task::spawn("autotest", shell::autotest_task);
    let shell_id = task::spawn("shell", shell::shell_task);

    kprintln!("gorevler: busy, ticker, autotest, shell - kabuk icin 'help'\r");
    task::enter_tasks(shell_id)
}

/// sonsuz is yapan gorev: preemptive zamanlamanin kaniti.
/// BILEREK hic uyumaz/zamanlayici cagirmaz: tek cikis yolu PIT preempt'idir.
fn task_busy() {
    let mut x: u64 = 0x1234_5678;
    loop {
        for _ in 0..4096 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        }
        // sonuc shell `busy` komutuyla gorulebilir
        // volatile: sonsuz dongude DCE/hoisting'e karsi garantili gozlemlenebilir yan etki
        unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!(crate::BUSY_LAST), x) };
    }
}

pub static mut BUSY_LAST: u64 = 0;

/// 1 saniyede bir kalp atisi
fn task_ticker() {
    let mut beat: u64 = 0;
    loop {
        crate::task::sleep(1000);
        beat += 1;
        // Kalp atisi YALNIZ CI loglarina: interaktif modda kabuk istemi/
        // girisiyle satir yarisi olurdu (ikinci yazar = bozulan prompt).
        if crate::CI_MODE.load(core::sync::atomic::Ordering::Relaxed) {
            let t = pit::ticks();
            console::write_fmt(format_args!("\r[{:>6} ms] atik #{}\r", t, beat), 0x08);
        }
    }
}

pub static ISR32: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static ISR33: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static ISROTH: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static LAST_VEC: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Assembler ortak yolundan gelen tek interrupt girisi. Yeni rsp doner.
#[no_mangle]
pub fn kernel_interrupt(frame: &mut idt::InterruptFrame) -> *const u8 {
    let v = frame.vector;
    LAST_VEC.store(v, Ordering::Relaxed);
    match v {
        32 => {
            ISR32.fetch_add(1, Ordering::Relaxed);
            idt::end_of_interrupt(v);
            task::timer_tick(frame)
        }
        48 => task::voluntary_switch(frame),
        33 => {
            ISR33.fetch_add(1, Ordering::Relaxed);
            let code = unsafe { cpu::inb(0x60) };
            keyboard::handle_scancode(code);
            idt::end_of_interrupt(v);
            frame as *mut _ as *const u8
        }
        v if v < 32 => {
            // CPU exception: dump + durdur
            let name = idt::EXCEPTION_NAMES[v as usize];
            kprintln_c!(0x0C, "\nPANIK: istisna '{}' vec={} err={:#x} rip={:#x} rflags={:#x}",
                name, v, frame.error_code, frame.rip, frame.rflags);
            kprintln_c!(0x0C, "  frame: cs={:#x} rflags={:#x} rsp_slot={:#x} ss_slot={:#x} &frame={:#x}",
                frame.cs, frame.rflags, frame.rsp, frame.ss, frame as *const _ as usize);
            // CPU exception cercevesinin ustunden (ret adresleri/onlar) tarama yok;
            // bunun yerine exception-rip civari kod baytlari:
            let p = frame.rip as *const u8;
            let mut hex = [0u8; 3 * 12 + 1];
            for k in 0..12 {
                let b = unsafe { p.sub(11 - k).read_volatile() };
                hex[k * 3] = b"0123456789abcdef"[(b >> 4) as usize];
                hex[k * 3 + 1] = b"0123456789abcdef"[(b & 0xF) as usize];
                hex[k * 3 + 2] = b' ';
            }
            kprintln_c!(0x0C, "  code@rip-12: {}", core::str::from_utf8(&hex[..36]).unwrap_or("?"));
            if v == 14 {
                let cr2: u64;
                unsafe { core::arch::asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack)) };
                kprintln_c!(0x0C, "  #PF cr2={:#x}", cr2);
            }
            if CI_MODE.load(Ordering::Relaxed) {
                qemu_shutdown(EXIT_FAILURE);
            }
            cpu::halt_loop()
        }
        _ => {
            ISROTH.fetch_add(1, Ordering::Relaxed);
            idt::end_of_interrupt(v);
            frame as *mut _ as *const u8
        }
    }
}

/// Teshis: canli IDTR'yi oku, vektor-32 kapisi ile stub adresini dogrula.
pub fn probe_idt() {
    extern "C" {
        static stub_table: [u64; 48];
    }
    #[repr(C, packed)]
    struct Ptr { limit: u16, base: u64 }
    let mut p = Ptr { limit: 0, base: 0 };
    unsafe {
        core::arch::asm!("sidt ({})", in(reg) &mut p as *mut Ptr, options(nostack, preserves_flags, att_syntax));
    }
    let (limit, base) = (p.limit, p.base);
    kprintln!("IDTR: base={:#x} limit={:#x}", base, limit);
    if base != 0 && limit >= 48 * 16 {
        unsafe {
            let g = (base + 32 * 16) as *const u64;
            let lo = core::ptr::read_volatile(g);
            let hi = core::ptr::read_volatile(g.add(1));
            let off = (lo & 0xFFFF) | ((lo >> 32) & 0xFFFF0000) | (hi << 32);
            let sel = (lo >> 16) & 0xFFFF;
            let attr = (lo >> 40) & 0xFF;
            kprintln!("vec32 kapi: off={:#x} sel={:#x} attr={:#x} | stub_table[32]={:#x}",
                off, sel, attr, stub_table[32]);
        }
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    match info.location() {
        Some(loc) => kprintln_c!(0x0C, "\nPANIK {}:{}:{} - {}", loc.file(), loc.line(), loc.column(), info.message()),
        None => kprintln_c!(0x0C, "\nPANIK - {}", info.message()),
    }
    if CI_MODE.load(Ordering::Relaxed) {
        qemu_shutdown(EXIT_FAILURE);
    }
    cpu::halt_loop()
}
