//! Fiziksel cerceve ayirici (4 KiB bitmap).
//!
//! Identity-map 1 GiB ile sinirli oldugundan yalnizca < 1 GiB bellek yonetilir.
//! Bitmap: her cerceve = 1 bit (4 GiB fiziksel => 128 KiB statik).

use super::super::arch::x86_64::boot::MultibootInfo;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub const PAGE: usize = 4096;
const ONE_GIB: u64 = 1 << 30;
const MAX_FRAMES: usize = 1 << 20; // 4 GiB / 4 KiB

#[repr(transparent)]
struct SyncU32(AtomicU32);
unsafe impl Sync for SyncU32 {}

static BITMAP: [SyncU32; MAX_FRAMES / 32] = {
    const Z: SyncU32 = SyncU32(AtomicU32::new(0));
    [Z; MAX_FRAMES / 32]
};

/// Yonetilen fiziksel alanin cerceve siniri (en buyuk kullanilabilir bolge ustu)
static FRAME_LIMIT: AtomicUsize = AtomicUsize::new(0);
static FREE_FRAMES: AtomicUsize = AtomicUsize::new(0);
static USED_FRAMES: AtomicUsize = AtomicUsize::new(0);
/// Son ayrim yerinden devam et — amortize hizli tarama
static SCAN_HINT: AtomicUsize = AtomicUsize::new(0);

#[inline(always)]
fn test_bit(f: usize) -> bool {
    BITMAP[f / 32].0.load(Ordering::Relaxed) & (1 << (f % 32)) != 0
}

#[inline(always)]
fn set_bit(f: usize) {
    BITMAP[f / 32].0.fetch_or(1 << (f % 32), Ordering::Relaxed);
}

#[inline(always)]
fn clear_bit(f: usize) {
    BITMAP[f / 32].0.fetch_and(!(1 << (f % 32)), Ordering::Relaxed);
}

/// Kullanilabilir cerceveleri mmap'ten isaretle. Cekirdek + boot yiginlari
/// ve ilk 1 MiB rezerve kalir.
///
/// # Safety
/// Boot sirasinda, tek thread, IRQ kapali iken cagrilir.
pub unsafe fn init(info: &MultibootInfo<'_>) {
    // varsayilan: her yer dolu
    for w in BITMAP.iter() {
        w.0.store(u32::MAX, Ordering::Relaxed);
    }
    let mut limit = 0usize;

    if let Some(iter) = info.mmap() {
        for e in iter {
            if e.kind == super::super::arch::x86_64::boot::MMAP_USABLE {
                let start = (e.base.max(PAGE as u64) + PAGE as u64 - 1) & !(PAGE as u64 - 1);
                let end = (e.base + e.len).min(ONE_GIB);
                if end > start {
                    let f0 = (start / PAGE as u64) as usize;
                    let f1 = (end / PAGE as u64).min(MAX_FRAMES as u64) as usize;
                    for f in f0..f1 {
                        clear_bit(f);
                    }
                    limit = limit.max(f1);
                }
            }
        }
    }
    if limit == 0 {
        // mmap yok: mem_upper'dan tahmin (QEMU -kernel her zaman mmap verir)
        let kb = info.mem_upper_kb() as u64;
        let end = (1024 * 1024 + kb * 1024).min(ONE_GIB);
        let f1 = (end / PAGE as u64) as usize;
        for f in 256..f1 {
            clear_bit(f);
        }
        limit = f1;
    }

    // cekirdek sonu + boot stack rezerve
    let kernel_end = estimate_kernel_end();
    for f in 0..((kernel_end + PAGE - 1) / PAGE).min(limit) {
        set_bit(f);
    }

    FRAME_LIMIT.store(limit, Ordering::Relaxed);
    FREE_FRAMES.store(count_free(limit), Ordering::Relaxed);
}

/// Linker `_end` + boot stack + tampon
unsafe fn estimate_kernel_end() -> usize {
    extern "C" {
        static _end: u8;
    }
    (&_end as *const u8 as usize) + 128 * 1024
}

