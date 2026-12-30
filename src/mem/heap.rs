//! Cekirdek yigini (heap): power-of-two sinifli, bolunebilir serbest-list.
//!
//! Her blok: [16B baslik | kullanilabilir alan]. Baslik blok boyunu (baslik
//! dahil) ve sonraki pointer'ini (sadece serbestken) tutar. Ayirma: en kucuk
//! uyan sinif bulunur, blok ihtiyaca dusene kadar ikiye bolunur; serbest
//! birakma bloku kendi sinifina iader. Sinif siniri asilirsa arena 2 MiB'lik
//! parcalarla buyur.

use super::phys;
use crate::arch::x86_64::cpu::SpinIrqSafe;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;

const HDR: usize = 16;
const MIN_BLOCK: usize = 32; // 16B baslik + en az 16B veri
const MAX_CLASS: usize = 25; // 32 MiB'lik bloklara kadar (baslik tasmasi dahil)
const CHUNK: usize = 2 * 1024 * 1024; // arena buyume adimi

#[derive(Clone, Copy)]
struct FreeNode {
    size: usize,
    next: *mut FreeNode,
}

struct HeapState {
    free: [*mut FreeNode; MAX_CLASS + 1], // sinif -> serbest liste basi
    chunks: usize,
    used: usize,   // kullanimdaki bayt (basliklar dahil)
    peak: usize,
    /// denetim (audit) icin chunk araliklari
    ranges: [(usize, usize); 64],
    nranges: usize,
}

// Tek CPU + spin-lock ile korunan statik: Send guvenli.
unsafe impl Send for HeapState {}

#[global_allocator]
static ALLOCATOR: CrabAllocator = CrabAllocator;

static HEAP: SpinIrqSafe<HeapState> = SpinIrqSafe::new(HeapState {
    free: [ptr::null_mut(); MAX_CLASS + 1],
    chunks: 0,
    used: 0,
    peak: 0,
    ranges: [(0, 0); 64],
    nranges: 0,
});

/// 32 baytin ustunde 2'nin kucu log2 (MIN_BLOCK=32 => class 5)
#[inline(always)]
fn class_of(bytes: usize) -> usize {
    let b = bytes.next_power_of_two().max(MIN_BLOCK);
    63 - b.leading_zeros() as usize
}

pub struct CrabAllocator;

