//! Serial/klavye kabugu, kendi kendine test (self-test) ve benchmark'lar.

use crate::arch::x86_64::{cpu, keyboard, pit, rtc, serial::SERIAL};
use crate::{qemu_shutdown, CI_MODE, EXIT_FAILURE, EXIT_SUCCESS};
use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

static TESTS_OK: AtomicBool = AtomicBool::new(true);

// ---------------------------------------------------------------------------
// Kabuk gorevi
// ---------------------------------------------------------------------------

pub fn shell_task() {
    // CI modunda kabuk gereksiz: autotest kapanisi beklenir (log kirlenmesin)
    if crate::CI_MODE.load(core::sync::atomic::Ordering::Relaxed) {
        loop {
            crate::task::sleep(100);
        }
    }
    // Boot ciktilari (faz A/B testlari) aksin; istem EN SON gelsin ki
    // imleç prompt'un ardinda kalsin ve eko dogru yere yazilsin.
    while pit::ticks() < 1100 {
        crate::task::sleep(50);
    }
    kprint!("\ncrabOS> ");
    let mut line: Vec<u8> = Vec::with_capacity(128);
    loop {
        let ch = match (keyboard::pop(), SERIAL.read_byte()) {
            (Some(c), _) => Some(c),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        match ch {
            Some(c) => {
                match c {
                    b'\n' | b'\r' => {
                        kprintln!("");
                        let cmd = core::str::from_utf8(&line).unwrap_or("").trim().to_owned();
                        line.clear();
                        if !cmd.is_empty() {
                            dispatch(&cmd);
                        }
                        kprint!("crabOS> ");
                    }
                    8 | 0x7F => {
                        if let Some(_) = line.pop() {
                            kprint!("\u{8} \u{8}"); // backspace-space-backspace
                        }
                    }
                    c if c >= 0x20 && c < 0x7F && line.len() < 120 => {
                        line.push(c);
                        let s = [c];
                        kprint!("{}", core::str::from_utf8(&s).unwrap_or(""));
                    }
                    _ => {}
                }
            }
            None => crate::task::sleep(2),
        }
    }
}

fn dispatch(cmd: &str) {
    let mut it = cmd.split_whitespace();
    match it.next().unwrap_or("") {
        "help" => {
            kprintln!("komutlar: help about mem heap tasks ps uptime date bench memtest test");
            kprintln!("           clear busy panic reboot exit");
            kprintln!("dosya  : ls cat write touch rm mkdir cd pwd df  (RAMFS + /proc)");
        }
        "about" => {
            kprintln!("crabOS - saf Rust, no_std, harici crate YOK (boot asm dahil global_asm).");
            kprintln!("Multiboot v1 -> long mode | 2MiB huge sayfa TLB | preemptive RR zamanlayici");
            kprintln!("16550 seri konsol | PS/2 klavye | PIT 1kHz | RTC | bitmap frame ayirici");
        }
        "mem" => {
            let mib = |f: usize| f * cpu_mib_num() / 1024; // MiB
            kprintln!("fiziksel: {} MiB yonetilen, {} MiB bos, {} MiB ayirilmis",
                mib(crate::mem::phys::managed_frames()),
                mib(crate::mem::phys::free_frames_count()),
                mib(crate::mem::phys::used_frames_count()));
        }
        "heap" => {
            let (used, peak, arena) = crate::mem::heap::stats();
            kprintln!("heap: kullanim {} KiB, tepe {} KiB, arena {} MiB",
                used / 1024, peak / 1024, arena / (1024 * 1024));
        }
        // ---------------- dosya sistemi (RAMFS) ----------------
        "ls" => {
            let target = it.next().unwrap_or(".");
            match crate::fs::list(target) {
                Ok(entries) => {
                    if entries.is_empty() {
                        kprintln!("(bos)");
                    }
                    for e in entries {
                        let name = core::str::from_utf8(&e.name).unwrap_or("?");
                        match e.kind {
                            crate::fs::Kind::Dir => kprintln!("  {:<26} <dizin>", name),
                            crate::fs::Kind::Dyn => kprintln!("  {:<26} <canli>", name),
                            _ => kprintln!("  {:<26} {}B", name, e.size),
                        }
                    }
                }
                Err(er) => kprintln_c!(0x0C, "ls: '{}': {}", target, crate::fs::errstr(er)),
            }
        }
        "cat" => {
            if it.clone().next().is_none() {
                kprintln!("kullanim: cat <yol> [<yol> ...]");
            }
            for p in it {
                match crate::fs::read(p) {
                    Ok(bytes) => {
                        // iceriği tek seferde bas (koddaki kaçışları bozma)
                        let s = String::from_utf8_lossy(&bytes);
                        kprint!("{}", s);
                        kprintln!("");
                    }
                    Err(er) => kprintln_c!(0x0C, "cat: '{}': {}", p, crate::fs::errstr(er)),
                }
            }
        }
        "write" => {
            // write <yol> <icerik...>
            let rest = cmd[cmd.find("write").unwrap() + 5..].trim_start();
            let sp = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (path, content) = rest.split_at(sp);
            if path.is_empty() {
                kprintln!("kullanim: write <yol> <icerik>");
            } else {
                let mut data = content.trim_start().as_bytes().to_vec();
                data.push(b'\n');
                match crate::fs::write(path, &data) {
                    Ok(_) => kprintln!("yazildi: {} ({}B)", path, data.len()),
                    Err(er) => kprintln_c!(0x0C, "write: {}", crate::fs::errstr(er)),
                }
            }
        }
        "touch" => match it.next() {
            Some(p) => match crate::fs::write(p, b"") {
                Ok(_) => kprintln!("olusturuldu/gencellendi: {}", p),
                Err(er) => kprintln_c!(0x0C, "touch: {}", crate::fs::errstr(er)),
            },
            None => kprintln!("kullanim: touch <yol>"),
        },
        "rm" => match it.next() {
            Some(p) => match crate::fs::remove(p) {
                Ok(()) => kprintln!("silindi: {}", p),
                Err(er) => kprintln_c!(0x0C, "rm: {}", crate::fs::errstr(er)),
            },
            None => kprintln!("kullanim: rm <yol>"),
        },
        "mkdir" => match it.next() {
            Some(p) => match crate::fs::mkdir(p) {
                Ok(_) => kprintln!("dizin olusturuldu: {}", p),
                Err(er) => kprintln_c!(0x0C, "mkdir: {}", crate::fs::errstr(er)),
            },
            None => kprintln!("kullanim: mkdir <yol>"),
        },
        "cd" => {
            let p = it.next().unwrap_or("/");
            if let Err(er) = crate::fs::cd(p) {
                kprintln_c!(0x0C, "cd: '{}': {}", p, crate::fs::errstr(er));
            }
        }
        "pwd" => {
            let s = String::from_utf8_lossy(&crate::fs::pwd()).into_owned();
            kprintln!("{}", s);
        }
        "df" => {
            let (bytes, live, total) = crate::fs::usage();
            let (used, _peak, _arena) = crate::mem::heap::stats();
            kprintln!("ramfs: {}B dosya verisi, {} aktif dugum / {} slot (kapasite 512)",
                bytes, live, total);
            kprintln!("(hepsi cekirdek yigininde: heap kullanimi {} KiB)", used / 1024);
        }
        "tasks" | "ps" => {
            kprintln!("{:<4} {:<10} {:<8}", "id", "ad", "durum");
            for (i, t) in crate::task::task_list().iter().enumerate() {
                if t.state != "free" {
                    kprintln!("{:<4} {:<10} {:<8}{}", i, t.name, t.state,
                        if crate::task::current_name() == t.name { "  <-- ben" } else { "" });
                }
            }
            kprintln!("baglam degistirme: {}", crate::task::switch_count());
        }
        "uptime" => {
            let t = pit::ticks();
            kprintln!("calisma suresi: {} ms ({} tik)", t, t);
        }
        "date" => match rtc::read() {
            Some(dt) => kprintln!("{}-{:02}-{:02} {:02}:{:02}:{:02}",
                dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second),
            None => kprintln!("RTC okunamadi"),
        },
        "sleepdiag" => {
            let t0 = pit::ticks();
            crate::task::sleep(30);
            let d = pit::ticks() - t0;
            kprintln!("sleepdiag: tik t0={} fark={} gorv={}", t0, d, crate::task::current_name());
            if d > 60 {
                kprintln_c!(0x0C, "CI sleep hatasi - kapanis");
                if crate::CI_MODE.load(Ordering::Relaxed) {
                    crate::qemu_shutdown(crate::EXIT_FAILURE);
                }
            }
        }
        "bench" => bench_memtest_bench(),
        "memtest" => {
            if memtest(4) { kprintln!("memtest: GECTI") } else { kprintln!("memtest: BASARISIZ"); }
        }
        "test" => run_boot_tests(),
        "busy" => kprintln!("busy gorme degeri: {:#018x}", unsafe { crate::BUSY_LAST }),
        "clear" => { /* seri icin temizleme yok; ekran: */ unsafe { vga_clear() } }
        "panic" => {
            kprintln!("kasten panic atiliyor (test modunda kapanir)...");
            let p: *const u64 = core::ptr::null();
            unsafe { kprintln!("{}", *p) };
        }
        "reboot" => unsafe { cpu::outb_wait(0x64, 0xFE) }, // 8042 CPU reset
        "exit" | "q" => {
            kprintln!("kapanis...");
            qemu_shutdown(EXIT_SUCCESS);
        }
        other => kprintln!("bilinmeyen komut: '{}' ('help' yaz)", other),
    }
}

fn cpu_mib_num() -> usize {
    crate::mem::phys::PAGE / 1024
}

unsafe fn vga_clear() {
    // VGA tam ekran temizle (hizli: 64K 32-bit yazim yerine 4000 u16)
    let base = 0xB8000usize as *mut u16;
    for i in 0..(80 * 25) {
        core::ptr::write_volatile(base.add(i), 0x0F20);
    }
}

// ---------------------------------------------------------------------------
// Faz A: senkron boot testleri (IRQ/PIT kapali iken calisir)
// ---------------------------------------------------------------------------

pub fn run_boot_tests() {
    kprintln!("-- self-test (faz A) --");
    ok("heap temel", t_heap_basic());
    ok("heap stres", t_heap_stress());
    ok("heap canary (ortusme avi)", t_heap_canary());
    ok("vec/box (alloc entegrasyonu)", t_alloc_api());
    ok("bitmap serbest/ayir", t_phys_roundtrip());
    ok("phys memtest 4MiB", memtest(4));
    ok("sayfa sinirlari yazilabilir", t_page_edges());
    // FS testinden once heap tutarliligini denetle (bedava sigorta)
    if let Some((what, a, b)) = crate::mem::heap::audit() {
        kprintln_c!(0x0C, "  HEAP AUDIT: {} ({:#x}, {:#x})", what, a, b);
        TESTS_OK.store(false, Ordering::Relaxed);
    }
    ok("RAMFS mkdir/yaz/oku/sil + hatalar", t_fs_basics());
    ok("/proc canli dosyalar", t_fs_proc());
}

fn ok(name: &str, passed: bool) {
    if passed {
        kprintln_c!(0x0A, "  [OK]   {}", name);
    } else {
        kprintln_c!(0x0C, "  [FAIL] {}", name);
        TESTS_OK.store(false, Ordering::Relaxed);
    }
}

fn t_heap_basic() -> bool {
    let mut v: Vec<u64> = Vec::new();
    for i in 0..1000u64 {
        v.push(i * i);
    }
    v.iter().enumerate().all(|(i, &x)| x == (i as u64) * (i as u64))
        && v.len() == 1000
}

fn t_heap_stress() -> bool {
    // rastgele boyutlarda yiginla ayir/birak; tutulan bloklarin icerigi korunmali
    let mut keep: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut seed: u64 = 0xCAFEBABE;
    for round in 0..3000usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let n = (seed >> 33) as usize % 4096 + 1;
        let tag = (round & 0xFF) as u8;
        let v: Vec<u8> = alloc::vec![tag; n];
        if round % 3 != 0 {
            keep.push((tag, v));
        }
        // drop edilenler -> free list
    }
    keep.iter().all(|(tag, v)| v.iter().all(|&b| b == *tag))
}

