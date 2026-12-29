//! Two-state code for the most used chips, for compiled simulation.
//!
//! A chip's code reads its input pins as the bits of one word and gives
//! its output pins as the bits of another, in an order that makes numbers
//! of what belongs together, so that most chips are a few operations on
//! whole words. Each does what the chip's [`DipDef::eval`](super::DipDef)
//! does for known levels (checked by the tests), without the cost of a
//! level a pin.

/// From the inputs, the clocks among them that have risen since it last
/// ran, and the chip's registers, which it updates: the outputs, and which
/// of them it drives (the rest are let go).
pub type ChipEval = fn(u64, u64, &mut u64) -> (u64, u64);

/// [`ChipEval`], which also says which inputs matter until it runs again
/// (the last argument, for it to set). While only others change, to
/// whatever levels, known or not, the chip drives and holds just what it
/// does now. Clocks are not among them: a rise always matters, but for
/// [`ChipCode::idle`].
pub type ChipStep = fn(u64, u64, &mut u64, &mut u64) -> (u64, u64);

/// A chip's two-state code, and the pins that are the bits of its words.
#[derive(Clone, Copy, Debug)]
pub struct ChipCode {
    /// The chip's number without a family, such as `"7400"`.
    pub chip: &'static str,
    /// The package pins it reads, from bit 0 up.
    pub inputs: &'static [u8],
    /// The package pins it drives, from bit 0 up.
    pub outputs: &'static [u8],
    /// The inputs that are clocks whose falling edge changes nothing, as
    /// bits: a fall there need not compute the chip.
    pub clocks: u64,
    /// The sections of the chip that work apart, such as the gates of a
    /// 7400: each one's inputs and outputs. The code can run for some of
    /// them alone: it reads the others' inputs as 0, and drives nothing of
    /// theirs that means anything.
    pub sections: &'static [(u64, u64)],
    pub eval: ChipEval,
    pub step: ChipStep,
    /// When a clock's rise does nothing: while the inputs that are the bits
    /// of the first word of one of these pairs are as in its second.
    pub idle: &'static [(u64, u64)],
    /// The name of `eval` in this module: generated code calls it as
    /// `dls_parts::dip::bits::<function>`.
    pub function: &'static str,
}

/// The two-state code of chip `name`, if it has some.
pub fn code(name: &str) -> Option<&'static ChipCode> {
    CODE.iter().find(|c| c.chip == name)
}

/// The chip works as one.
const WHOLE: &[(u64, u64)] = &[(!0, !0)];
/// Four gates of two inputs: the first ones, then the second.
const GATES: &[(u64, u64)] = &[(0x11, 1), (0x22, 2), (0x44, 4), (0x88, 8)];
const INVERTERS: &[(u64, u64)] =
    &[(0x01, 0x01), (0x02, 0x02), (0x04, 0x04), (0x08, 0x08), (0x10, 0x10), (0x20, 0x20)];

macro_rules! chips {
    ($($name:literal: $f:ident $inputs:expr => $outputs:expr, clocks $clocks:expr, $sections:expr,
        care |$levels:pat_param, $held:pat_param| $care:expr, idle $idle:expr;)*) => {
        /// Every chip's two-state code. Generated code takes a chip's
        /// [`ChipCode::step`] from its place here.
        pub const CODE: &[ChipCode] = &[$(ChipCode {
            chip: $name,
            inputs: &$inputs,
            outputs: &$outputs,
            clocks: $clocks,
            sections: $sections,
            eval: $f,
            step: |x, rose, q, care| {
                let outputs = $f(x, rose, q);
                let ($levels, $held) = (x, *q);
                *care = $care;
                outputs
            },
            idle: &$idle,
            function: stringify!($f),
        }),*];
    };
}

