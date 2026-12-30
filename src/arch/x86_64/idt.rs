#![allow(dead_code)]
//! IDT + 8259 PIC. Her vector ayni `idt_common`'a duser; ortak yol tum GPR'lari
//! stack'e kaydeder ve Rust dispatcher'ina (InterruptFrame*) gecer. Dispatcher
//! **yeni rsp dondurur** ÃƒÂ¢Ã¢â€šÂ¬Ã¢â‚¬Â zamanlayici preemptive gorev degistirdiginde iretq
//! baska gorevin frame'inden donecek sekilde.

use super::cpu::{outb, outb_wait};
use core::arch::global_asm;

#[repr(C)]
pub struct InterruptFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

global_asm!(
    r#"
.section .text, "ax"

// ---- 48 interrupt stub (makro yok, tam genisletim) ----
.p2align 4
.global isr0
isr0:
    pushq $0
    pushq $0
    jmp     idt_common
.p2align 4
.global isr1
isr1:
    pushq $0
    pushq $1
    jmp     idt_common
.p2align 4
.global isr2
isr2:
    pushq $0
    pushq $2
    jmp     idt_common
.p2align 4
.global isr3
isr3:
    pushq $0
    pushq $3
    jmp     idt_common
.p2align 4
.global isr4
isr4:
    pushq $0
    pushq $4
    jmp     idt_common
.p2align 4
.global isr5
isr5:
    pushq $0
    pushq $5
    jmp     idt_common
.p2align 4
.global isr6
isr6:
    pushq $0
    pushq $6
    jmp     idt_common
.p2align 4
.global isr7
isr7:
    pushq $0
    pushq $7
    jmp     idt_common
.p2align 4
.global isr8
isr8:
    pushq $8
    jmp     idt_common
.p2align 4
.global isr9
isr9:
    pushq $0
    pushq $9
    jmp     idt_common
.p2align 4
.global isr10
isr10:
    pushq $10
    jmp     idt_common
.p2align 4
.global isr11
isr11:
    pushq $11
    jmp     idt_common
.p2align 4
.global isr12
isr12:
    pushq $12
    jmp     idt_common
.p2align 4
.global isr13
isr13:
    pushq $13
    jmp     idt_common
.p2align 4
.global isr14
isr14:
    pushq $14
    jmp     idt_common
.p2align 4
.global isr15
isr15:
    pushq $0
    pushq $15
    jmp     idt_common
.p2align 4
.global isr16
isr16:
    pushq $16
    jmp     idt_common
.p2align 4
.global isr17
isr17:
    pushq $0
    pushq $17
    jmp     idt_common
.p2align 4
.global isr18
isr18:
    pushq $18
    jmp     idt_common
.p2align 4
.global isr19
isr19:
    pushq $0
    pushq $19
    jmp     idt_common
.p2align 4
.global isr20
isr20:
    pushq $0
    pushq $20
    jmp     idt_common
.p2align 4
.global isr21
isr21:
    pushq $21
    jmp     idt_common
.p2align 4
.global isr22
isr22:
    pushq $0
    pushq $22
    jmp     idt_common
.p2align 4
.global isr23
isr23:
    pushq $0
    pushq $23
    jmp     idt_common
.p2align 4
.global isr24
isr24:
    pushq $0
    pushq $24
    jmp     idt_common
.p2align 4
.global isr25
isr25:
    pushq $0
    pushq $25
    jmp     idt_common
.p2align 4
.global isr26
isr26:
    pushq $0
    pushq $26
    jmp     idt_common
.p2align 4
.global isr27
isr27:
    pushq $0
    pushq $27
    jmp     idt_common
.p2align 4
.global isr28
isr28:
    pushq $28
    jmp     idt_common
.p2align 4
.global isr29
isr29:
    pushq $29
    jmp     idt_common
.p2align 4
.global isr30
isr30:
    pushq $30
    jmp     idt_common
.p2align 4
.global isr31
isr31:
    pushq $0
    pushq $31
    jmp     idt_common
.p2align 4
.global irq0
irq0:
    pushq $0
    pushq $(32+0)
    jmp     idt_common
.p2align 4
.global irq1
irq1:
    pushq $0
    pushq $(32+1)
    jmp     idt_common
.p2align 4
.global irq2
irq2:
    pushq $0
    pushq $(32+2)
    jmp     idt_common
.p2align 4
.global irq3
irq3:
    pushq $0
    pushq $(32+3)
    jmp     idt_common
.p2align 4
.global irq4
irq4:
    pushq $0
    pushq $(32+4)
    jmp     idt_common
.p2align 4
.global irq5
irq5:
    pushq $0
    pushq $(32+5)
    jmp     idt_common
.p2align 4
.global irq6
irq6:
    pushq $0
    pushq $(32+6)
    jmp     idt_common
.p2align 4
.global irq7
irq7:
    pushq $0
    pushq $(32+7)
    jmp     idt_common
.p2align 4
.global irq8
irq8:
    pushq $0
    pushq $(32+8)
    jmp     idt_common
.p2align 4
.global irq9
irq9:
    pushq $0
    pushq $(32+9)
    jmp     idt_common
.p2align 4
.global irq10
irq10:
    pushq $0
    pushq $(32+10)
    jmp     idt_common
.p2align 4
.global irq11
irq11:
    pushq $0
    pushq $(32+11)
    jmp     idt_common
.p2align 4
.global irq12
irq12:
    pushq $0
    pushq $(32+12)
    jmp     idt_common
.p2align 4
.global irq13
irq13:
    pushq $0
    pushq $(32+13)
    jmp     idt_common
.p2align 4
.global irq14
irq14:
    pushq $0
    pushq $(32+14)
    jmp     idt_common
.p2align 4
.global irq15
irq15:
    pushq $0
    pushq $(32+15)
    jmp     idt_common


// yazili zamanlayici cagrisi (int 0x30 = 48)
.p2align 4
.global isr48
isr48:
    pushq $0
    pushq $48
    jmp     idt_common

// ---- ortak yol ----
// stack: [error, vector] -> GPR push -> handler(rdi=&frame) -> yeni rsp
.p2align 4
idt_common:
    incq    idt_enter_count(%rip)
    pushq %rax
    pushq %rbx
    pushq %rcx
    pushq %rdx
    pushq %rsi
    pushq %rdi
    pushq %rbp
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    cld
    movq %rsp, %rdi
    call    interrupt_dispatch      // (frame) -> yeni rsp
    movq %rax, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rbp
    popq %rdi
    popq %rsi
    popq %rdx
    popq %rcx
    popq %rbx
    popq %rax
    addq $16, %rsp                 // vector + error_code dusur
    iretq

// ---- Stub adres tablosu (Rust IDT'yi bundan doldurur) ----
.section .bss
.balign 64
.global idt_enter_count
idt_enter_count: .quad 0

.section .rodata
.balign 8
.global stub_table
stub_table:
    .quad isr0
    .quad isr1
    .quad isr2
    .quad isr3
    .quad isr4
    .quad isr5
    .quad isr6
    .quad isr7
    .quad isr8
    .quad isr9
    .quad isr10
    .quad isr11
    .quad isr12
    .quad isr13
    .quad isr14
    .quad isr15
    .quad isr16
    .quad isr17
    .quad isr18
    .quad isr19
    .quad isr20
    .quad isr21
    .quad isr22
    .quad isr23
    .quad isr24
    .quad isr25
    .quad isr26
    .quad isr27
    .quad isr28
    .quad isr29
    .quad isr30
    .quad isr31
    .quad irq0
    .quad irq1
    .quad irq2
    .quad irq3
    .quad irq4
    .quad irq5
    .quad irq6
    .quad irq7
    .quad irq8
    .quad irq9
    .quad irq10
    .quad irq11
    .quad irq12
    .quad irq13
    .quad irq14
    .quad irq15
    .quad isr48
"#,
    options(att_syntax)
);