/// Agresif ortusme (aliasing) avı: büyüyén bir Vec<Node benzeri yapi + çok
/// sayida küçük Vec'i iç içe çalisarak, hiçbir ayirmanin bir baskasiyla
/// örtüstügünü içerik/uzunluk bekçileriyle dogrular. FS bozulmasini taklit eder.
fn t_heap_canary() -> bool {
    struct Cell {
        name: Vec<u8>,
        kids: Vec<usize>,
        blob: Vec<u64>,
    }
    let mut cells: Vec<Cell> = Vec::new();
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    // büyüyén dizi + her elemanda küçük Vec'ler (FS 'nodes' deseni)
    for i in 0..500usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let nl = (seed >> 33) as usize % 30 + 1; // ad uzunlugu 1..30
        let bl = (seed >> 17) as usize % 40;     // blob uzunlugu 0..39
        let mut name = Vec::with_capacity(nl);
        for k in 0..nl {
            name.push(((i as u8) ^ (k as u8)) | 0x41);
        }
        let mut kids = Vec::new();
        for k in 0..(i % 8) {
            kids.push(k * 7 + i);
        }
        let mut blob = Vec::with_capacity(bl);
        for k in 0..bl {
            blob.push(((i as u64) << 32) | k as u64);
        }
        cells.push(Cell { name, kids, blob });
    }
    // hepsi yerinde mi? (ad + blob deseni bozulmadi mi)
    let intact = cells.iter().enumerate().all(|(i, c)| {
        c.name
            .iter()
            .enumerate()
            .all(|(k, &b)| b == (((i as u8) ^ (k as u8)) | 0x41))
            && c.kids
                .iter()
                .enumerate()
                .all(|(k, &v)| v == k * 7 + i)
            && c.blob
                .iter()
                .enumerate()
                .all(|(k, &v)| v == ((i as u64) << 32) | k as u64)
    });
    if !intact {
        return false;
    }
    // simdi birkacini serbest birak + yeniden ayir: örtüsme sonraki ayirmaya sirayet etmemeli
    for i in (0..cells.len()).step_by(3) {
        let c = &mut cells[i];
        c.name.clear();
        c.blob.clear();
    }
    let mut refill: Vec<Vec<u8>> = Vec::new();
    for i in 0..200usize {
        let mut v = Vec::with_capacity(3 + (i % 20));
        for k in 0..(3 + i % 20) {
            v.push(0xC0 ^ (i as u8) ^ (k as u8));
        }
        refill.push(v);
    }
    // kalan (silinmemis) hücreler hâlâ saglam olmali
    let still = cells.iter().enumerate().all(|(i, c)| {
        if i % 3 == 0 {
            return true; // bunlari temizledik
        }
        c.name
            .iter()
            .enumerate()
            .all(|(k, &b)| b == (((i as u8) ^ (k as u8)) | 0x41))
            && c.blob
                .iter()
                .enumerate()
                .all(|(k, &v)| v == ((i as u64) << 32) | k as u64)
    });
    let refill_ok = refill.iter().enumerate().all(|(i, v)| {
        v.iter()
            .enumerate()
            .all(|(k, &b)| b == (0xC0 ^ (i as u8) ^ (k as u8)))
    });
    still && refill_ok
}