#[rustfmt::skip]
chips! {
    // A, B; Y.
    "7400": quad_nand [1, 4, 9, 12, 2, 5, 10, 13] => [3, 6, 8, 11], clocks 0, GATES,
        care |x, _| care_and(x), idle [];
    "7402": quad_nor [2, 5, 8, 11, 3, 6, 9, 12] => [1, 4, 10, 13], clocks 0, GATES,
        care |x, _| care_or(x), idle [];
    "7408": quad_and [1, 4, 9, 12, 2, 5, 10, 13] => [3, 6, 8, 11], clocks 0, GATES,
        care |x, _| care_and(x), idle [];
    "7432": quad_or [1, 4, 9, 12, 2, 5, 10, 13] => [3, 6, 8, 11], clocks 0, GATES,
        care |x, _| care_or(x), idle [];
    "7486": quad_xor [1, 4, 9, 12, 2, 5, 10, 13] => [3, 6, 8, 11], clocks 0, GATES,
        care |_, _| !0, idle [];
    "7404": hex_inverter [1, 3, 5, 9, 11, 13] => [2, 4, 6, 8, 10, 12], clocks 0, INVERTERS,
        care |_, _| !0, idle [];
    // With only two levels, Schmitt triggers are inverters.
    "7414": hex_inverter [1, 3, 5, 9, 11, 13] => [2, 4, 6, 8, 10, 12], clocks 0, INVERTERS,
        care |_, _| !0, idle [];
    // 1D 2D, 1CLR 2CLR, 1PRE 2PRE, 1CLK 2CLK; 1Q 2Q, 1Q' 2Q'.
    "7474": dual_flip_flop [2, 12, 1, 13, 4, 10, 3, 11] => [5, 9, 6, 8], clocks 0xc0,
        &[(0x55, 0x5), (0xaa, 0xa)],
        care |_, _| 0x3c, idle [];
    // A B C, G2A G2B G1; Y0 to Y7.
    "74138": decoder_3_to_8 [1, 2, 3, 4, 5, 6] => [15, 14, 13, 12, 11, 10, 9, 7], clocks 0, WHOLE,
        care |x, _| care_decoder(x), idle [];
    "74238": decoder_3_to_8_high [1, 2, 3, 4, 5, 6] => [15, 14, 13, 12, 11, 10, 9, 7], clocks 0, WHOLE,
        care |x, _| care_decoder(x), idle [];
    // 1A 1B 1G, 2A 2B 2G; 1Y0 to 1Y3, 2Y0 to 2Y3.
    "74139": dual_decoder_2_to_4 [2, 3, 1, 14, 13, 15] => [4, 5, 6, 7, 12, 11, 10, 9], clocks 0,
        &[(0x07, 0x0f), (0x38, 0xf0)],
        care |x, _| 0x24 | driven(x & 0x04 == 0, 0x03) | driven(x & 0x20 == 0, 0x18), idle [];
    // A to D, G1 G2; Y0 to Y15.
    "74154": decoder_4_to_16 [23, 22, 21, 20, 18, 19]
        => [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17], clocks 0, WHOLE,
        care |x, _| 0x30 | driven(x < 16, 0x0f), idle [];
    // D0 to D7, A B C, G; Y, W.
    "74151": mux_8_to_1 [4, 3, 2, 1, 15, 14, 13, 12, 11, 10, 9, 7] => [5, 6], clocks 0, WHOLE,
        care |x, _| if x >> 11 & 1 == 1 { 0x800 } else { 0xf00 | 1 << (x >> 8 & 7) }, idle [];
    // 1C0 to 1C3, 2C0 to 2C3, A B, 1G 2G; 1Y 2Y.
    "74153": dual_mux_4_to_1 [6, 5, 4, 3, 10, 11, 12, 13, 14, 2, 1, 15] => [7, 9], clocks 0,
        &[(0x70f, 1), (0xbf0, 2)],
        care |x, _| care_dual_mux(x), idle [];
    // 1A to 4A, 1B to 4B, S, G; 1Y to 4Y.
    "74157": quad_mux_2_to_1 [2, 5, 11, 14, 3, 6, 10, 13, 1, 15] => [4, 7, 9, 12], clocks 0, WHOLE,
        care |x, _| 0x200 | driven(x & 0x200 == 0, 0x100 | 0x0f << (x >> 6 & 4)), idle [];
    // A to D, CLR, LOAD, ENP, ENT, CLK; QA to QD, RCO.
    "74160": decade_counter [3, 4, 5, 6, 1, 9, 7, 10, 2] => [14, 13, 12, 11, 15], clocks 0x100, WHOLE,
        care |_, q| 0x10 | driven(q == 9, 0x80), idle [(0x10, 0), (0x60, 0x20), (0xa0, 0x20)];
    "74161": binary_counter [3, 4, 5, 6, 1, 9, 7, 10, 2] => [14, 13, 12, 11, 15], clocks 0x100, WHOLE,
        care |_, q| 0x10 | driven(q == 15, 0x80), idle [(0x10, 0), (0x60, 0x20), (0xa0, 0x20)];
    "74162": decade_counter_sync [3, 4, 5, 6, 1, 9, 7, 10, 2] => [14, 13, 12, 11, 15], clocks 0x100, WHOLE,
        care |_, q| driven(q == 9, 0x80), idle [(0x70, 0x30), (0xb0, 0x30)];
    "74163": binary_counter_sync [3, 4, 5, 6, 1, 9, 7, 10, 2] => [14, 13, 12, 11, 15], clocks 0x100, WHOLE,
        care |_, q| driven(q == 15, 0x80), idle [(0x70, 0x30), (0xb0, 0x30)];
    // 1D to 4D, CLR, G1 G2, M N, CLK; 1Q to 4Q.
    "74173": quad_register [14, 13, 12, 11, 15, 9, 10, 1, 2, 7] => [3, 4, 5, 6], clocks 0x200, WHOLE,
        care |_, _| 0x190, idle [(0x10, 0x10), (0x20, 0x20), (0x40, 0x40)];
    // A0 to A3, B0 to B3, S0 to S3, M, Cn; F0 to F3, A=B, P, Cn+4, G.
    "74181": alu [2, 23, 21, 19, 1, 22, 20, 18, 6, 5, 4, 3, 8, 7] => [9, 10, 11, 13, 14, 15, 16, 17],
        clocks 0, WHOLE,
        care |x, _| 0x3fff & !(x << 1 & 0x2000), idle [];
    // G0 to G3, P0 to P3, Cn; Cn+x Cn+y Cn+z, G, P.
    "am2902": look_ahead [3, 1, 14, 5, 4, 2, 15, 6, 13] => [12, 11, 9, 10, 7], clocks 0, WHOLE,
        care |_, _| !0, idle [];
    // D0 to D3, OE, CP; Q0 to Q3, Y0 to Y3.
    "am2918": quad_register_twice [1, 4, 12, 15, 7, 9] => [2, 5, 11, 14, 3, 6, 10, 13],
        clocks 0x20, WHOLE,
        care |_, _| 0x10, idle [];
    // D0 to D7, E, CLR, OE, CP; Y0 to Y7.
    "am2920": octal_register_all [3, 4, 7, 8, 13, 14, 17, 18, 21, 1, 20, 10] => [2, 5, 6, 9, 12, 15, 16, 19],
        clocks 0x800, WHOLE,
        care |_, _| 0x600, idle [(0x100, 0x100), (0x200, 0)];
    // A B C, E1 E2 E3 E4, POL, OE1 OE2; Y0 to Y7.
    "am2921": decoder_either_way [6, 7, 17, 16, 15, 14, 13, 12, 4, 5] => [3, 2, 1, 19, 18, 8, 9, 11],
        clocks 0, WHOLE,
        care |x, _| 0x300 | driven(x & 0x300 == 0, 0xff), idle [];
    // D0 to D7, A B C POL, RE, CLR, ME, OE, CP; Y.
    "am2922": mux_with_register [1, 19, 18, 17, 14, 13, 12, 11, 4, 6, 5, 9, 3, 8, 2, 16, 7] => [15],
        clocks 0x1_0000, WHOLE,
        care |_, q| 0xe000 | 1 << (q & 7), idle [(0x1000, 0x1000), (0x2000, 0)];
    // 1A1 to 1A4, 2A1 to 2A4, 1G 2G; 1Y1 to 1Y4, 2Y1 to 2Y4.
    "74244": dual_quad_buffer [2, 4, 6, 8, 11, 13, 15, 17, 1, 19] => [18, 16, 14, 12, 9, 7, 5, 3],
        clocks 0, &[(0x10f, 0x0f), (0x2f0, 0xf0)],
        care |x, _| 0x300 | driven(x & 0x100 == 0, 0x0f) | driven(x & 0x200 == 0, 0xf0), idle [];
    // A1 to A8, B1 to B8, DIR, G; A1 to A8, B1 to B8.
    "74245": octal_transceiver [2, 3, 4, 5, 6, 7, 8, 9, 18, 17, 16, 15, 14, 13, 12, 11, 1, 19]
        => [2, 3, 4, 5, 6, 7, 8, 9, 18, 17, 16, 15, 14, 13, 12, 11], clocks 0, WHOLE,
        care |x, _| 0x2_0000 | driven(x >> 17 == 0, 0x1_0000 | 0xff << (!x >> 13 & 8)), idle [];
    // 1D to 8D, CLR, CLK; 1Q to 8Q.
    "74273": octal_register_clear [3, 4, 7, 8, 13, 14, 17, 18, 1, 11] => [2, 5, 6, 9, 12, 15, 16, 19],
        clocks 0x200, WHOLE,
        care |_, _| 0x100, idle [(0x100, 0)];
    // A1 to A4, B1 to B4, C0; S1 to S4, C4.
    "74283": adder [5, 3, 14, 12, 6, 2, 15, 11, 7] => [4, 1, 13, 10, 9], clocks 0, WHOLE,
        care |_, _| !0, idle [];
    // 1D to 8D, OC, CLK; 1Q to 8Q.
    "74374": octal_register_3_state [3, 4, 7, 8, 13, 14, 17, 18, 1, 11] => [2, 5, 6, 9, 12, 15, 16, 19],
        clocks 0x200, WHOLE,
        care |_, _| 0x100, idle [];
    "74574": octal_register_3_state [2, 3, 4, 5, 6, 7, 8, 9, 1, 11] => [19, 18, 17, 16, 15, 14, 13, 12],
        clocks 0x200, WHOLE,
        care |_, _| 0x100, idle [];
    // 1D to 8D, E, CLK; 1Q to 8Q.
    "74377": octal_register_enable [3, 4, 7, 8, 13, 14, 17, 18, 1, 11] => [2, 5, 6, 9, 12, 15, 16, 19],
        clocks 0x200, WHOLE,
        care |_, _| 0, idle [(0x100, 0x100)];
    // A1 to A8, G1 G2; Y1 to Y8.
    "74541": octal_buffer [2, 3, 4, 5, 6, 7, 8, 9, 1, 19] => [18, 17, 16, 15, 14, 13, 12, 11],
        clocks 0, WHOLE,
        care |x, _| 0x300 | driven(x >> 8 == 0, 0xff), idle [];
    // 1D to 8D, OC, C; 1Q to 8Q.
    "74573": octal_latch [2, 3, 4, 5, 6, 7, 8, 9, 1, 11] => [19, 18, 17, 16, 15, 14, 13, 12],
        clocks 0, WHOLE,
        care |x, _| 0x300 | driven(x & 0x200 != 0, 0xff), idle [];
    // P0 to P7, Q0 to Q7, G; P=Q.
    "74688": comparator [2, 4, 6, 8, 11, 13, 15, 17, 3, 5, 7, 9, 12, 14, 16, 18, 1] => [19], clocks 0, WHOLE,
        care |x, _| 0x1_0000 | driven(x >> 16 == 0, 0xffff), idle [];
}

