//! 64-bit GDT + TSS. boot.asm'daki gecici GDT'nin yerine yuklenir.
//! TSS IST1 → double-fault / NMI icin ayri stack (kstack tasmalarinda guvenlik).

use core::arch::asm;

#[repr(C, packed)]
pub struct GdtEntry {
    limit_low: u16,
    base_low: u16,
    base_mid: u8,
    access: u8,
    flags_limit_hi: u8,
    base_hi: u8,
}

#[repr(C, packed)]
pub struct Tss64 {
    reserved0: u32,
    pub rsp: [u64; 3],
    reserved1: u32,
    pub ist: [u64; 7],
    reserved2: u16,
    pub iomap_base: u16,
}

#[repr(C, packed)]
struct GdtPtr {
    limit: u16,
    base: u64,
}

// Segment seciciler
pub const KERNEL_CS: u16 = 0x08;
pub const KERNEL_DS: u16 = 0x10;
pub const USER_DS: u16 = 0x18 | 3;
pub const USER_CS: u16 = 0x20 | 3;
pub const TSS_SEL: u16 = 0x28;

/// IST1 stack'i (double fault / NMI / machine-check)
pub static mut IST1_STACK_BOTTOM: [u8; 16384] = [0; 16384];

static mut GDT: [u64; 8] = [0; 8];
static mut TSS: Tss64 = Tss64 {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    iomap_base: core::mem::size_of::<Tss64>() as u16,
};

#[inline]
const fn sys_desc(base: u64, limit: u16, access: u8, flags: u8) -> u64 {
    let b = base;
    let lo = ((limit as u64 & 0xFFFF))
        | ((b & 0xFF_FFFF) << 16)
        | ((access as u64 & 0xFF) << 40)
        | (((b >> 24) & 0xFF) << 56)
        | (((flags & 0xF) as u64) << 52);
    let hi = (b >> 32) << 32;
    lo | hi
}

fn tss_desc_val(base: u64, len: usize) -> u64 {
    let limit = len as u64 - 1;
    let lo = (limit & 0xFFFF)
        | ((base & 0xFF_FFFF) << 16)
        | (0x89u64 << 40)
        | (((base >> 24) & 0xFF) << 56);
    lo | ((base >> 32) << 32)
}

/// GDT + TSS kur. `ist1_top` IST1 stack tepe adresi.
pub fn init(ist1_top: u64) {
    unsafe {
        let ist1 = core::ptr::addr_of_mut!(IST1_STACK_BOTTOM) as u64 + 16384;
        let _ = ist1_top;
        let tss = &mut *core::ptr::addr_of_mut!(TSS);
        tss.ist[0] = ist1;
        tss.iomap_base = core::mem::size_of::<Tss64>() as u16;

        let gdt = &mut *core::ptr::addr_of_mut!(GDT);
        let tss_base = tss as *const Tss64 as u64;
        let tss_len = core::mem::size_of::<Tss64>();

        gdt[0] = 0;
        // boot GDT ile ayni seciciler (0x08/0x10) — uzun mod tanimlari
        gdt[1] = sys_desc(0, 0xFFFF, 0x9A, 0xA); // code64
        gdt[2] = sys_desc(0, 0xFFFF, 0x92, 0xC); // data (D/B=1)
        gdt[3] = sys_desc(0, 0xFFFF, 0xF2, 0xC); // user data (RPL3)
        gdt[4] = sys_desc(0, 0xFFFF, 0xFA, 0x2); // user code32 (D=1, L=0)
        gdt[5] = tss_desc_val(tss_base, tss_len); // TSS (6.-7. slotlar)
        gdt[6] = 0; // TSS ust yari

        let ptr = GdtPtr {
            limit: (core::mem::size_of::<[u64; 8]>() - 1) as u16,
            base: gdt as *const [u64; 8] as *const u64 as u64,
        };
        let cs = KERNEL_CS as u64;
        let ds = KERNEL_DS as u64;
        asm!(
            "lgdt [{}]",
            in(reg) core::ptr::addr_of!(ptr),
            options(readonly, preserves_flags)
        );
        // CS'i far-return ile yeniden yukle + veri segmentleri
        asm!(
            "push {cs}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            "mov ds, {ds:x}",
            "mov es, {ds:x}",
            "mov ss, {ds}",
            cs = in(reg) cs,
            ds = in(reg) ds,
            tmp = lateout(reg) _,
            options(preserves_flags)
        );
    }
    // veri segmentleri + TR
    unsafe {
        asm!(
            "mov ds, {x:x}", "mov es, {x:x}", "mov ss, {x:x}",
            x = in(reg) KERNEL_DS as u64,
            options(nostack, preserves_flags)
        );
        asm!("ltr {x:x}", x = in(reg) TSS_SEL as u64, options(nostack, preserves_flags));
    }
}