fn t_alloc_api() -> bool {    let b: alloc::boxed::Box<[u32; 4096]> = alloc::boxed::Box::new([7u32; 4096]);
    let s: alloc::string::String = (0..200).map(|i| (b'a' + (i % 26) as u8) as char).collect();
    b[4095] == 7 && s.len() == 200 && s.as_bytes()[0] == b'a'
}

fn t_phys_roundtrip() -> bool {
    unsafe {
        let a = crate::mem::phys::alloc_frames(4);
        let b = crate::mem::phys::alloc_frames(1);
        if let (Some(a), Some(b)) = (a, b) {
            // a bolgesine yaz, geri oku
            let p = a as *mut u64;
            for i in 0..(4 * 4096 / 8) {
                core::ptr::write(p.add(i), 0x5A5A_0000_0000_0000 | i as u64);
            }
            let good = (0..(4 * 4096 / 8)).all(|i| {
                core::ptr::read(p.add(i)) == (0x5A5A_0000_0000_0000 | i as u64)
            });
            crate::mem::phys::free_frames(a, 4);
            crate::mem::phys::free_frames(b, 1);
            // a yeniden verilebilir olmali
            let again = crate::mem::phys::alloc_frames(4);
            let reused = again == Some(a);
            if let Some(x) = again {
                crate::mem::phys::free_frames(x, 4);
            }
            good && reused
        } else {
            false
        }
    }
}