/// All of `pins` if `on`, or none of them.
#[inline]
fn driven(on: bool, pins: u64) -> u64 {
    if on { pins } else { 0 }
}

/// The four gates of a 7400 or 7408: a 0 on one input decides, and then the
/// other does not matter.
fn care_and(x: u64) -> u64 {
    let (a, b) = (x & 0xf, x >> 4);
    b | (!b & 0xf | a) << 4
}

/// The four gates of a 7402 or 7432: a 1 on one input decides.
fn care_or(x: u64) -> u64 {
    care_and(!x & 0xff)
}

fn care_decoder(x: u64) -> u64 {
    0x38 | driven(x >> 3 == 0b100, 0x07)
}

fn care_dual_mux(x: u64) -> u64 {
    let section = |off: u64, data: u64| driven(x & off == 0, 0x300 | data << (x >> 8 & 3));
    0xc00 | section(0x400, 0x01) | section(0x800, 0x10)
}

#[inline]
pub fn quad_nand(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (!(x & x >> 4) & 0xf, 0xf)
}

#[inline]
pub fn quad_nor(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (!(x | x >> 4) & 0xf, 0xf)
}

#[inline]
pub fn quad_and(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (x & x >> 4 & 0xf, 0xf)
}

#[inline]
pub fn quad_or(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    ((x | x >> 4) & 0xf, 0xf)
}

