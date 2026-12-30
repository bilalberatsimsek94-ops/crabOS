//! VGA metin modu (0xB8000). Optimizasyon: her karakter yaziminda ekrani
//! kaydirma yerine (1) satir bazli dirty-bit ile yalnizca degisen satirlari
//! bellege yazar, (2) donanim imleci port ile gunceller.

use super::cpu::outw;
use core::sync::atomic::{AtomicUsize, Ordering};

pub const WIDTH: usize = 80;
pub const HEIGHT: usize = 25;

const VGA_MEM: *mut u16 = 0xB_8000 as *mut u16;

pub const CGA_CMD: u16 = 0x3D4;
pub const CGA_DATA: u16 = 0x3D5;

#[derive(Clone, Copy)]
struct Cell {
    ch: u8,
    fg: u8,
    bg: u8,
}

pub struct Vga {
    buf: [Cell; WIDTH * HEIGHT],
    row: usize,
    col: usize,
    attr: u8,
    dirty: u32, // satir bazli dirty maskesi (25 satir)
}

static mut VGA: Vga = Vga::new();
static CURSOR_ROW: AtomicUsize = AtomicUsize::new(0);

impl Vga {
    const fn new() -> Vga {
        Vga {
            buf: [Cell { ch: b' ', fg: 7, bg: 0 }; WIDTH * HEIGHT],
            row: 0,
            col: 0,
            attr: 0x0F,
            dirty: 0,
        }
    }

    #[inline]
    fn cell_idx(&self) -> usize {
        self.row * WIDTH + self.col
    }

    fn flush_line(&mut self, line: usize) {
        if line >= HEIGHT {
            return;
        }
        unsafe {
            let src = self.buf.as_ptr() as *const u8;
            let start = line * WIDTH;
            for i in 0..WIDTH {
                let c = &self.buf[start + i];
                let v = (c.ch as u16) | ((c.fg as u16) << 8) | ((c.bg as u16) << 12);
                core::ptr::write_volatile(VGA_MEM.add(start + i), v);
            }
            let _ = src;
        }
    }

    fn flush_all(&mut self) {
        unsafe {
            for i in 0..(WIDTH * HEIGHT) {
                let c = &self.buf[i];
                let v = (c.ch as u16) | ((c.fg as u16) << 8) | ((c.bg as u16) << 12);
                core::ptr::write_volatile(VGA_MEM.add(i), v);
            }
        }
        self.dirty = 0;
    }

    fn update_cursor(&mut self) {
        let pos = self.row * WIDTH + self.col;
        unsafe {
            outw(CGA_CMD, 0x0F | (pos as u16) << 8);
            outw(CGA_CMD, 0x0E | ((pos >> 8) as u16) << 8);
        }
        CURSOR_ROW.store(self.row, Ordering::Relaxed);
    }

    fn scroll(&mut self) {
        self.buf.copy_within(WIDTH.., 0);
        for c in &mut self.buf[(HEIGHT - 1) * WIDTH..] {
            *c = Cell { ch: b' ', fg: 7, bg: self.attr >> 4 };
        }
        self.dirty = u32::MAX;
        self.row = HEIGHT - 1;
    }

    fn put(&mut self, ch: u8) {
        match ch {
            b'\n' => {
                self.col = 0;
                self.newline();
            }
            8 | 0x7F => {
                if self.col > 0 {
                    self.col -= 1;
                    let i = self.cell_idx();
                    self.buf[i] = Cell { ch: b' ', fg: 7, bg: self.attr >> 4 };
                    self.dirty |= 1 << self.row;
                }
            }
            b'\r' => self.col = 0,
            b'\t' => {
                let next = (self.col / 8 + 1) * 8;
                while self.col < next.min(WIDTH) {
                    self.put(b' ');
                }
            }
            c if c >= 0x20 => {
                let i = self.cell_idx();
                self.buf[i] = Cell {
                    ch: if c == 0x80 { b'C' } else { c }, // Turkce fallback
                    fg: self.attr & 0x0F,
                    bg: self.attr >> 4,
                };
                self.dirty |= 1 << self.row;
                self.col += 1;
                if self.col >= WIDTH {
                    self.col = 0;
                    self.newline();
                }
            }
            _ => {}
        }
    }

    fn newline(&mut self) {
        self.row += 1;
        if self.row >= HEIGHT {
            self.scroll();
        }
    }

    pub fn set_color(&mut self, attr: u8) {
        self.attr = attr;
    }

    pub fn clear(&mut self) {
        for c in &mut self.buf {
            *c = Cell { ch: b' ', fg: 7, bg: self.attr >> 4 };
        }
        self.row = 0;
        self.col = 0;
        self.dirty = u32::MAX;
    }

    /// Dirty satirlari ekrana yaz. (Yazma sonrasi cagilir.)
    fn present(&mut self) {
        let mut d = self.dirty;
        let mut line = 0;
        while d != 0 && line < HEIGHT {
            if d & 1 != 0 {
                self.flush_line(line);
            }
            d >>= 1;
            line += 1;
        }
        if self.dirty == u32::MAX {
            self.flush_all();
        }
        self.dirty = 0;
        self.update_cursor();
    }

    fn write_str(&mut self, s: &str) {
        for &b in s.as_bytes() {
            self.put(b);
        }
        self.present();
    }
}

impl Vga {
    /// Konsol kilitli iken cagrilir: renk ayarla + yaz.
    pub fn write_str_color(&mut self, s: &str, attr: u8) {
        // SAFETY: konzol spin-lock altinda tek erisim
        let v = unsafe { &mut *core::ptr::addr_of_mut!(VGA) };
        v.set_color(attr);
        v.write_str(s);
    }
}

/// Konsol kilitli iken cagrilir serbest fonksiyon.
pub fn write(s: &str, attr: u8) {
    let v = unsafe { &mut *core::ptr::addr_of_mut!(VGA) };
    v.set_color(attr);
    v.write_str(s);
}