/// desen tabanli bellek testi: n MiB
fn memtest(mibs: usize) -> bool {
    let n = mibs * 1024 * 1024 / 8;
    let mut buf: Vec<u64> = vec![0u64; n];
    let words: &mut [u64] = buf.as_mut_slice();
    // adres-dogu (pointer chase yerine deger yaz)
    for (i, w) in words.iter_mut().enumerate() {
        *w = i as u64 ^ 0xDEAD_BEEF_CAFE_0BAD;
    }
    let mut ok1 = true;
    for (i, &w) in words.iter().enumerate() {
        if w != (i as u64 ^ 0xDEAD_BEEF_CAFE_0BAD) {
            ok1 = false;
            break;
        }
    }
    // yinelenen desenler
    let mut ok2 = true;
    for pat in [0x5555_5555_5555_5555u64, 0xAAAA_AAAA_AAAA_AAAA, !0u64, 0] {
        words.iter_mut().for_each(|w| *w = pat);
        if !words.iter().all(|&w| w == pat) {
            ok2 = false;
        }
    }
    ok1 && ok2
}

fn t_page_edges() -> bool {
    // heap'ten 2MiB+ al, sayfa sinirlarina yaz (huge-page map sagligi)
    let n = 2 * 1024 * 1024 + 4096;
    let v: &mut [u8] = &mut alloc::vec![0u8; n];
    for off in (0..n).step_by(4096) {
        v[off] = 0xA5;
        if off + 4095 < n {
            v[off + 4095] = 0x5A;
        }
    }
    (0..n).step_by(4096).all(|off| {
        v[off] == 0xA5 && (off + 4095 >= n || v[off + 4095] == 0x5A)
    })
}