#[inline]
pub fn quad_xor(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    ((x ^ x >> 4) & 0xf, 0xf)
}

#[inline]
pub fn hex_inverter(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (!x & 0x3f, 0x3f)
}

#[inline]
pub fn dual_flip_flop(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    let (d, clear, preset, clock) = (x & 3, !x >> 2 & 3, !x >> 4 & 3, rose >> 6 & 3);
    // With both asserted, both outputs are high, and what it holds stays.
    let both = clear & preset;
    let next = (*q & !clock | d & clock | preset) & !clear;
    *q = *q & both | next & !both;
    ((*q | both) | (!*q & 3 | both) << 2, 0xf)
}

/// The output that three bits of select choose, if the enables let it.
#[inline]
fn one_of_8(x: u64) -> u64 {
    if x >> 3 == 0b100 { 1 << (x & 7) } else { 0 }
}

#[inline]
pub fn decoder_3_to_8(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (!one_of_8(x) & 0xff, 0xff)
}

#[inline]
pub fn decoder_3_to_8_high(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (one_of_8(x), 0xff)
}

#[inline]
pub fn dual_decoder_2_to_4(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let one_of_4 = |x: u64| if x & 4 == 0 { 1 << (x & 3) } else { 0 };
    (!(one_of_4(x) | one_of_4(x >> 3) << 4) & 0xff, 0xff)
}

