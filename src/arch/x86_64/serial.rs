//! COM1 (16550A) seri port surucusu — headless QEMU testleri icin ana konsol.

use super::cpu::{inb, outb};
use core::fmt;

const COM1: u16 = 0x3F8;

#[derive(Clone, Copy)]
pub struct Serial;

impl Serial {
    pub fn init() {
        unsafe {
            outb(COM1 + 1, 0x00); // interrupt kapat
            outb(COM1 + 3, 0x80); // DLAB ac
            outb(COM1 + 0, 0x01); // baud 115200 (divisor 1)
            outb(COM1 + 1, 0x00);
            outb(COM1 + 3, 0x03); // 8N1, DLAB kapali
            outb(COM1 + 2, 0xC7); // FIFO enable, 14-byte trigger, clear
            outb(COM1 + 4, 0x0B); // DTR | RTS | OUT2
        }
    }

    #[inline]
    fn tx_ready(&self) -> bool {
        unsafe { inb(COM1 + 5) & 0x20 != 0 }
    }

    #[inline]
    fn rx_ready(&self) -> bool {
        unsafe { inb(COM1 + 5) & 0x01 != 0 }
    }

    #[inline]
    pub fn read_byte(&self) -> Option<u8> {
        if self.rx_ready() {
            Some(unsafe { inb(COM1) })
        } else {
            None
        }
    }

    pub fn putc(&self, b: u8) {
        if b == b'\n' {
            self.putc(b'\r');
        }
        // kuyruk doluysa bekle; `pause` ile spin (SMT dostu)
        while !self.tx_ready() {
            unsafe { core::arch::asm!("pause", options(nomem, nostack)) };
        }
        unsafe { outb(COM1, b) };
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            self.putc(b);
        }
        Ok(())
    }
}

pub static SERIAL: Serial = Serial;