unsafe impl GlobalAlloc for CrabAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let total = (layout.align().max(HDR + layout.size()) + HDR)
            .next_power_of_two()
            .max(MIN_BLOCK);
        let want = class_of(total);
        if want > MAX_CLASS {
            return ptr::null_mut(); // 2MiB ustu ayirmalar: desteklenmiyor
        }
        let mut st = HEAP.lock();

        // 1) uyan sinif ara
        let mut cls = want;
        while cls <= MAX_CLASS && st.free[cls].is_null() {
            cls += 1;
        }
        if cls <= MAX_CLASS {
            let head = st.free[cls];
            st.free[cls] = (*head).next;
            let blk = head as *mut u8;
            let mut bsize = 1usize << cls;
            // 2) ihtiyaca dusene kadar bol
            while bsize > total && (bsize >> 1) >= MIN_BLOCK {
                bsize >>= 1;
                let half = &mut *blk.add(bsize).cast::<FreeNode>();
                half.size = bsize;
                let c = class_of(bsize);
                half.next = st.free[c];
                st.free[c] = half;
            }
            (*blk.cast::<FreeNode>()).size = bsize;
            st.used += bsize;
            if st.used > st.peak {
                st.peak = st.used;
            }
            return blk.add(HDR);
        }

        // 3) arena buyut: ihtiyaci karsilayacak kadar (>= CHUNK) cerceve al
        let chunk = CHUNK.max(total.next_power_of_two());
        let frames = chunk / phys::PAGE;
        // KARDEŞ (buddy) değişmezi: blok adresi kendi boyuna hizalı olmalı —
        // chunk tabanini chunk boyuna hizali tahsis et (aksi halde bolunen
        // yarim bloklar hizasiz düser ve ayirmalar üst üste biner!)
        let base = match phys::alloc_frames_aligned(frames, frames) {
            Some(b) => b as *mut u8,
            None => return ptr::null_mut(),
        };
        st.chunks += chunk / CHUNK;
        if st.nranges < st.ranges.len() {
            let ri = st.nranges;
            st.ranges[ri] = (base as usize, base as usize + chunk);
            st.nranges += 1;
        }
        let mut bsize = chunk;
        let blk = base;
        // ihtiyaca dusene kadar bol, kalanlari serbest listeye iade et
        while bsize > total && (bsize >> 1) >= MIN_BLOCK {
            bsize >>= 1;
            let half = &mut *blk.add(bsize).cast::<FreeNode>();
            half.size = bsize;
            let c = class_of(bsize);
            half.next = st.free[c];
            st.free[c] = half;
        }
        (*blk.cast::<FreeNode>()).size = bsize;
        st.used += bsize;
        if st.used > st.peak {
            st.peak = st.used;
        }
        blk.add(HDR)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = layout;
        let blk = ptr.sub(HDR) as *mut FreeNode;
        let size = (*blk).size;
        let mut st = HEAP.lock();
        let c = class_of(size);
        (*blk).next = st.free[c];
        st.free[c] = blk;
        st.used = st.used.saturating_sub(size);
    }

    unsafe fn realloc(&self, old: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old_total = (layout.align().max(HDR + layout.size()) + HDR)
            .next_power_of_two()
            .max(MIN_BLOCK);
        let new_total = (layout.align().max(HDR + new_size) + HDR)
            .next_power_of_two()
            .max(MIN_BLOCK);
        if new_total <= old_total {
            return old; // sinif ayni: yerinde birak
        }
        let new = self.alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
        if !new.is_null() {
            // sadece eski veri boyunu kopyala
            core::ptr::copy_nonoverlapping(old, new, layout.size());
            self.dealloc(old, layout);
        }
        new
    }
}

/// `heap` komutu istatistikleri
pub fn stats() -> (usize, usize, usize) {
    let st = HEAP.lock();
    (st.used, st.peak, st.chunks * CHUNK)
}

/// Serbest-liste tutarliligi denetimi: boyut/sinif eslesmesi, chunk ici olma,
/// blok ciftlenmesi ve serbest bloklarin kesisimini kontrol eder.
/// Hata bulursa (aciklama, adres1, adres2) dondurur; temizse None.
pub fn audit() -> Option<(&'static str, usize, usize)> {
    let st = HEAP.lock();
    let mut blocks: [(usize, usize); 256] = [(0, 0); 256];
    let mut n = 0usize;
    for c in 0..=MAX_CLASS {
        let mut p = st.free[c];
        let mut guard = 0usize;
        while !p.is_null() {
            guard += 1;
            if guard > 8192 {
                return Some(("liste dongu", c, 0));
            }
            let b = p as usize;
            let sz = unsafe { (*p).size };
            if sz != 1usize << c {
                return Some(("size!=class", c, sz));
            }
            if b % sz != 0 {
                return Some(("hizasiz blok", c, b));
            }
            if !st.ranges[..st.nranges].iter().any(|&(a, e)| b >= a && b + sz <= e) {
                return Some(("chunk disi", c, b));
            }
            for r in &blocks[..n.min(blocks.len())] {
                if r.0 == b {
                    return Some(("kopya blok", c, b));
                }
            }
            if n < blocks.len() {
                blocks[n] = (b, b + sz);
                n += 1;
            }
            p = unsafe { (*p).next };
        }
    }
    for i in 0..n {
        for j in i + 1..n {
            if blocks[i].0 < blocks[j].1 && blocks[j].0 < blocks[i].1 {
                return Some(("kesisen serbest blok", blocks[i].0, blocks[j].0));
            }
        }
    }
    None
}
