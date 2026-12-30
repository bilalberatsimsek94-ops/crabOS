//! MC146818 RTC — saat/dakika/saniye + guvenli guncelleme okumasi.

use super::cpu::{inb, outb};

#[derive(Debug, Clone, Copy)]
pub struct DateTime {
    pub year: u32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

#[inline]
fn read_reg(reg: u8) -> u8 {
    unsafe {
        outb(0x70, reg | 0x80); // NMI kapali, register sec
        inb(0x71)
    }
}

#[inline]
fn bcd2bin(v: u8) -> u8 {
    if read_reg(0x0B) & 0x04 != 0 {
        v // binary mod
    } else {
        (v & 0x0F) + (v >> 4) * 10
    }
}

pub fn read() -> Option<DateTime> {
    let mut s: u8;
    let mut m: u8;
    let mut h: u8;
    let mut d: u8;
    let mut mo: u8;
    let mut y: u8;
    // RTC guncelleme (update-in-progress) sirasinda okuma yapma
    loop {
        if read_reg(0x0A) & 0x80 == 0 {
            break;
        }
    }
    loop {
        s = bcd2bin(read_reg(0x00));
        m = bcd2bin(read_reg(0x02));
        h = bcd2bin(read_reg(0x04) & 0x7F);
        d = bcd2bin(read_reg(0x07));
        mo = bcd2bin(read_reg(0x08));
        y = bcd2bin(read_reg(0x09));
        if s == bcd2bin(read_reg(0x00)) {
            break;
        }
    }
    if d == 0 || mo == 0 || mo > 12 {
        return None;
    }
    Some(DateTime {
        year: 2000 + y as u32,
        month: mo,
        day: d,
        hour: h,
        minute: m,
        second: s,
    })
}