fn count_free(limit: usize) -> usize {
    let mut n = 0usize;
    for f in 0..limit {
        if !test_bit(f) {
            n += 1;
        }
    }
    n
}

/// n bitisik cerceve tahsis et; fiziksel = sanal (identity map) adres doner.
pub fn alloc_frames(n: usize) -> Option<usize> {
    let limit = FRAME_LIMIT.load(Ordering::Relaxed);
    if n == 0 || n > limit {
        return None;
    }
    // Once hint'ten sona, sonra bastan hint'e kadar (tek sarmalama)
    let hint = SCAN_HINT.load(Ordering::Relaxed).min(limit);
    if let Some(f) = scan_range(hint, limit, n) {
        return Some(mark(f, n));
    }
    if let Some(f) = scan_range(0, hint, n) {
        return Some(mark(f, n));
    }
    None
}

#[inline]
fn scan_range(from: usize, to: usize, n: usize) -> Option<usize> {
    if to < from + n {
        return None;
    }
    let mut f = from;
    while f + n <= to {
        let mut k = 0;
        while k < n {
            if test_bit(f + k) {
                break;
            }
            k += 1;
        }
        if k == n {
            return Some(f);
        }
        f += k + 1;
    }
    None
}

#[inline]
fn mark(f: usize, n: usize) -> usize {
    for k in 0..n {
        set_bit(f + k);
    }
    SCAN_HINT.store(f + n, Ordering::Relaxed);
    FREE_FRAMES.fetch_sub(n, Ordering::Relaxed);
    USED_FRAMES.fetch_add(n, Ordering::Relaxed);
    f * PAGE
}

/// n bitisik cerceve, baslangic cerceve indeksi `align`'a kere hizali olacak
/// sekilde tahsis et. Buddy yigini icin gerekli: blok adresi kendi boyuna
/// hizali olmali (adres % (n*PAGE) == 0  <=>  f % n == 0).
pub fn alloc_frames_aligned(n: usize, align: usize) -> Option<usize> {
    if n == 0 || align == 0 {
        return None;
    }
    let limit = FRAME_LIMIT.load(Ordering::Relaxed);
    if n > limit {
        return None;
    }
    let hint = SCAN_HINT.load(Ordering::Relaxed).min(limit);
    if let Some(f) = scan_aligned(hint, limit, n, align) {
        return Some(mark(f, n));
    }
    if let Some(f) = scan_aligned(0, hint, n, align) {
        return Some(mark(f, n));
    }
    None
}

#[inline]
fn scan_aligned(from: usize, to: usize, n: usize, align: usize) -> Option<usize> {
    if to < from + n {
        return None;
    }
    let mut f = (from + align - 1) / align * align;
    while f + n <= to {
        let mut k = 0;
        while k < n {
            if test_bit(f + k) {
                break;
            }
            k += 1;
        }
        if k == n {
            return Some(f);
        }
        f += align;
    }
    None
}

/// alloc_frames ile alinan bolgeyi serbest birak.
///
/// # Safety
/// `addr`, `alloc_frames(addr_cerceve)` dondurdugu adres olmali.
pub unsafe fn free_frames(addr: usize, n: usize) {
    let f = addr / PAGE;
    for k in 0..n {
        clear_bit(f + k);
    }
    FREE_FRAMES.fetch_add(n, Ordering::Relaxed);
    USED_FRAMES.fetch_sub(n, Ordering::Relaxed);
    let cur = SCAN_HINT.load(Ordering::Relaxed);
    if f < cur {
        SCAN_HINT.store(f, Ordering::Relaxed);
    }
}

#[inline]
pub fn free_frames_count() -> usize {
    FREE_FRAMES.load(Ordering::Relaxed)
}

#[inline]
pub fn used_frames_count() -> usize {
    USED_FRAMES.load(Ordering::Relaxed)
}

#[inline]
pub fn managed_frames() -> usize {
    FRAME_LIMIT.load(Ordering::Relaxed)
}