/// RAMFS temel islevler + hata yollari
fn t_fs_basics() -> bool {
    use crate::fs::{self, FsError};
    // adim takibi: basarisiz olan adedinin numarasini bildir
    macro_rules! step {
        ($n:expr, $cond:expr) => {
            if !($cond) {
                kprintln_c!(0x0C, "     (fs adim {} basarisiz)", $n);
                let es = crate::fs::list("/").unwrap_or_default();
                let names: alloc::vec::Vec<&str> = es.iter()
                    .map(|e| core::str::from_utf8(&e.name).unwrap_or("?")).collect();
                kprintln_c!(0x0C, "     (kok: {:?})", names);
                return false;
            }
        };
    }

    // mkdir + duplicate korumasi
    step!(1, fs::mkdir("/t7x").is_ok());
    step!(2, fs::mkdir("/t7x") == Err(FsError::Exists));
    // yaz / geri oku / ustune yazma (truncate)
    let msg = b"crab dosya sisteminden merhaba";
    step!(3, fs::write("/t7x/x.txt", msg).is_ok());
    step!(4, fs::read("/t7x/x.txt").ok().as_deref() == Some(&msg[..]));
    step!(5, fs::write("/t7x/x.txt", b"kisa").is_ok() && fs::read("/t7x/x.txt").unwrap() == b"kisa");
    // dizin okunamaz, olmayan ebeveyne yazilamaz
    step!(6, fs::read("/t7x") == Err(FsError::IsDir));
    step!(7, fs::write("/yok/a", b"x") == Err(FsError::NotFound));
    // "." ve ".." + goreli yol + pwd
    step!(8, fs::cd("/t7x").is_ok());
    step!(9, fs::read("x.txt").is_ok() && fs::read("../t7x/x.txt").is_ok());
    step!(10, String::from_utf8_lossy(&fs::pwd()).as_ref() == "/t7x");
    step!(11, fs::cd("/").is_ok());
    // bos olmayan dizin silinemez
    step!(12, fs::mkdir("/t8x").is_ok());
    step!(13, fs::write("/t8x/x.bin", b"1").is_ok());
    step!(14, fs::remove("/t8x") == Err(FsError::NotEmpty));
    // isim kurallari + kok korumasi (32+ karakter gecersiz)
    let uzun = alloc::format!("/t7x/{}", "a".repeat(40));
    step!(15, fs::write(&uzun, b"1") == Err(FsError::BadName));
    step!(16, fs::remove("/") == Err(FsError::IsDir));
    // sil ve geri gelmedi
    step!(17, fs::remove("/t8x/x.bin").is_ok());
    step!(18, fs::remove("/t8x").is_ok());
    step!(19, fs::remove("/t7x/x.txt").is_ok());
    step!(20, fs::read("/t7x/x.txt") == Err(FsError::NotFound));
    // bosalan dizin silinir
    fs::remove("/t7x").is_ok()
}

/// /proc canli dosyalari
fn t_fs_proc() -> bool {
    use crate::fs::{self, FsError};
    let mem = fs::read("/proc/mem").unwrap_or_default();
    let up = fs::read("/proc/uptime").unwrap_or_default();
    let cl = fs::read("/proc/cmdline").unwrap_or_default();
    fs::read("/etc/motd").is_ok()
        && mem.windows(3).any(|w| w == b"MiB")
        && up.first().is_some_and(u8::is_ascii_digit)
        && !cl.is_empty()
        // canli dosyaya yazilamaz
        && fs::write("/proc/mem", b"x") == Err(FsError::ReadOnly)
}

