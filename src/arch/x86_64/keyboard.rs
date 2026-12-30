//! 8042 PS/2 klavye — scancode set 1, IRQ1 ile ASCII ring-buffer'a cevirir.

use core::sync::atomic::{AtomicUsize, Ordering};

const RING: usize = 256;
static mut RING_BUF: [u8; RING] = [0; RING];
static HEAD: AtomicUsize = AtomicUsize::new(0);
static TAIL: AtomicUsize = AtomicUsize::new(0);

static mut SHIFT: bool = false;
static mut CAPS: bool = false;

// scancode -> ASCII (setsiz), 0 = yok
const KEYCODES: [u8; 143] = [
    0, 27, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'0', b'-', b'=', 8, b'\t',
    b'q', b'w', b'e', b'r', b't', b'y', b'u', b'i', b'o', b'p', b'[', b']', b'\n', 0,
    b'a', b's', b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', b'\'', b'`', 0, b'\\',
    b'z', b'x', b'c', b'v', b'b', b'n', b'm', b',', b'.', b'/', 0, b'*',
    0, b' ', 0, 0, // lalt, space(0x39), capslock, f1
    // f2..f12 + geri kalan 0
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0,
];

const SHIFT_KEYCODES: [u8; 143] = {
    let mut t = KEYCODES;
    let mut i = 0;
    while i < 143 {
        let c = t[i];
        t[i] = match c {
            b'a'..=b'z' => c - 32,
            b'1' => b'!', b'2' => b'@', b'3' => b'#', b'4' => b'$', b'5' => b'%',
            b'6' => b'^', b'7' => b'&', b'8' => b'*', b'9' => b'(', b'0' => b')',
            b'-' => b'_', b'=' => b'+', b'[' => b'{', b']' => b'}', b'\\' => b'|',
            b';' => b':', b'\'' => b'"', b'`' => b'~', b',' => b'<', b'.' => b'>',
            b'/' => b'?',
            _ => c,
        };
        i += 1;
    }
    t
};

/// ISR'dan cagrilir (IRQ1)
pub fn handle_scancode(code: u8) {
    unsafe {
        match code {
            0x2A | 0x36 => SHIFT = true, // shift yap
            0xAA | 0xB6 => SHIFT = false, // shift birak
            0x3A => CAPS = !CAPS,         // capslock yap
            c if c < 0x80 => {
                let mut ch = if SHIFT { SHIFT_KEYCODES[c as usize] } else { KEYCODES[c as usize] };
                if ch.is_ascii_alphabetic() && (SHIFT ^ CAPS) {
                    ch = ch.to_ascii_uppercase();
                } else if ch.is_ascii_alphabetic() {
                    ch = ch.to_ascii_lowercase();
                }
                if ch != 0 {
                    push(ch);
                }
            }
            _ => {} // break kodlari ve ozel tuşlar: yok say
        }
    }
}

#[inline]
fn push(b: u8) {
    unsafe {
        let h = HEAD.load(Ordering::Relaxed);
        let n = (h + 1) % RING;
        if n != TAIL.load(Ordering::Relaxed) {
            RING_BUF[h] = b;
            HEAD.store(n, Ordering::Release);
        }
    }
}

/// Kabaktan tek ASCII bayt (yoksa None)
pub fn pop() -> Option<u8> {
    let t = TAIL.load(Ordering::Relaxed);
    let h = HEAD.load(Ordering::Acquire);
    if t == h {
        return None;
    }
    let b = unsafe { RING_BUF[t] };
    TAIL.store((t + 1) % RING, Ordering::Release);
    Some(b)
}