extern "C" {
    static stub_table: [u64; 49];
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist_index: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

#[repr(C, packed)]
struct IdtPtr {
    limit: u16,
    base: u64,
}

static mut IDT: [IdtEntry; 256] = [IdtEntry {
    offset_low: 0, selector: 0, ist_index: 0, type_attr: 0,
    offset_mid: 0, offset_high: 0, reserved: 0,
}; 256];

pub fn init() {
    unsafe {
        let idt = &mut *core::ptr::addr_of_mut!(IDT);
        for i in 0..49usize {
            let h = stub_table[i] as usize;
            idt[i] = IdtEntry {
                offset_low: h as u16,
                selector: super::gdt::KERNEL_CS,
                ist_index: if i == 2 || i == 8 || i == 18 { 1 } else { 0 }, // NMI/DF/MCE -> IST1
                type_attr: 0x8E, // 64-bit interrupt gate, ring0
                offset_mid: (h >> 16) as u16,
                offset_high: (h >> 32) as u32,
                reserved: 0,
            };
        }
        // simdilik bos slotlar yok-slugun kapisinda (0 = #GP)
        let ptr = IdtPtr {
            limit: (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16,
            base: core::ptr::addr_of!(IDT) as u64,
        };
        core::arch::asm!("lidt [{}]", in(reg) core::ptr::addr_of!(ptr),
                         options(readonly, nostack, preserves_flags));
    }
}

// ---- 8259 PIC ----
const ICW1_INIT: u8 = 0x11;
const ICW4_8086: u8 = 0x01;

/// PIC'i 32-47'e remap et; mask = (master, slave) bit maskesi (1 = maskeli)
pub fn pic_remap(master_mask: u8, slave_mask: u8) {
    unsafe {
        outb(0x21, 0xFF);
        outb(0xA1, 0xFF);
        outb(0x20, ICW1_INIT);
        outb_wait(0xA0, ICW1_INIT);
        outb_wait(0x21, 32); // master offset
        outb_wait(0xA1, 40); // slave offset
        outb_wait(0x21, 4); // slave cascade (IRQ2)
        outb_wait(0xA1, 2);
        outb_wait(0x21, ICW4_8086);
        outb_wait(0xA1, ICW4_8086);
        outb_wait(0x21, master_mask);
        outb_wait(0xA1, slave_mask);
    }
}

#[inline]
pub fn pic_mask(master: u8, slave: u8) {
    unsafe {
        outb_wait(0x21, master);
        outb_wait(0xA1, slave);
    }
}

#[inline]
pub fn end_of_interrupt(vector: u64) {
    if vector >= 32 {
        let irq = vector - 32;
        unsafe {
            if irq >= 8 {
                outb(0xA0, 0x20);
            }
            outb(0x20, 0x20);
        }
    }
}

pub const EXCEPTION_NAMES: [&str; 32] = [
    "Division Error", "Debug", "Non-Maskable Interrupt", "Breakpoint",
    "Overflow", "BOUND Range Exceeded", "Invalid Opcode", "Device Not Available",
    "Double Fault", "Coprocessor Segment Overrun", "Invalid TSS", "Segment Not Present",
    "Stack-Segment Fault", "General Protection", "Page Fault", "Reserved",
    "x87 FP", "Alignment Check", "Machine Check", "SIMD FP",
    "Virtualization", "Control Protection", "Reserved", "Reserved",
    "Reserved", "Reserved", "Reserved", "Reserved",
    "Hypervisor Injection", "VMM Communication", "Security Exception", "Reserved",
];

/// Assembler'in cagirdigi tek giris noktasi. Yeni rsp dondurur.
#[no_mangle]
pub extern "C" fn interrupt_dispatch(frame: *mut InterruptFrame) -> *const u8 {
    unsafe { crate::kernel_interrupt(&mut *frame) }
}