#[inline]
pub fn decoder_4_to_16(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let y = if x < 16 { 1 << x } else { 0 };
    (!y & 0xffff, 0xffff)
}

#[inline]
pub fn mux_8_to_1(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let y = !(x >> 11) & x >> (x >> 8 & 7) & 1;
    (y | (y ^ 1) << 1, 3)
}

#[inline]
pub fn dual_mux_4_to_1(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let y = x >> (x >> 8 & 3);
    (!(x >> 10) & y & 1 | (!(x >> 11) & y >> 4 & 1) << 1, 3)
}

#[inline]
pub fn quad_mux_2_to_1(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let y = x >> (x >> 6 & 4) & 0xf;
    (if x >> 9 & 1 == 0 { y } else { 0 }, 0xf)
}

/// The 74160 to 74163: the four-state version is `ttl::sync_counter`.
#[inline]
fn counter(x: u64, rose: u64, q: &mut u64, max: u64, sync_clear: bool) -> (u64, u64) {
    if rose != 0 {
        if x & 0x20 == 0 {
            *q = x & 0xf;
        } else if x & 0xc0 == 0xc0 {
            *q = if *q >= max { 0 } else { *q + 1 };
        }
    }
    if x & 0x10 == 0 && (rose != 0 || !sync_clear) {
        *q = 0;
    }
    (*q | ((x & 0x80 != 0 && *q == max) as u64) << 4, 0x1f)
}

#[inline]
pub fn decade_counter(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    counter(x, rose, q, 9, false)
}

#[inline]
pub fn binary_counter(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    counter(x, rose, q, 15, false)
}

#[inline]
pub fn decade_counter_sync(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    counter(x, rose, q, 9, true)
}

#[inline]
pub fn binary_counter_sync(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    counter(x, rose, q, 15, true)
}

#[inline]
pub fn quad_register(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if x & 0x10 != 0 {
        *q = 0;
    } else if rose != 0 && x & 0x60 == 0 {
        *q = x & 0xf;
    }
    (*q, driven(x & 0x180 == 0, 0xf))
}