// ---------------------------------------------------------------------------
// Benchmark
// ---------------------------------------------------------------------------

pub fn run_bench(t0: u64) {
    kprintln!("-- benchmark (TSC) --");
    let (brand, len) = cpu::cpu_brand();
    let _ = (brand, len);
    // memcpy 8 MiB
    let mb = 8 * 1024 * 1024;
    let mut src: Vec<u64> = vec![0x1234_5678_9ABC_DEF0u64; mb / 8];
    let mut dst: Vec<u64> = vec![0u64; mb / 8];
    let c0 = cpu::rdtsc();
    unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), dst.as_mut_ptr(), mb / 8) };
    let memcpy_cy = cpu::rdtsc() - c0;
    src[0] = dst[0]; // optimize etme
    // memset 8 MiB
    let c1 = cpu::rdtsc();
    unsafe { core::ptr::write_bytes(dst.as_mut_ptr(), 0x5A, mb / 8) };
    let memset_cy = cpu::rdtsc() - c1;
    // heap: 64B x 100k ayir/birak
    let c2 = cpu::rdtsc();
    {
        let mut vv: Vec<Vec<u8>> = Vec::with_capacity(100_000);
        for _ in 0..100_000 {
            vv.push(alloc::vec![7u8; 64]);
        }
    }
    let heap_cy = cpu::rdtsc() - c2;
    let mbu = mb as u64;
    // sabit-nokta 2 hane: tam sayi bolme 0 dondurmasin (8MiB / 150M cy = 0!)
    let mc = mbu * 100 / memcpy_cy.max(1);
    let sc = mbu * 100 / memset_cy.max(1);
    kprintln!("  memcpy 8MiB : {} cy (yaklasik {}.{:02} B/cy)", memcpy_cy, mc / 100, mc % 100);
    kprintln!("  memset 8MiB : {} cy (yaklasik {}.{:02} B/cy)", memset_cy, sc / 100, sc % 100);
    kprintln!("  heap 100k x 64B ayir+birak: {} cy", heap_cy);
    let _ = t0;
}

fn bench_memtest_bench() {
    run_bench(cpu::rdtsc());
    if memtest(4) {
        kprintln!("memtest: GECTI");
    } else {
        kprintln!("memtest: BASARISIZ");
    }
}

// ---------------------------------------------------------------------------
// Faz B gorevi: zamanlayici + preemptive kaniti otomatik test
// ---------------------------------------------------------------------------

pub fn autotest_task() {
    kprintln!("[autotest] basladi, uyuyor...");
    crate::task::sleep(300); // birkac gorev dilimi gecsin
    kprintln!("[autotest] uyandi");
    kprintln!("-- self-test (faz B: gorev/zamanlayici) --");
    ok("PIT 1kHz tik sayaci", pit::ticks() > 250);
    ok("baglam degistirme sayaci", crate::task::switch_count() > 10);
    ok("preemptive: busy gorevi ilerledi",
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(crate::BUSY_LAST)) != 0 });
    let t0 = pit::ticks();
    crate::task::sleep(100);
    let d = pit::ticks() - t0;
    ok("sleep(100ms) hassasiyeti (+-30ms)", d >= 70 && d <= 130);
    ok("uykudan dogru donus", crate::task::current_name() == "autotest");
    let ps = crate::fs::read("/proc/ps").unwrap_or_default();
    ok("fs: /proc/ps canli (shell listede)", ps.windows(5).any(|w| w == b"shell"));

    if TESTS_OK.load(Ordering::Relaxed) {
        kprintln_c!(0x0E, "TUM TESTLER GECTI");
    } else {
        kprintln_c!(0x0C, "TESTLERDEN BAZILARI BASARISIZ");
    }
    if CI_MODE.load(Ordering::Relaxed) {
        kprintln!("CI modu: QEMU kapatiliyor...");
        crate::task::sleep(50); // loglar aksin
        if TESTS_OK.load(Ordering::Relaxed) {
            qemu_shutdown(EXIT_SUCCESS);
        } else {
            qemu_shutdown(EXIT_FAILURE);
        }
    }
}
