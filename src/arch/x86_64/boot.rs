//! Multiboot-v1 giris noktasi ve 32 -> 64 bit long-mode trambolini.
//! QEMU `-kernel` ile dogrudan bu ELF yuklenir (boot loader gerekmez).
//! Assembly dahil her sey saf Rust dosyalari icinde `global_asm!` ile yazildi.
//! Not: bu projede assembly AT&T sozdizimindedir (`options(att_syntax)`).

use alloc::vec::Vec;
use core::arch::global_asm;

global_asm!(
    r#"
/* ------------------------------------------------------------------ */
/* Multiboot 1 header (GRUB / QEMU -kernel)                            */
/* ------------------------------------------------------------------ */
.section .multiboot.header, "a"
.balign 8
mb_header:
    .long   0x1BADB002
    .long   0x00000003              /* align + meminfo */
    .long   -(0x1BADB002 + 0x00000003)

/* ------------------------------------------------------------------ */
/* 32-bit koruyucu mod girisi                                          */
/* ------------------------------------------------------------------ */
.code32
.section .text.boot, "ax"
.global _start
_start:
    cli
    cld
    xorl    %ebp, %ebp
    movl    $_boot_stack_top, %esp
    movl    %eax, mb_magic
    movl    %ebx, mb_info

    /* SSE'yi ac: long-mode'da derlenen Rust kodu float/SSE2 kullaniyor */
    movl    %cr0, %eax
    andl    $~0x40000000, %eax      /* CR0.EM temizle */
    orl     $0x00000002, %eax       /* CR0.MP set */
    movl    %eax, %cr0
    movl    %cr4, %eax
    orl     $0x00000600, %eax       /* CR4.OSFXSR | CR4.OSXMMEXCPT */
    movl    %eax, %cr4

    /* Boot sayfa tablolarini temizle (5 sayfa; .bss'ye guvenmiyoruz) */
    leal    boot_pml4, %edi
    xorl    %eax, %eax
    movl    $(5*4096/4), %ecx
    rep     stosl

    /* PML4[0] = PDPT | 3 */
    leal    boot_pdpt, %edx
    orl     $3, %edx
    movl    %edx, boot_pml4
    movl    $0, boot_pml4+4

    /* PDPT[n] = PDn | 3   (n = 0..3) */
    xorl    %ecx, %ecx
1:  leal    boot_pd0, %edx
    movl    %ecx, %eax
    shll    $12, %eax
    addl    %eax, %edx
    orl     $3, %edx
    leal    boot_pdpt, %edi
    movl    %edx, (%edi,%ecx,8)
    movl    $0, 4(%edi,%ecx,8)
    incl    %ecx
    cmpl    $4, %ecx
    jb      1b

    /* PD[n][i] = (n<<30)|(i<<21) | GLOBAL|PS|RW|P */
    xorl    %ecx, %ecx                      /* n */
2:  leal    boot_pd0, %edx
    movl    %ecx, %eax
    shll    $12, %eax
    addl    %eax, %edx                      /* &PD[n][0] */
    movl    %ecx, %ebp
    shll    $30, %ebp                       /* n << 30 */
    xorl    %esi, %esi                      /* i */
3:  movl    %esi, %ebx
    shll    $21, %ebx                       /* i * 2MiB */
    orl     %ebp, %ebx
    orl     $0x183, %ebx                    /* GLOBAL | PS | RW | P */
    movl    %ebx, (%edx,%esi,8)
    movl    $0, 4(%edx,%esi,8)
    incl    %esi
    cmpl    $512, %esi
    jb      3b
    incl    %ecx
    cmpl    $4, %ecx
    jb      2b

    /* PAE + CR3 */
    movl    %cr4, %eax
    orl     $0x20, %eax
    movl    %eax, %cr4
    movl    $boot_pml4, %eax
    movl    %eax, %cr3

    /* EFER: LME (long mode) + NXE (no-execute) */
    movl    $0xC0000080, %ecx
    rdmsr
    orl     $0x00000900, %eax
    wrmsr

    lgdt    boot_gdt_ptr
    movw    $0x10, %ax
    movw    %ax, %ds
    movw    %ax, %es
    movw    %ax, %ss

    movl    %cr0, %eax
    orl     $0x80010000, %eax       /* PG | WP */
    movl    %eax, %cr0

    /* far return ile 64-bit koda gecis (CS 0x08) */
    leal    long64_entry, %eax
    pushl   $0x08
    pushl   %eax
    lretl

/* ------------------------------------------------------------------ */
/* 64-bit uzun mod                                                     */
/* ------------------------------------------------------------------ */
.code64
long64_entry:
    movw    $0x10, %ax
    movw    %ax, %ds
    movw    %ax, %es
    movw    %ax, %ss
    movw    %ax, %fs
    movw    %ax, %gs

    xorq    %rbp, %rbp
    movq    $_boot_stack_top, %rsp
    andq    $-16, %rsp

    movl    mb_info(%rip), %edi
    movl    mb_magic(%rip), %esi
    xorl    %eax, %eax
    call    rust_main

.Lhalt:
    cli
    hlt
    jmp     .Lhalt

/* ------------------------------------------------------------------ */
/* Boot GDT (Rust tarafi hemen kendi GDT'sini yukler)                  */
/* ------------------------------------------------------------------ */
.section .rodata
.balign 8
boot_gdt:
    .quad 0x0000000000000000        /* 0x00 bos */
    .quad 0x00209A0000000000        /* 0x08 code64 */
    .quad 0x0000920000000000        /* 0x10 data   */
    .quad 0x0020FA0000000000        /* 0x18 code32 (ileride user mod) */
    .quad 0x0000F20000000000        /* 0x20 data32/user */
boot_gdt_end:
boot_gdt_ptr:
    .short boot_gdt_end - boot_gdt - 1
    .quad  boot_gdt

/* ------------------------------------------------------------------ */
/* Boot verileri                                                       */
/* ------------------------------------------------------------------ */
.section .bss
.balign 8
mb_magic: .space 4
mb_info:  .space 4

.section .bss.bootpg
.balign 4096
boot_pml4: .space 4096
boot_pdpt: .space 4096
boot_pd0:  .space 16384

.section .bss.bootstack
.balign 16
_boot_stack_bottom:
    .space 65536
.global _boot_stack_top
_boot_stack_top:
"#,
    options(att_syntax)
);

