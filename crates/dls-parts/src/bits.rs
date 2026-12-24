//! Two-state code for the simplest parts, on plain words: what each
//! computes from its pins' bits. A compiled program has it written out in
//! its loop, with the widths constants.

use crate::ones;

/// `a + b + carry` in `width` bits, and the carry out.
#[inline(always)]
pub fn add(width: u32, a: u64, b: u64, carry: u64) -> (u64, u64) {
    if width < 64 {
        let sum = a + b + (carry & 1);
        (sum & ones(width), sum >> width & 1)
    } else {
        let sum = a as u128 + b as u128 + (carry & 1) as u128;
        (sum as u64, (sum >> 64) as u64)
    }
}

/// An [`Alu`](crate::Alu)'s result and carry.
#[inline(always)]
pub fn alu(width: u32, op: u64, a: u64, b: u64) -> (u64, u64) {
    let all = ones(width);
    match op & 7 {
        0 => add(width, a, b, 0),
        1 => add(width, a, !b & all, 1),
        2 => (a & b, 0),
        3 => (a | b, 0),
        4 => (a ^ b, 0),
        5 => (!a & all, 0),
        6 => (a << 1 & all, a >> (width - 1) & 1),
        _ => (a >> 1, a & 1),
    }
}

/// A [`Counter`](crate::Counter)'s next count from `q`.
#[inline(always)]
pub fn count(width: u32, q: u64, rose: bool, d: u64, load: bool, en: bool, clr: bool) -> u64 {
    if clr {
        0
    } else if !rose {
        q
    } else if load {
        d
    } else if en {
        q.wrapping_add(1) & ones(width)
    } else {
        q
    }
}

/// A flip-flop holding `q`: its state, then its outputs `q` and `nq`, as
/// bits 0 to 2.
#[inline(always)]
pub fn flip_flop_bits(q: bool) -> u64 {
    if q { 0b011 } else { 0b100 }
}

/// A [`FlipFlop`](crate::FlipFlop) that held `q`, as [`flip_flop_bits`]:
/// a rising clock makes it `next`. Set and reset at once drive both outputs
/// high.
#[inline(always)]
pub fn flip_flop(q: bool, rose: bool, next: bool, set: bool, reset: bool) -> u64 {
    match (set, reset) {
        (true, true) => 0b110,
        (true, false) => flip_flop_bits(true),
        (false, true) => flip_flop_bits(false),
        (false, false) => flip_flop_bits(if rose { next } else { q }),
    }
}

/// A D [`Latch`](crate::Latch) that held `q`, as [`flip_flop_bits`].
#[inline(always)]
pub fn d_latch(q: bool, d: bool, en: bool) -> u64 {
    flip_flop_bits(if en { d } else { q })
}

/// An SR [`Latch`](crate::Latch) that held `q`, as [`flip_flop_bits`]:
/// set and reset at once drive both outputs low.
#[inline(always)]
pub fn sr_latch(q: bool, s: bool, r: bool) -> u64 {
    match (s, r) {
        (true, true) => 0,
        (false, false) => flip_flop_bits(q),
        _ => flip_flop_bits(s),
    }
}
