//! Cekirdek loglama: tek kilid altinda hem seri porta hem VGA'ya yazar.
//! `kprintln!` / `kprint!` makrolari.

use crate::arch::x86_64::cpu::SpinIrqSafe;
use crate::arch::x86_64::serial::SERIAL;
use core::fmt::{self, Write};

struct Console {
    /// renk: VGA icin attr (seri yok sayar)
    attr: u8,
}

static CONSOLE: SpinIrqSafe<Console> = SpinIrqSafe::new(Console { attr: 0x0F });

struct LockedWriter<'a> {
    attr: u8,
    _g: crate::arch::x86_64::cpu::SpinGuard<'a, Console>,
}

impl Write for LockedWriter<'_> {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut ser = SERIAL;
        let _ = ser.write_str(s);
        crate::arch::x86_64::vga::write(s, self.attr);
        Ok(())
    }
}

pub fn write_fmt(args: fmt::Arguments<'_>, attr: u8) {
    let mut w = LockedWriter { attr, _g: CONSOLE.lock() };
    let _ = w.write_fmt(args);
}

/// Varsayilan renk (gri uzerine siyah)
/// DIKKAT: satir sonu CRLF olmali — eskiden "\n{}\r" idi; sondaki \r imleci
/// satrin BASINDA birakir, sonraki kprint! (kabuk istemi!) bir onceki satiri
/// UZERINE yazar ve sonrasindaki her satir bir satir kayarak ekrani bozardi.
#[macro_export]
macro_rules! kprintln {
    ($($arg:tt)*) => { $crate::console::write_fmt(format_args!("{}\r\n", format_args!($($arg)*)), 0x0F) };
    () => { $crate::console::write_fmt(format_args!("\r\n"), 0x0F) };
}

#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => { $crate::console::write_fmt(format_args!($($arg)*), 0x0F) };
}

/// boyali baski (VGA attr: 0x0F gri, 0x0A yesil, 0x0C kirmizi, 0x0E sari...)
#[macro_export]
macro_rules! kprintln_c {
    ($color:expr, $($arg:tt)*) => {
        $crate::console::write_fmt(format_args!("{}\r\n", format_args!($($arg)*)), $color)
    };
}

pub fn set_default_color(c: u8) {
    CONSOLE.lock().attr = c;
}

pub fn default_color() -> u8 {
    let g = CONSOLE.lock();
    g.attr
}