/// 64-bit long modda ilk Rust fonksiyonu.
/// `info` = Multiboot bilgi yapisi fiziksel adresi, `magic` = 0x2BADB002.
#[no_mangle]
pub extern "C" fn rust_main(info: u32, magic: u32) -> ! {
    crate::kernel_main(info as u64, magic)
}

// ---- Multiboot bilgi yapisi (v1) yardimcilari ----

/// Multiboot bilgi bayraklari
pub mod flags {
    pub const MEM: u32 = 1 << 0;
    pub const BOOT_DEVICE: u32 = 1 << 1;
    pub const CMDLINE: u32 = 1 << 2;
    pub const MODULES: u32 = 1 << 3;
    pub const MEMORY_MAP: u32 = 1 << 6;
    pub const APM: u32 = 1 << 10;
    pub const VBE: u32 = 1 << 11;
}

pub const MEMORY_MAP_MAGIC: u32 = 0x2BADB002;

/// Kimlik-eslemeli fiziksel araliktaki C-string'i &str'e cevirir (en fazla 64B).
///
/// # Safety
/// `p` gecerli, sonlandirilmis bir C-string'i gostermeli.
pub unsafe fn cstr_at<'a>(p: *const u8) -> &'a str {
    if p.is_null() {
        return "";
    }
    let mut len = 0usize;
    while *p.add(len) != 0 && len < 64 {
        len += 1;
    }
    core::str::from_utf8(core::slice::from_raw_parts(p, len)).unwrap_or("")
}

/// Multiboot boot modulu (QEMU `-initrd` buraya düşer).
pub struct Module<'a> {
    pub start: usize,
    pub end: usize,
    pub name: &'a str,
}

/// Multiboot bilgi yapisinin sabit kisminin ham okuyucusu.
pub struct MultibootInfo<'a> {
    base: *const u8,
    _ph: core::marker::PhantomData<&'a ()>,
}

impl<'a> MultibootInfo<'a> {
    /// # Safety
    /// `addr`, boot loader'in verdigi gecerli bir multiboot info adresi olmali.
    pub unsafe fn new(addr: u64) -> Self {
        Self { base: addr as *const u8, _ph: core::marker::PhantomData }
    }