#[inline]
pub fn alu(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let (a, b, not_b) = (x & 0xf, x >> 4 & 0xf, !x >> 4 & 0xf);
    // All ones if select line `n` is high.
    let on = |n: u32| (x >> (8 + n) & 1).wrapping_neg();
    let p = a | b & on(0) | not_b & on(1);
    let g = a & (not_b & on(2) | b & on(3));
    // What generates a carry propagates one too, so the group generates
    // one if the two add up to one.
    let sum = p + g;
    let (f, carry) = if x >> 12 & 1 == 1 {
        (!(p ^ g) & 0xf, 0)
    } else {
        let sum = sum + (!x >> 13 & 1);
        (sum & 0xf, sum >> 4)
    };
    let ones = (f == 0xf) as u64;
    (f | ones << 4 | ((p != 0xf) as u64) << 5 | (carry ^ 1) << 6 | (sum >> 4 ^ 1) << 7, 0xff)
}

#[inline]
pub fn look_ahead(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let (g, p) = (!x & 0xf, !x >> 4 & 0xf);
    // The carry into each slice, and out of the last without a carry in.
    let mut carry = x >> 8 & 1;
    let mut carries = 0;
    let mut group = 0;
    for i in 0..4 {
        carry = (g | p & carry.wrapping_neg()) >> i & 1;
        group = (g | p & u64::wrapping_neg(group)) >> i & 1;
        carries |= carry << i;
    }
    (carries & 7 | (group ^ 1) << 3 | ((p != 0xf) as u64) << 4, 0x1f)
}

#[inline]
pub fn quad_register_twice(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if rose != 0 {
        *q = x & 0xf;
    }
    (*q | *q << 4, 0xf | driven(x & 0x10 == 0, 0xf0))
}

#[inline]
pub fn octal_register_all(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if x & 0x200 == 0 {
        *q = 0;
    } else if rose != 0 && x & 0x100 == 0 {
        *q = x & 0xff;
    }
    (*q, driven(x & 0x400 == 0, 0xff))
}

#[inline]
pub fn decoder_either_way(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let picked = driven(x >> 3 & 0xf == 0b1100, 1 << (x & 7));
    let level = if x >> 7 & 1 == 1 { !picked & 0xff } else { picked };
    (level, driven(x & 0x300 == 0, 0xff))
}

#[inline]
pub fn mux_with_register(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if x & 0x2000 == 0 {
        *q = 0;
    } else if rose != 0 && x & 0x1000 == 0 {
        *q = x >> 8 & 0xf;
    }
    let picked = x >> (*q & 7) & !x >> 14 & 1;
    (picked ^ *q >> 3 ^ 1, driven(x & 0x8000 == 0, 1))
}

#[inline]
pub fn dual_quad_buffer(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (x & 0xff, driven(x & 0x100 == 0, 0x0f) | driven(x & 0x200 == 0, 0xf0))
}

#[inline]
pub fn octal_transceiver(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    let (a, b) = (x & 0xff, x >> 8 & 0xff);
    let to = if x >> 16 & 1 == 1 { 0xff00 } else { 0x00ff };
    (b | a << 8, driven(x >> 17 == 0, to))
}

#[inline]
pub fn octal_register_clear(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if x & 0x100 == 0 {
        *q = 0;
    } else if rose != 0 {
        *q = x & 0xff;
    }
    (*q, 0xff)
}

#[inline]
pub fn adder(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    ((x & 0xf) + (x >> 4 & 0xf) + (x >> 8), 0x1f)
}

#[inline]
pub fn octal_register_3_state(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if rose != 0 {
        *q = x & 0xff;
    }
    (*q, driven(x & 0x100 == 0, 0xff))
}

#[inline]
pub fn octal_register_enable(x: u64, rose: u64, q: &mut u64) -> (u64, u64) {
    if rose != 0 && x & 0x100 == 0 {
        *q = x & 0xff;
    }
    (*q, 0xff)
}

#[inline]
pub fn octal_buffer(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    (x & 0xff, driven(x >> 8 == 0, 0xff))
}

/// A transparent latch: follows D while its enable is high.
#[inline]
pub fn octal_latch(x: u64, _: u64, q: &mut u64) -> (u64, u64) {
    if x & 0x200 != 0 {
        *q = x & 0xff;
    }
    (*q, driven(x & 0x100 == 0, 0xff))
}

#[inline]
pub fn comparator(x: u64, _: u64, _: &mut u64) -> (u64, u64) {
    ((x >> 16 != 0 || x & 0xff != x >> 8 & 0xff) as u64, 1)
}
