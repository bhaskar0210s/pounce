//! Text as Unicode scalar values (UTF-32), the way names are searched.

use alloc::vec::Vec;

/// Decodes UTF-8 without ever failing: each malformed byte becomes U+FFFD.
pub fn decode_utf8(bytes: &[u8]) -> Vec<u32> {
    let mut out = Vec::with_capacity(bytes.len());
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        let c = bytes[i];
        if c < 0x80 {
            out.push(c as u32);
            i += 1;
            continue;
        }
        let (mut cp, length) = if c & 0xE0 == 0xC0 {
            ((c & 0x1F) as u32, 2)
        } else if c & 0xF0 == 0xE0 {
            ((c & 0x0F) as u32, 3)
        } else if c & 0xF8 == 0xF0 {
            ((c & 0x07) as u32, 4)
        } else {
            out.push(0xFFFD);
            i += 1;
            continue;
        };
        let mut ok = n - i >= length;
        let mut k = 1;
        while ok && k < length {
            ok = bytes[i + k] & 0xC0 == 0x80;
            cp = cp << 6 | (bytes[i + k] & 0x3F) as u32;
            k += 1;
        }
        let overlong = (length == 2 && cp < 0x80) || (length == 3 && cp < 0x800) || (length == 4 && cp < 0x10000);
        if !ok || overlong || cp > 0x10FFFF || (0xD800..=0xDFFF).contains(&cp) {
            out.push(0xFFFD);
            i += 1;
            continue;
        }
        out.push(cp);
        i += length;
    }
    out
}

/// Base letters for U+00C0…U+00FF; "*" keeps × and ÷ as they are.
const LATIN_BASE: &[u8; 64] = b"aaaaaaaceeeeiiiidnooooo*ouuuuytsaaaaaaaceeeeiiiidnooooo*ouuuuyty";

/// Folds case (Latin, Greek, Cyrillic) and Latin-1 accents, so a search for "e" finds "É".
pub fn fold(c: u32) -> u32 {
    if c < 0x80 {
        return if (0x41..=0x5A).contains(&c) { c + 32 } else { c };
    }
    if (0xC0..=0xFF).contains(&c) {
        let base = LATIN_BASE[(c - 0xC0) as usize];
        return if base == b'*' { c } else { base as u32 };
    }
    if (0x391..=0x3A9).contains(&c) {
        return c + 32; // Greek capitals
    }
    if (0x410..=0x42F).contains(&c) {
        return c + 32; // Cyrillic capitals
    }
    if (0x400..=0x40F).contains(&c) {
        return c + 80; // Cyrillic Ѐ…Џ
    }
    c
}

pub fn is_space(c: u32) -> bool {
    c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D || c == 0xA0 || c == 0x3000
}