    #[inline]
    fn u32_at(&self, off: usize) -> u32 {
        unsafe { (self.base.add(off) as *const u32).read_unaligned() }
    }
    #[inline]
    fn u64_at(&self, off: usize) -> u64 {
        unsafe { (self.base.add(off) as *const u64).read_unaligned() }
    }

    #[inline]
    pub fn flags(&self) -> u32 { self.u32_at(0) }
    #[inline]
    pub fn mem_lower_kb(&self) -> u32 { self.u32_at(4) }
    #[inline]
    pub fn mem_upper_kb(&self) -> u32 { self.u32_at(8) }
    /// Komut satiri C-string adresi (flags & CMDLINE)
    #[inline]
    pub fn cmdline_addr(&self) -> u32 { self.u32_at(16) }
    /// mmap_addr (8 bayt, 64-bit fiziksel adres)
    #[inline]
    pub fn mmap_addr(&self) -> u64 { self.u64_at(48) }
    /// mmap_length baytı.
    #[inline]
    pub fn mmap_length(&self) -> u32 { self.u32_at(56) }
    /// Modül listesi basi (flags & MODULES) — QEMU -initrd buraya dusur.
    #[inline]
    pub fn mods_addr(&self) -> u32 { self.u32_at(24) }
    /// Modül sayisi.
    #[inline]
    pub fn mods_count(&self) -> u32 { self.u32_at(28) }

    /// Yuklenen boot modulleri (flags & MODULES). Her girdi: (baslangic, bitis, isim).
    pub fn modules(&self) -> Vec<Module<'a>> {
        let mut out = Vec::new();
        if self.flags() & flags::MODULES == 0 || self.mods_count() == 0 {
            return out;
        }
        unsafe {
            let mut p = self.mods_addr() as *const u8;
            for _ in 0..self.mods_count().min(16) {
                let start = (p as *const u32).read_unaligned();
                let end = (p.add(4) as *const u32).read_unaligned();
                let name = cstr_at(p.add(8) as *const u8);
                out.push(Module {
                    start: start as usize,
                    end: end as usize,
                    name,
                });
                p = p.add(16);
            }
        }
        out
    }

    pub fn cmdline(&self) -> Option<&'a str> {
        if self.flags() & flags::CMDLINE == 0 || self.cmdline_addr() == 0 {
            return None;
        }
        unsafe {
            let mut p = self.cmdline_addr() as *const u8;
            let mut len = 0usize;
            while *p != 0 && len < 512 {
                p = p.add(1);
                len += 1;
            }
            let bytes = core::slice::from_raw_parts(self.cmdline_addr() as *const u8, len);
            core::str::from_utf8(bytes).ok()
        }
    }

    /// Hafiza haritasi girdilerini (flags & MEMORY_MAP) uretir.
    pub fn mmap(&self) -> Option<MmapIter<'a>> {
        if self.flags() & flags::MEMORY_MAP == 0 {
            return None;
        }
        Some(MmapIter {
            ptr: self.mmap_addr() as *const u8,
            end: self.mmap_addr() as usize + self.mmap_length() as usize,
            _ph: core::marker::PhantomData,
        })
    }
}

/// Hafiza haritasi kaydi
#[derive(Debug, Clone, Copy)]
pub struct MmapEntry {
    pub base: u64,
    pub len: u64,
    pub kind: u32,
}

pub const MMAP_USABLE: u32 = 1;

pub struct MmapIter<'a> {
    ptr: *const u8,
    end: usize,
    _ph: core::marker::PhantomData<&'a ()>,
}

impl<'a> Iterator for MmapIter<'a> {
    type Item = MmapEntry;
    fn next(&mut self) -> Option<MmapEntry> {
        if self.ptr as usize + 4 > self.end {
            return None;
        }
        unsafe {
            let size = (self.ptr as *const u32).read_unaligned();
            if size < 20 || self.ptr as usize + size as usize > self.end {
                return None;
            }
            let base = (self.ptr.add(8) as *const u64).read_unaligned();
            let len = (self.ptr.add(16) as *const u64).read_unaligned();
            let kind = (self.ptr.add(24) as *const u32).read_unaligned();
            self.ptr = self.ptr.add(size as usize + 4);
            Some(MmapEntry { base, len, kind })
        }
    }
}
