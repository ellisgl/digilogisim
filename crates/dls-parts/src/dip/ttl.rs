//! The 7400 series. Pinouts and function tables follow the TI datasheets.
//! Delays are typical 74LS values.

use dls_core::Logic;

use super::{DipDef, FF_UNKNOWN, Pins, agreed, and, ff_settle, jk_next, not, or, xor};

/// Gates of the common quad 2-input pinout: (A, B, Y) pin numbers.
const QUAD2: [(u8, u8, u8); 4] = [(1, 2, 3), (4, 5, 6), (9, 10, 8), (12, 13, 11)];
/// The 7402's quad 2-input pinout, outputs first.
const QUAD2_NOR: [(u8, u8, u8); 4] = [(2, 3, 1), (5, 6, 4), (8, 9, 10), (11, 12, 13)];
/// Hex inverter pinout: (A, Y).
const HEX: [(u8, u8); 6] = [(1, 2), (3, 4), (5, 6), (9, 8), (11, 10), (13, 12)];
/// Triple 3-input pinout: (A, B, C, Y).
const TRIPLE3: [(u8, u8, u8, u8); 3] = [(1, 2, 13, 12), (3, 4, 5, 6), (9, 10, 11, 8)];
/// Dual 4-input pinout: (A, B, C, D, Y).
const DUAL4: [(u8, u8, u8, u8, u8); 2] = [(1, 2, 4, 5, 6), (9, 10, 12, 13, 8)];

const QUAD2_PINOUT: &str = "1A 1B >1Y 2A 2B >2Y GND >3Y 3A 3B >4Y 4A 4B VCC";
const QUAD2_OC_PINOUT: &str = "1A 1B %1Y 2A 2B %2Y GND %3Y 3A 3B %4Y 4A 4B VCC";
const HEX_PINOUT: &str = "1A >1Y 2A >2Y 3A >3Y GND >4Y 4A >5Y 5A >6Y 6A VCC";
const HEX_OC_PINOUT: &str = "1A %1Y 2A %2Y 3A %3Y GND %4Y 4A %5Y 5A %6Y 6A VCC";
const TRIPLE3_PINOUT: &str = "1A 1B 2A 2B 2C >2Y GND >3Y 3A 3B 3C >1Y 1C VCC";
const DUAL4_PINOUT: &str = "1A 1B NC 1C 1D >1Y GND >2Y 2A 2B NC 2C 2D VCC";

fn quad2(p: &mut Pins, gates: &[(u8, u8, u8)], f: fn(Logic, Logic) -> Logic) {
    for &(a, b, y) in gates {
        let out = f(p.get(a), p.get(b));
        p.set(y, out);
    }
}

fn nand2(a: Logic, b: Logic) -> Logic {
    not(and(&[a, b]))
}
fn and2(a: Logic, b: Logic) -> Logic {
    and(&[a, b])
}
fn or2(a: Logic, b: Logic) -> Logic {
    or(&[a, b])
}
fn nor2(a: Logic, b: Logic) -> Logic {
    not(or(&[a, b]))
}
fn xnor2(a: Logic, b: Logic) -> Logic {
    not(xor(a, b))
}

fn hex(p: &mut Pins, invert: bool) {
    for (a, y) in HEX {
        let v = p.get(a);
        p.set(y, if invert { not(v) } else { and(&[v]) });
    }
}

fn triple3(p: &mut Pins, f: fn(&[Logic]) -> Logic, invert: bool) {
    for (a, b, c, y) in TRIPLE3 {
        let v = f(&[p.get(a), p.get(b), p.get(c)]);
        p.set(y, if invert { not(v) } else { v });
    }
}

fn dual4(p: &mut Pins, invert: bool) {
    for (a, b, c, d, y) in DUAL4 {
        let v = and(&[p.get(a), p.get(b), p.get(c), p.get(d)]);
        p.set(y, if invert { not(v) } else { v });
    }
}

/// One D flip-flop with asynchronous active-low preset and clear (7474).
fn d_ff(p: &mut Pins, slot: usize, [clr, d, clk, pre, q, nq]: [u8; 6]) {
    let clocked = p.rose(clk).hold(p.state[slot], p.level(d).map_or(FF_UNKNOWN, u64::from), FF_UNKNOWN);
    ff_settle(p, slot, active_low(p, pre), active_low(p, clr), clocked, [q, nq]);
}

/// One J-K flip-flop clocked on the falling edge, with asynchronous
/// active-low preset and clear (0 for a pin the chip lacks).
fn jk_ff(p: &mut Pins, slot: usize, [j, k, clk, pre, clr, q, nq]: [u8; 7]) {
    let held = p.state[slot];
    let clocked = p.fell(clk).hold(held, jk_next(held, p.level(j), p.level(k)), FF_UNKNOWN);
    let async_pin = |n: u8| if n == 0 { Some(false) } else { active_low(p, n) };
    let (pre_on, clr_on) = (async_pin(pre), async_pin(clr));
    ff_settle(p, slot, pre_on, clr_on, clocked, [q, nq]);
}

/// Loads `d` into `state[slot]` on a rising edge of `clk` when `load`. If
/// the data is unknown the register then reads X, remembered in
/// `state[slot + 1]`.
pub(super) fn load_register(p: &mut Pins, slot: usize, d: &[u8], clk: u8, load: bool) {
    p.on(p.rose(clk).when(load), [slot, slot + 1], |p| set_register(p, slot, d));
}

/// The register in `state[slot]` as a bus value (`None` when unknown).
pub(super) fn register(p: &Pins, slot: usize) -> Option<u64> {
    (p.state[slot + 1] == 0).then_some(p.state[slot])
}

/// Drives `pins` from a register, or Z when `enabled` is false, or X when
/// the enable is unknown.
pub(super) fn drive_tristate(p: &mut Pins, pins: &[u8], value: Option<u64>, enabled: Option<bool>) {
    match enabled {
        Some(true) => p.set_bus(pins, value),
        Some(false) => p.set_all(pins, Logic::Z),
        None => p.set_all(pins, Logic::X),
    }
}

/// Active-low enable: `Some(true)` when the pin is low.
pub(super) fn active_low(p: &Pins, n: u8) -> Option<bool> {
    p.level(n).map(|v| !v)
}

/// Both active-low enables asserted.
pub(super) fn both_low(p: &Pins, a: u8, b: u8) -> Option<bool> {
    match (p.level(a), p.level(b)) {
        (Some(true), _) | (_, Some(true)) => Some(false),
        (Some(false), Some(false)) => Some(true),
        _ => None,
    }
}

/// A decoder: drives `outs[select]` low and the rest high when enabled.
fn decode(p: &mut Pins, select: Option<u64>, enabled: Option<bool>, outs: &[u8]) {
    for (i, &y) in outs.iter().enumerate() {
        let level = match (enabled, select) {
            (Some(false), _) => Logic::One,
            (Some(true), Some(s)) => Logic::from(s != i as u64),
            _ => Logic::X,
        };
        p.set(y, level);
    }
}

/// Like [`decode`], but the picked output goes high and the rest low.
fn decode_high(p: &mut Pins, select: Option<u64>, enabled: Option<bool>, outs: &[u8]) {
    for (i, &y) in outs.iter().enumerate() {
        let level = match (enabled, select) {
            (Some(false), _) => Logic::Zero,
            (Some(true), Some(s)) => Logic::from(s == i as u64),
            _ => Logic::X,
        };
        p.set(y, level);
    }
}

/// 7-segment patterns (a..g in bits 0..6) for the 7447/7448 inputs 0-15.
const SEGMENTS: [u8; 16] = [
    0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111100, 0b0000111, 0b1111111,
    0b1100111, 0b1011000, 0b1001100, 0b1100010, 0b1101001, 0b1111000, 0b0000000,
];

/// The ripple blanking output that shares a pin with the blanking input
/// (`BI/RBO`), for a decoder that blanks a zero by `ripple` (`None`:
/// unknown). Low blanks the digit, whichever side pulls it low. The chips
/// hold the pin high only weakly; here they let go of it, and the next
/// chip's input reads that as high. They pull it low weakly too, so that it
/// may be tied high, along with other inputs, by whoever does not need it.
///
/// Returns whether the digit is dark.
fn ripple_blanking(p: &mut Pins, pin: u8, ripple: Option<bool>) -> Option<bool> {
    p.set(
        pin,
        match ripple {
            Some(true) => Logic::Zero,
            Some(false) => Logic::Z,
            None => Logic::X,
        },
    );
    if p.low(pin) || ripple == Some(true) {
        Some(true)
    } else if p.high(pin) && ripple == Some(false) {
        Some(false)
    } else {
        None
    }
}

/// 7447 / 7448: BCD to 7-segment. `active_low`: the 7447's outputs.
fn seven_segment(p: &mut Pins, active_low: bool) {
    // B C ~LT ~BI/RBO ~RBI D A GND e d c b a g f VCC
    const SEG_PINS: [u8; 7] = [13, 12, 11, 10, 9, 15, 14];
    let code = p.bus(&[7, 1, 2, 6]);
    let test = p.level(3).map(|lt| !lt);
    // A zero goes dark while ~RBI is low, but not in a lamp test.
    let ripple = match (test, p.level(5), code.map(|c| c == 0)) {
        (Some(true), ..) | (_, Some(true), _) | (.., Some(false)) => Some(false),
        (Some(false), Some(false), Some(true)) => Some(true),
        _ => None,
    };
    let pattern = match (ripple_blanking(p, 4, ripple), test) {
        (Some(true), _) => Some(0),
        (Some(false), Some(true)) => Some(0x7f),
        (Some(false), Some(false)) => code.map(|c| SEGMENTS[c as usize]),
        _ => None,
    };
    for (i, &pin) in SEG_PINS.iter().enumerate() {
        let level = match pattern {
            Some(bits) => Logic::from((bits >> i & 1 == 1) != active_low),
            None => Logic::X,
        };
        p.set(pin, level);
    }
}

/// 7-segment patterns (a..g in bits 0..6) for the 9368, 0 to F.
const HEX_SEGMENTS: [u8; 16] = [
    0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111101, 0b0000111, 0b1111111,
    0b1100111, 0b1110111, 0b1111100, 0b0111001, 0b1011110, 0b1111001, 0b1110001,
];

/// 9368: hexadecimal to 7-segment, with a latch.
fn hex_segment(p: &mut Pins) {
    // A1 A2 ~LE ~RBO ~RBI A3 A0 GND e d c b a g f VCC
    const A: [u8; 4] = [7, 1, 2, 6];
    const SEG_PINS: [u8; 7] = [13, 12, 11, 10, 9, 15, 14];
    match p.level(3) {
        Some(false) => set_register(p, 0, &A),
        None if p.bus(&A) != register(p, 0) => p.state[1] = 1,
        _ => {}
    }
    let code = register(p, 0);
    // A zero goes dark while ~RBI is low.
    let zero = code.map(|c| c == 0);
    let ripple = match (p.level(5), zero) {
        (Some(true), _) | (_, Some(false)) => Some(false),
        (Some(false), Some(true)) => Some(true),
        _ => None,
    };
    let pattern = match ripple_blanking(p, 4, ripple) {
        Some(true) => Some(0),
        Some(false) => code.map(|c| HEX_SEGMENTS[c as usize] as u64),
        None => None,
    };
    p.set_bus(&SEG_PINS, pattern);
}

/// 74160-74163: synchronous 4-bit counters. `decade`: count 0-9.
/// `sync_clear`: clear on the clock edge (74162/74163) rather than at once.
fn sync_counter(p: &mut Pins, decade: bool, sync_clear: bool) {
    // ~CLR CLK A B C D ENP GND ~LOAD ENT QD QC QB QA RCO VCC
    const D: [u8; 4] = [3, 4, 5, 6];
    const Q: [u8; 4] = [14, 13, 12, 11];
    let max = if decade { 9 } else { 15 };
    if !sync_clear && p.low(1) {
        p.state[0] = 0;
        p.state[1] = 0;
    } else {
        p.on(p.rose(2), [0, 1], |p| {
            if sync_clear && p.low(1) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else if p.low(9) {
                set_register(p, 0, &D);
            } else if p.high(7) && p.high(10) {
                p.state[0] = if p.state[0] >= max { 0 } else { p.state[0] + 1 };
            } else if !(p.low(7) || p.low(10)) {
                p.state[1] = 1; // count enable unknown
            }
        });
    }
    let q = register(p, 0);
    p.set_bus(&Q, q);
    let rco = match (p.level(10), q) {
        (Some(false), _) => Logic::Zero,
        (_, Some(v)) if v != max => Logic::Zero,
        (Some(true), Some(_)) => Logic::One,
        _ => Logic::X,
    };
    p.set(15, rco);
}

/// 74192 / 74193: up / down counters with asynchronous load and clear.
fn up_down_counter(p: &mut Pins, decade: bool) {
    // B QB QA DOWN UP QC QD GND D C ~LOAD ~CO ~BO CLR A VCC
    const D: [u8; 4] = [15, 1, 10, 9];
    const Q: [u8; 4] = [3, 2, 6, 7];
    let max = if decade { 9 } else { 15 };
    if p.high(14) {
        p.state[0] = 0;
        p.state[1] = 0;
    } else if p.low(11) {
        match p.bus(&D) {
            Some(v) => {
                p.state[0] = v;
                p.state[1] = 0;
            }
            None => p.state[1] = 1,
        }
    } else {
        p.on(p.rose(5).when(p.level(4)), [0, 1], |p| {
            p.state[0] = if p.state[0] >= max { 0 } else { p.state[0] + 1 };
        });
        p.on(p.rose(4).when(p.level(5)), [0, 1], |p| {
            p.state[0] = if p.state[0] == 0 { max } else { p.state[0] - 1 };
        });
    }
    let q = register(p, 0);
    p.set_bus(&Q, q);
    // Low while the count is at its end and the clock is low.
    for (clk, end, out) in [(5, max, 12), (4, 0, 13)] {
        let level = match (q, p.level(clk)) {
            (_, Some(true)) => Logic::One,
            (Some(v), _) if v != end => Logic::One,
            (Some(_), Some(false)) => Logic::Zero,
            _ => Logic::X,
        };
        p.set(out, level);
    }
}

/// 74181 in the active-high data convention.
fn alu_74181(p: &mut Pins) {
    // B0 A0 S3 S2 S1 S0 Cn M F0 F1 F2 GND F3 A=B ~P Cn+4 ~G B3 A3 B2 A2 B1 A1 VCC
    let a = p.bus(&[2, 23, 21, 19]);
    let b = p.bus(&[1, 22, 20, 18]);
    let s = p.bus(&[6, 5, 4, 3]);
    let m = p.level(8);
    // Logic functions have no carry in.
    let cn = if m == Some(true) { m } else { p.level(7) };
    let (Some(a), Some(b), Some(s), Some(m), Some(cn)) = (a, b, s, m, cn) else {
        p.set_all(&[9, 10, 11, 13, 14, 15, 16, 17], Logic::X);
        return;
    };
    let bit = |n: u64| s >> n & 1 == 1;
    let nb = !b & 0xf;
    let mask = |on: bool| if on { 0xf } else { 0 };
    // The chip's per-bit propagate (x) and generate (y) terms.
    let x = (a | (b & mask(bit(0))) | (nb & mask(bit(1)))) & 0xf;
    let y = a & ((nb & mask(bit(2))) | (b & mask(bit(3)))) & 0xf;
    let carry_in = !cn as u64; // Cn is active low with active-high data
    let (f, carry_out) = if m {
        (!(x ^ y) & 0xf, false)
    } else {
        let sum = x + y + carry_in;
        (sum & 0xf, sum > 0xf)
    };
    p.set_bus(&[9, 10, 11, 13], Some(f));
    p.set(14, if f == 0xf { Logic::One } else { Logic::Zero });
    p.set_bool(16, !carry_out);
    p.set_bool(15, x != 0xf);
    let g = (0..4).any(|i| y >> i & 1 == 1 && (i + 1..4).all(|j| x >> j & 1 == 1));
    p.set_bool(17, !g);
}

/// 7485: 4-bit magnitude comparator with cascade inputs.
fn comparator_7485(p: &mut Pins) {
    // B3 A<Bi A=Bi A>Bi A>Bo A=Bo A<Bo GND B0 A0 B1 A1 A2 B2 A3 VCC
    let a = p.bus(&[10, 12, 13, 15]);
    let b = p.bus(&[9, 11, 14, 1]);
    let (gt, eq, lt) = match (a, b) {
        (Some(a), Some(b)) if a > b => (Some(true), Some(false), Some(false)),
        (Some(a), Some(b)) if a < b => (Some(false), Some(false), Some(true)),
        (Some(_), Some(_)) => match (p.level(4), p.level(3), p.level(2)) {
            (_, Some(true), _) => (Some(false), Some(true), Some(false)),
            (Some(g), Some(false), Some(l)) if g != l => (Some(g), Some(false), Some(l)),
            (Some(true), Some(false), Some(true)) => (Some(false), Some(false), Some(false)),
            (Some(false), Some(false), Some(false)) => (Some(true), Some(false), Some(true)),
            _ => (None, None, None),
        },
        _ => (None, None, None),
    };
    for (pin, v) in [(5, gt), (6, eq), (7, lt)] {
        p.set(pin, v.map_or(Logic::X, Logic::from));
    }
}

/// Both pins high.
fn both_high(p: &Pins, a: u8, b: u8) -> Option<bool> {
    match and(&[p.get(a), p.get(b)]) {
        Logic::Zero => Some(false),
        Logic::One => Some(true),
        _ => None,
    }
}

/// A ripple counter of `states` states in `state[slot]`, unknown while
/// `state[slot + 1]` is not 0, that counts on the falling edge of `clk`.
/// Each of `sets` makes it that number while it is asserted, the first
/// before the others.
fn ripple(p: &mut Pins, slot: usize, clk: u8, states: u64, sets: &[(Option<bool>, u64)]) {
    p.on(p.fell(clk), [slot, slot + 1], |p| p.state[slot] = (p.state[slot] + 1) % states);
    let counted = register(p, slot);
    let count = sets.iter().rev().fold(counted, |count, &(set, to)| match set {
        Some(true) => Some(to),
        None if count != Some(to) => None,
        _ => count,
    });
    p.state[slot] = count.unwrap_or(0);
    p.state[slot + 1] = count.is_none() as u64;
}

/// 74190 / 74191: up / down counters with one clock and asynchronous load.
fn up_down_mode_counter(p: &mut Pins, decade: bool) {
    // B QB QA ~CTEN D/~U QC QD GND D C ~LOAD MAX/MIN ~RCO CLK A VCC
    const D: [u8; 4] = [15, 1, 10, 9];
    let max = if decade { 9 } else { 15 };
    match p.level(11) {
        Some(false) => set_register(p, 0, &D),
        load => {
            p.on(p.rose(14).when(active_low(p, 4)), [0, 1], |p| {
                p.state[0] = match p.level(5) {
                    Some(false) if p.state[0] >= max => 0,
                    Some(false) => p.state[0] + 1,
                    Some(true) if p.state[0] == 0 => max,
                    Some(true) => p.state[0] - 1,
                    None => {
                        p.state[1] = 1;
                        0
                    }
                };
            });
            if load.is_none() && register(p, 0) != p.bus(&D) {
                p.state[1] = 1;
            }
        }
    }
    let count = register(p, 0);
    p.set_bus(&[3, 2, 6, 7], count);
    let at_end = match (count, p.level(5)) {
        (Some(count), Some(down)) => Logic::from(count == if down { 0 } else { max }),
        (Some(count), None) if count != 0 && count != max => Logic::Zero,
        _ => Logic::X,
    };
    p.set(12, at_end);
    // Low with the clock at the end of the count, while it is enabled.
    let carry = and(&[at_end, not(p.get(4)), not(p.get(14))]);
    p.set(13, not(carry));
}

/// 74148: the number of the highest input that is low, all active low.
fn priority_encoder(x: u64) -> u64 {
    // ~0 to ~7 and ~EI; ~A0 to ~A2, ~GS, ~EO.
    let low = !x & 0xff;
    match (x >> 8, low) {
        (1, _) => 0b11111,
        (_, 0) => 0b01111,
        _ => 0b10000 | (!low.ilog2() as u64 & 7),
    }
}

/// 74259: eight latches, one of them addressed.
fn addressable_latch(p: &mut Pins) {
    // S0 to S2, D, ~G, ~CLR. state[1] has the latches that are unknown.
    let held = (p.state[0], p.state[1]);
    let next = |x: u64| {
        let (bit, d) = (1 << (x & 7), (x >> 3 & 1) << (x & 7));
        // Those that keep what they hold.
        let kept = match x >> 4 {
            0b00 | 0b01 => 0,
            0b10 => !bit,
            _ => !0,
        };
        let d = if x >> 4 & 1 == 0 { d } else { 0 };
        (held.0 & kept | d, held.1 & kept)
    };
    (p.state[0], p.state[1]) = agreed(p.possible(&[1, 2, 3, 13, 14, 15]).map(next));
    p.set_bits(&[4, 5, 6, 7, 9, 10, 11, 12], p.state[0], p.state[1]);
}

/// 74299: 8-bit universal shift register, whose inputs are its outputs.
fn universal_register(p: &mut Pins) {
    // Bit 0 is QA. state[1] has the bits that are unknown.
    const IO: [u8; 8] = [7, 13, 6, 14, 5, 15, 4, 16];
    p.on_bits(p.rose(12), [0, 1], |p| {
        let (held, unknown) = (p.state[0], p.state[1]);
        // SR goes in at QA, and SL at QH.
        let ((sr, sr_x), (sl, sl_x)) = (p.bits(&[11]), p.bits(&[18]));
        let loaded = p.bits(&IO);
        let next = |mode| match mode {
            0 => (held, unknown),
            1 => ((held << 1 | sr) & 0xff, (unknown << 1 | sr_x) & 0xff),
            2 => (held >> 1 | sl << 7, unknown >> 1 | sl_x << 7),
            _ => loaded,
        };
        (p.state[0], p.state[1]) = agreed(p.possible(&[1, 19]).map(next));
    });
    match p.level(9) {
        Some(false) => p.state[..2].fill(0),
        None => p.state[1] |= p.state[0],
        _ => {}
    }
    // The outputs are off while it is set to load.
    match or(&[p.get(2), p.get(3), and(&[p.get(1), p.get(19)])]) {
        Logic::Zero => p.set_bits(&IO, p.state[0], p.state[1]),
        Logic::One => p.set_all(&IO, Logic::Z),
        _ => p.set_all(&IO, Logic::X),
    }
    p.set_bits(&[8], p.state[0], p.state[1]);
    p.set_bits(&[17], p.state[0] >> 7, p.state[1] >> 7);
}

/// 74670: four words of 4 bits, written and read at addresses of their own.
fn register_file(p: &mut Pins) {
    // The words are in state[0], and which of their bits are unknown in
    // state[1]. Written while ~GW is low: ~GW, WA WB, D1 to D4.
    let held = (p.state[0], p.state[1]);
    let next = |x: u64| {
        let at = (x >> 1 & 3) * 4;
        match x & 1 {
            0 => (held.0 & !(0xf << at) | (x >> 3) << at, held.1 & !(0xf << at)),
            _ => held,
        }
    };
    (p.state[0], p.state[1]) = agreed(p.possible(&[12, 14, 13, 15, 1, 2, 3]).map(next));
    const Q: [u8; 4] = [10, 9, 7, 6];
    match active_low(p, 11) {
        Some(true) => {
            let words = (p.state[0], p.state[1]);
            let word = |at: u64| (words.0 >> (4 * at) & 0xf, words.1 >> (4 * at) & 0xf);
            let (value, unknown) = agreed(p.possible(&[5, 4]).map(word));
            p.set_bits(&Q, value, unknown);
        }
        enabled => drive_tristate(p, &Q, None, enabled),
    }
}

pub static TTL: &[DipDef] = &[
    DipDef {
        name: "7400",
        description: "Quad 2-input NAND gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 10,
        eval: |p| quad2(p, &QUAD2, nand2),
    },
    DipDef {
        name: "7402",
        description: "Quad 2-input NOR gate",
        pinout: ">1Y 1A 1B >2Y 2A 2B GND 3A 3B >3Y 4A 4B >4Y VCC",
        delay_ns: 10,
        eval: |p| quad2(p, &QUAD2_NOR, nor2),
    },
    DipDef {
        name: "7403",
        description: "Quad 2-input NAND gate, open-collector outputs",
        pinout: QUAD2_OC_PINOUT,
        delay_ns: 15,
        eval: |p| quad2(p, &QUAD2, nand2),
    },
    DipDef {
        name: "7404",
        description: "Hex inverter",
        pinout: HEX_PINOUT,
        delay_ns: 10,
        eval: |p| hex(p, true),
    },
    DipDef {
        name: "7405",
        description: "Hex inverter, open-collector outputs",
        pinout: HEX_OC_PINOUT,
        delay_ns: 15,
        eval: |p| hex(p, true),
    },
    DipDef {
        name: "7406",
        description: "Hex inverter buffer / driver, open-collector high-voltage outputs",
        pinout: HEX_OC_PINOUT,
        delay_ns: 15,
        eval: |p| hex(p, true),
    },
    DipDef {
        name: "7407",
        description: "Hex buffer / driver, open-collector high-voltage outputs",
        pinout: HEX_OC_PINOUT,
        delay_ns: 15,
        eval: |p| hex(p, false),
    },
    DipDef {
        name: "7408",
        description: "Quad 2-input AND gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 10,
        eval: |p| quad2(p, &QUAD2, and2),
    },
    DipDef {
        name: "7409",
        description: "Quad 2-input AND gate, open-collector outputs",
        pinout: QUAD2_OC_PINOUT,
        delay_ns: 15,
        eval: |p| quad2(p, &QUAD2, and2),
    },
    DipDef {
        name: "7410",
        description: "Triple 3-input NAND gate",
        pinout: TRIPLE3_PINOUT,
        delay_ns: 10,
        eval: |p| triple3(p, and, true),
    },
    DipDef {
        name: "7411",
        description: "Triple 3-input AND gate",
        pinout: TRIPLE3_PINOUT,
        delay_ns: 10,
        eval: |p| triple3(p, and, false),
    },
    DipDef {
        name: "7414",
        description: "Hex Schmitt-trigger inverter",
        pinout: HEX_PINOUT,
        delay_ns: 15,
        eval: |p| hex(p, true),
    },
    DipDef {
        name: "7420",
        description: "Dual 4-input NAND gate",
        pinout: DUAL4_PINOUT,
        delay_ns: 10,
        eval: |p| dual4(p, true),
    },
    DipDef {
        name: "7421",
        description: "Dual 4-input AND gate",
        pinout: DUAL4_PINOUT,
        delay_ns: 10,
        eval: |p| dual4(p, false),
    },
    DipDef {
        name: "7427",
        description: "Triple 3-input NOR gate",
        pinout: TRIPLE3_PINOUT,
        delay_ns: 10,
        eval: |p| triple3(p, or, true),
    },
    DipDef {
        name: "7430",
        description: "8-input NAND gate",
        pinout: "A B C D E F GND >Y NC NC G H NC VCC",
        delay_ns: 10,
        eval: |p| {
            let v = and(&[1, 2, 3, 4, 5, 6, 11, 12].map(|n| p.get(n)));
            p.set(8, not(v));
        },
    },
    DipDef {
        name: "7432",
        description: "Quad 2-input OR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 12,
        eval: |p| quad2(p, &QUAD2, or2),
    },
    DipDef {
        name: "7447",
        description: "BCD to 7-segment decoder / driver, open-collector active-low outputs; ~BI is also the ripple blanking output",
        pinout: "B C ~LT &~BI ~RBI D A GND %e %d %c %b %a %g %f VCC",
        delay_ns: 50,
        eval: |p| seven_segment(p, true),
    },
    DipDef {
        name: "7448",
        description: "BCD to 7-segment decoder, active-high outputs; ~BI is also the ripple blanking output",
        pinout: "B C ~LT &~BI ~RBI D A GND >e >d >c >b >a >g >f VCC",
        delay_ns: 50,
        eval: |p| seven_segment(p, false),
    },
    DipDef {
        name: "7474",
        description: "Dual D flip-flop with preset and clear, rising edge",
        pinout: "~1CLR 1D 1CLK ~1PRE >1Q >~1Q GND >~2Q >2Q ~2PRE 2CLK 2D ~2CLR VCC",
        delay_ns: 20,
        eval: |p| {
            d_ff(p, 0, [1, 2, 3, 4, 5, 6]);
            d_ff(p, 1, [13, 12, 11, 10, 9, 8]);
        },
    },
    DipDef {
        name: "7476",
        description: "Dual J-K flip-flop with preset and clear, falling edge",
        pinout: "1CLK ~1PRE ~1CLR 1J VCC 2CLK ~2PRE ~2CLR 2J >~2Q >2Q 2K GND >~1Q >1Q 1K",
        delay_ns: 20,
        eval: |p| {
            jk_ff(p, 0, [4, 16, 1, 2, 3, 15, 14]);
            jk_ff(p, 1, [9, 12, 6, 7, 8, 11, 10]);
        },
    },
    DipDef {
        name: "7483",
        description: "4-bit binary full adder with fast carry",
        pinout: "A4 >S3 A3 B3 VCC >S2 B2 A2 >S1 A1 B1 GND C0 >C4 >S4 B4",
        delay_ns: 20,
        eval: |p| {
            // A1 to A4, B1 to B4, C0; S1 to S4, C4.
            let inputs = [10, 8, 3, 1, 11, 7, 4, 16, 13];
            p.work_out(&inputs, &[9, 6, 2, 15, 14], |x| (x & 0xf) + (x >> 4 & 0xf) + (x >> 8));
        },
    },
    DipDef {
        name: "7485",
        description: "4-bit magnitude comparator",
        pinout: "B3 A<Bi A=Bi A>Bi >A>Bo >A=Bo >A<Bo GND B0 A0 B1 A1 A2 B2 A3 VCC",
        delay_ns: 25,
        eval: comparator_7485,
    },
    DipDef {
        name: "7486",
        description: "Quad 2-input XOR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 12,
        eval: |p| quad2(p, &QUAD2, xor),
    },
    DipDef {
        name: "7490",
        description: "Decade ripple counter (divide by 2 and divide by 5)",
        pinout: "CKB R0(1) R0(2) NC VCC R9(1) R9(2) >QC >QB GND >QD >QA NC CKA",
        delay_ns: 16,
        eval: |p| {
            // The two counters are in state[0] and state[2]. Set to 9 goes
            // before reset.
            let (nine, zero) = (both_high(p, 6, 7), both_high(p, 2, 3));
            ripple(p, 0, 14, 2, &[(nine, 1), (zero, 0)]);
            ripple(p, 2, 1, 5, &[(nine, 4), (zero, 0)]);
            let (a, bcd) = (register(p, 0), register(p, 2));
            p.set_bus(&[12], a);
            p.set_bus(&[9, 8, 11], bcd);
        },
    },
    DipDef {
        name: "7493",
        description: "4-bit binary ripple counter (divide by 2 and divide by 8)",
        pinout: "CKB R0(1) R0(2) NC VCC NC NC >QC >QB GND >QD >QA NC CKA",
        delay_ns: 16,
        eval: |p| {
            // The two counters are in state[0] and state[2].
            if p.high(2) && p.high(3) {
                p.state[..4].fill(0);
            } else {
                p.on(p.fell(14), [0, 1], |p| p.state[0] ^= 1);
                p.on(p.fell(1), [2, 3], |p| p.state[2] = (p.state[2] + 1) & 7);
            }
            let (a, bcd) = (register(p, 0), register(p, 2));
            p.set_bus(&[12], a);
            p.set_bus(&[9, 8, 11], bcd);
        },
    },
    DipDef {
        name: "74107",
        description: "Dual J-K flip-flop with clear, falling edge",
        pinout: "1J >~1Q >1Q 1K >2Q >~2Q GND 2J 2CLK ~2CLR 2K 1CLK ~1CLR VCC",
        delay_ns: 20,
        eval: |p| {
            jk_ff(p, 0, [1, 4, 12, 0, 13, 3, 2]);
            jk_ff(p, 1, [8, 11, 9, 0, 10, 5, 6]);
        },
    },
    DipDef {
        name: "74112",
        description: "Dual J-K flip-flop with preset and clear, falling edge",
        pinout: "1CLK 1K 1J ~1PRE >1Q >~1Q >~2Q GND >2Q ~2PRE 2J 2K 2CLK ~2CLR ~1CLR VCC",
        delay_ns: 20,
        eval: |p| {
            jk_ff(p, 0, [3, 2, 1, 4, 15, 5, 6]);
            jk_ff(p, 1, [11, 12, 13, 10, 14, 9, 7]);
        },
    },
    DipDef {
        name: "74125",
        description: "Quad tri-state buffer, active-low enables",
        pinout: "~1OE 1A }1Y ~2OE 2A }2Y GND }3Y 3A ~3OE }4Y 4A ~4OE VCC",
        delay_ns: 10,
        eval: |p| {
            for (oe, a, y) in [(1, 2, 3), (4, 5, 6), (10, 9, 8), (13, 12, 11)] {
                let v = p.bus(&[a]);
                drive_tristate(p, &[y], v, active_low(p, oe));
            }
        },
    },
    DipDef {
        name: "74126",
        description: "Quad tri-state buffer, active-high enables",
        pinout: "1OE 1A }1Y 2OE 2A }2Y GND }3Y 3A 3OE }4Y 4A 4OE VCC",
        delay_ns: 10,
        eval: |p| {
            for (oe, a, y) in [(1, 2, 3), (4, 5, 6), (10, 9, 8), (13, 12, 11)] {
                let v = p.bus(&[a]);
                drive_tristate(p, &[y], v, p.level(oe));
            }
        },
    },
    DipDef {
        name: "74132",
        description: "Quad 2-input NAND Schmitt trigger",
        pinout: QUAD2_PINOUT,
        delay_ns: 15,
        eval: |p| quad2(p, &QUAD2, nand2),
    },
    DipDef {
        name: "74138",
        description: "3-to-8 line decoder / demultiplexer, active-low outputs",
        pinout: "A B C ~G2A ~G2B G1 >~Y7 GND >~Y6 >~Y5 >~Y4 >~Y3 >~Y2 >~Y1 >~Y0 VCC",
        delay_ns: 21,
        eval: |p| {
            let enabled = match (p.level(6), both_low(p, 4, 5)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
            let select = p.bus(&[1, 2, 3]);
            decode(p, select, enabled, &[15, 14, 13, 12, 11, 10, 9, 7]);
        },
    },
    DipDef {
        name: "74139",
        description: "Dual 2-to-4 line decoder / demultiplexer, active-low outputs",
        pinout: "~1G 1A 1B >~1Y0 >~1Y1 >~1Y2 >~1Y3 GND >~2Y3 >~2Y2 >~2Y1 >~2Y0 2B 2A ~2G VCC",
        delay_ns: 21,
        eval: |p| {
            let (s1, e1) = (p.bus(&[2, 3]), active_low(p, 1));
            decode(p, s1, e1, &[4, 5, 6, 7]);
            let (s2, e2) = (p.bus(&[14, 13]), active_low(p, 15));
            decode(p, s2, e2, &[12, 11, 10, 9]);
        },
    },
    DipDef {
        name: "74148",
        description: "8-to-3 line priority encoder, active low",
        pinout: "~4 ~5 ~6 ~7 ~EI >~A2 >~A1 GND >~A0 ~0 ~1 ~2 ~3 >~GS >~EO VCC",
        delay_ns: 15,
        eval: |p| p.work_out(&[10, 11, 12, 13, 1, 2, 3, 4, 5], &[9, 7, 6, 14, 15], priority_encoder),
    },
    DipDef {
        name: "74151",
        description: "8-to-1 data selector / multiplexer",
        pinout: "D3 D2 D1 D0 >Y >W ~G GND C B A D7 D6 D5 D4 VCC",
        delay_ns: 20,
        eval: |p| {
            const D: [u8; 8] = [4, 3, 2, 1, 15, 14, 13, 12];
            let y = match (active_low(p, 7), p.bus(&[11, 10, 9])) {
                (Some(false), _) => Logic::Zero,
                (Some(true), Some(s)) => and(&[p.get(D[s as usize])]),
                _ => Logic::X,
            };
            p.set(5, y);
            p.set(6, not(y));
        },
    },
    DipDef {
        name: "74153",
        description: "Dual 4-to-1 data selector / multiplexer",
        pinout: "~1G B 1C3 1C2 1C1 1C0 >1Y GND >2Y 2C0 2C1 2C2 2C3 A ~2G VCC",
        delay_ns: 20,
        eval: |p| {
            let s = p.bus(&[14, 2]);
            for (g, data, y) in [(1, [6, 5, 4, 3], 7), (15, [10, 11, 12, 13], 9)] {
                let out = match (active_low(p, g), s) {
                    (Some(false), _) => Logic::Zero,
                    (Some(true), Some(s)) => and(&[p.get(data[s as usize])]),
                    _ => Logic::X,
                };
                p.set(y, out);
            }
        },
    },
    DipDef {
        name: "74154",
        description: "4-to-16 line decoder / demultiplexer, active-low outputs",
        pinout: ">~Y0 >~Y1 >~Y2 >~Y3 >~Y4 >~Y5 >~Y6 >~Y7 >~Y8 >~Y9 >~Y10 GND \
                 >~Y11 >~Y12 >~Y13 >~Y14 >~Y15 ~G1 ~G2 D C B A VCC",
        delay_ns: 23,
        eval: |p| {
            let (s, e) = (p.bus(&[23, 22, 21, 20]), both_low(p, 18, 19));
            decode(p, s, e, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17]);
        },
    },
    DipDef {
        name: "74157",
        description: "Quad 2-to-1 data selector / multiplexer",
        pinout: "S 1A 1B >1Y 2A 2B >2Y GND >3Y 3B 3A >4Y 4B 4A ~G VCC",
        delay_ns: 14,
        eval: |p| mux_157(p, false),
    },
    DipDef {
        name: "74158",
        description: "Quad 2-to-1 data selector / multiplexer, inverting outputs",
        pinout: "S 1A 1B >1Y 2A 2B >2Y GND >3Y 3B 3A >4Y 4B 4A ~G VCC",
        delay_ns: 14,
        eval: |p| mux_157(p, true),
    },
    DipDef {
        name: "74160",
        description: "Synchronous decade counter, asynchronous clear",
        pinout: "~CLR CLK A B C D ENP GND ~LOAD ENT >QD >QC >QB >QA >RCO VCC",
        delay_ns: 20,
        eval: |p| sync_counter(p, true, false),
    },
    DipDef {
        name: "74161",
        description: "Synchronous 4-bit binary counter, asynchronous clear",
        pinout: "~CLR CLK A B C D ENP GND ~LOAD ENT >QD >QC >QB >QA >RCO VCC",
        delay_ns: 20,
        eval: |p| sync_counter(p, false, false),
    },
    DipDef {
        name: "74162",
        description: "Synchronous decade counter, synchronous clear",
        pinout: "~CLR CLK A B C D ENP GND ~LOAD ENT >QD >QC >QB >QA >RCO VCC",
        delay_ns: 20,
        eval: |p| sync_counter(p, true, true),
    },
    DipDef {
        name: "74163",
        description: "Synchronous 4-bit binary counter, synchronous clear",
        pinout: "~CLR CLK A B C D ENP GND ~LOAD ENT >QD >QC >QB >QA >RCO VCC",
        delay_ns: 20,
        eval: |p| sync_counter(p, false, true),
    },
    DipDef {
        name: "74164",
        description: "8-bit serial-in, parallel-out shift register",
        pinout: "A B >QA >QB >QC >QD GND CLK ~CLR >QE >QF >QG >QH VCC",
        delay_ns: 20,
        eval: |p| {
            if p.low(9) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                p.on_bits(p.rose(8), [0, 1], |p| {
                    let input = and(&[p.get(1), p.get(2)]);
                    // Unknown bits are tracked in state[1].
                    p.state[0] = (p.state[0] << 1 | (input == Logic::One) as u64) & 0xff;
                    p.state[1] = (p.state[1] << 1 | !input.is_known() as u64) & 0xff;
                });
            }
            p.set_bits(&[3, 4, 5, 6, 10, 11, 12, 13], p.state[0], p.state[1]);
        },
    },
    DipDef {
        name: "74165",
        description: "8-bit parallel-in, serial-out shift register",
        pinout: "SH/~LD CLK E F G H >~QH GND >QH SER A B C D CLKINH VCC",
        delay_ns: 20,
        eval: |p| {
            // Bit 0 is stage A, bit 7 stage H.
            const D: [u8; 8] = [11, 12, 13, 14, 3, 4, 5, 6];
            if p.low(1) {
                match p.bus(&D) {
                    Some(v) => {
                        p.state[0] = v;
                        p.state[1] = 0;
                    }
                    None => p.state[1] = 1,
                }
            } else {
                // CLK and CLK INH are ORed: either can make the edge.
                let rose = p.rose(2).when(active_low(p, 15)).max(p.rose(15).when(active_low(p, 2)));
                p.on(rose.when(p.high(1)), [0, 1], |p| {
                    let ser = p.level(10).unwrap_or(false) as u64;
                    p.state[0] = (p.state[0] << 1 | ser) & 0xff;
                });
            }
            let h = register(p, 0).map(|v| v >> 7 & 1);
            p.set_bus(&[9], h);
            p.set_bus(&[7], h.map(|v| v ^ 1));
        },
    },
    DipDef {
        name: "74173",
        description: "4-bit D register with tri-state outputs",
        pinout: "~M ~N }1Q }2Q }3Q }4Q CLK GND ~G1 ~G2 4D 3D 2D 1D CLR VCC",
        delay_ns: 20,
        eval: |p| {
            const D: [u8; 4] = [14, 13, 12, 11];
            if p.high(15) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                let load = both_low(p, 9, 10) == Some(true);
                load_register(p, 0, &D, 7, load);
            }
            let value = register(p, 0);
            let enabled = both_low(p, 1, 2);
            drive_tristate(p, &[3, 4, 5, 6], value, enabled);
        },
    },
    DipDef {
        name: "74174",
        description: "Hex D flip-flop with clear",
        pinout: "~CLR >1Q 1D 2D >2Q 3D >3Q GND CLK >4Q 4D >5Q 5D 6D >6Q VCC",
        delay_ns: 20,
        eval: |p| {
            const D: [u8; 6] = [3, 4, 6, 11, 13, 14];
            if p.low(1) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                load_register(p, 0, &D, 9, true);
            }
            let v = register(p, 0);
            p.set_bus(&[2, 5, 7, 10, 12, 15], v);
        },
    },
    DipDef {
        name: "74175",
        description: "Quad D flip-flop with clear, true and complement outputs",
        pinout: "~CLR >1Q >~1Q 1D 2D >~2Q >2Q GND CLK >3Q >~3Q 3D 4D >~4Q >4Q VCC",
        delay_ns: 20,
        eval: |p| {
            const D: [u8; 4] = [4, 5, 12, 13];
            if p.low(1) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                load_register(p, 0, &D, 9, true);
            }
            let v = register(p, 0);
            p.set_bus(&[2, 7, 10, 15], v);
            p.set_bus(&[3, 6, 11, 14], v.map(|v| !v & 0xf));
        },
    },
    DipDef {
        name: "74181",
        description: "4-bit arithmetic logic unit (active-high data)",
        pinout: "B0 A0 S3 S2 S1 S0 Cn M >F0 >F1 >F2 GND >F3 %A=B >~P >Cn+4 >~G B3 A3 B2 A2 B1 A1 VCC",
        delay_ns: 24,
        eval: alu_74181,
    },
    DipDef {
        name: "74189",
        description: "64-bit (16 x 4) RAM with tri-state inverted outputs",
        pinout: "A0 ~CS ~WE D1 }~Q1 D2 }~Q2 GND }~Q3 D3 }~Q4 D4 A3 A2 A1 VCC",
        delay_ns: 35,
        eval: |p| {
            if p.mem.is_empty() {
                p.mem = vec![0; 16];
            }
            const Q: [u8; 4] = [5, 7, 9, 11];
            let addr = p.bus(&[1, 15, 14, 13]);
            let selected = active_low(p, 2);
            let writing = active_low(p, 3);
            if selected == Some(true)
                && writing == Some(true)
                && let Some(a) = addr
            {
                // Unknown data bits are stored as 0.
                p.mem[a as usize] = p.bus(&[4, 6, 10, 12]).unwrap_or(0) as u8;
            }
            let reading = match (selected, writing) {
                (Some(false), _) | (_, Some(true)) => Some(false),
                (Some(true), Some(false)) => Some(true),
                _ => None,
            };
            let value = addr.map(|a| !p.mem[a as usize] as u64 & 0xf);
            drive_tristate(p, &Q, value, reading);
        },
    },
    DipDef {
        name: "74190",
        description: "Synchronous decade up / down counter, one clock and a direction",
        pinout: "B >QB >QA ~CTEN D/~U >QC >QD GND D C ~LOAD >MAX/MIN >~RCO CLK A VCC",
        delay_ns: 20,
        eval: |p| up_down_mode_counter(p, true),
    },
    DipDef {
        name: "74191",
        description: "Synchronous 4-bit binary up / down counter, one clock and a direction",
        pinout: "B >QB >QA ~CTEN D/~U >QC >QD GND D C ~LOAD >MAX/MIN >~RCO CLK A VCC",
        delay_ns: 20,
        eval: |p| up_down_mode_counter(p, false),
    },
    DipDef {
        name: "74193",
        description: "Synchronous 4-bit up / down binary counter, dual clock",
        pinout: "B >QB >QA DOWN UP >QC >QD GND D C ~LOAD >~CO >~BO CLR A VCC",
        delay_ns: 25,
        eval: |p| up_down_counter(p, false),
    },
    DipDef {
        name: "74192",
        description: "Synchronous decade up / down counter, dual clock",
        pinout: "B >QB >QA DOWN UP >QC >QD GND D C ~LOAD >~CO >~BO CLR A VCC",
        delay_ns: 25,
        eval: |p| up_down_counter(p, true),
    },
    DipDef {
        name: "74194",
        description: "4-bit bidirectional universal shift register",
        pinout: "~CLR SR A B C D SL GND S0 S1 CLK >QD >QC >QB >QA VCC",
        delay_ns: 20,
        eval: |p| {
            // Bit 0 is QA.
            if p.low(1) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                p.on(p.rose(11), [0, 1], |p| {
                    let bit = |n: u8, p: &Pins| p.level(n).unwrap_or(false) as u64;
                    match p.bus(&[9, 10]) {
                        Some(0) => {}
                        Some(1) => p.state[0] = (p.state[0] << 1 | bit(2, p)) & 0xf,
                        Some(2) => p.state[0] = p.state[0] >> 1 | bit(7, p) << 3,
                        Some(_) => set_register(p, 0, &[3, 4, 5, 6]),
                        None => p.state[1] = 1,
                    }
                });
            }
            let v = register(p, 0);
            p.set_bus(&[15, 14, 13, 12], v);
        },
    },
    DipDef {
        name: "74238",
        description: "3-to-8 line decoder / demultiplexer, active-high outputs",
        pinout: "A B C ~G2A ~G2B G1 >Y7 GND >Y6 >Y5 >Y4 >Y3 >Y2 >Y1 >Y0 VCC",
        delay_ns: 21,
        eval: |p| {
            let enabled = match (p.level(6), both_low(p, 4, 5)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
            let select = p.bus(&[1, 2, 3]);
            decode_high(p, select, enabled, &[15, 14, 13, 12, 11, 10, 9, 7]);
        },
    },
    DipDef {
        name: "74240",
        description: "Octal buffer / line driver, inverting tri-state outputs",
        pinout: "~1G 1A1 }2Y4 1A2 }2Y3 1A3 }2Y2 1A4 }2Y1 GND 2A1 }1Y4 2A2 }1Y3 2A3 }1Y2 2A4 }1Y1 ~2G VCC",
        delay_ns: 12,
        eval: |p| buffer_244(p, true),
    },
    DipDef {
        name: "74244",
        description: "Octal buffer / line driver, tri-state outputs",
        pinout: "~1G 1A1 }2Y4 1A2 }2Y3 1A3 }2Y2 1A4 }2Y1 GND 2A1 }1Y4 2A2 }1Y3 2A3 }1Y2 2A4 }1Y1 ~2G VCC",
        delay_ns: 12,
        eval: |p| buffer_244(p, false),
    },
    DipDef {
        name: "74245",
        description: "Octal bus transceiver, tri-state",
        pinout: "DIR =A1 =A2 =A3 =A4 =A5 =A6 =A7 =A8 GND =B8 =B7 =B6 =B5 =B4 =B3 =B2 =B1 ~OE VCC",
        delay_ns: 12,
        eval: |p| {
            const A: [u8; 8] = [2, 3, 4, 5, 6, 7, 8, 9];
            const B: [u8; 8] = [18, 17, 16, 15, 14, 13, 12, 11];
            match (active_low(p, 19), p.level(1)) {
                (Some(false), _) => {
                    p.set_all(&A, Logic::Z);
                    p.set_all(&B, Logic::Z);
                }
                (Some(true), Some(a_to_b)) => {
                    let (from, to) = if a_to_b { (A, B) } else { (B, A) };
                    p.set_all(&from, Logic::Z);
                    for (f, t) in from.into_iter().zip(to) {
                        let v = and(&[p.get(f)]);
                        p.set(t, v);
                    }
                }
                _ => {
                    p.set_all(&A, Logic::X);
                    p.set_all(&B, Logic::X);
                }
            }
        },
    },
    DipDef {
        name: "74257",
        description: "Quad 2-to-1 data selector / multiplexer, tri-state outputs",
        pinout: "~A/B 1A 1B }1Y 2A 2B }2Y GND }3Y 3B 3A }4Y 4B 4A ~G VCC",
        delay_ns: 12,
        eval: |p| {
            for (a, b, y) in [(2, 3, 4), (5, 6, 7), (11, 10, 9), (14, 13, 12)] {
                match active_low(p, 15) {
                    Some(true) => p.work_out(&[a, b, 1], &[y], |x| x >> (x >> 2) & 1),
                    enabled => drive_tristate(p, &[y], None, enabled),
                }
            }
        },
    },
    DipDef {
        name: "74259",
        description: "8-bit addressable latch, or 3-to-8 line decoder",
        pinout: "S0 S1 S2 >Q0 >Q1 >Q2 >Q3 GND >Q4 >Q5 >Q6 >Q7 D ~G ~CLR VCC",
        delay_ns: 20,
        eval: addressable_latch,
    },
    DipDef {
        name: "74266",
        description: "Quad 2-input XNOR gate, open-collector outputs",
        pinout: "1A 1B %1Y %2Y 2A 2B GND 3A 3B %3Y %4Y 4A 4B VCC",
        delay_ns: 20,
        eval: |p| quad2(p, &[(1, 2, 3), (5, 6, 4), (8, 9, 10), (12, 13, 11)], xnor2),
    },
    DipDef {
        name: "74273",
        description: "Octal D flip-flop with clear",
        pinout: "~CLR >1Q 1D 2D >2Q >3Q 3D 4D >4Q GND CLK >5Q 5D 6D >6Q >7Q 7D 8D >8Q VCC",
        delay_ns: 20,
        eval: |p| {
            if p.low(1) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                load_register(p, 0, &OCTAL_D, 11, true);
            }
            let v = register(p, 0);
            p.set_bus(&OCTAL_Q, v);
        },
    },
    DipDef {
        name: "74283",
        description: "4-bit binary full adder with fast carry",
        pinout: ">S2 B2 A2 >S1 A1 B1 C0 GND >C4 >S4 B4 A4 >S3 A3 B3 VCC",
        delay_ns: 20,
        eval: |p| {
            let a = p.bus(&[5, 3, 14, 12]);
            let b = p.bus(&[6, 2, 15, 11]);
            let sum = match (a, b, p.level(7)) {
                (Some(a), Some(b), Some(c)) => Some(a + b + c as u64),
                _ => None,
            };
            p.set_bus(&[4, 1, 13, 10, 9], sum);
        },
    },
    DipDef {
        name: "74299",
        description: "8-bit universal shift / storage register, tri-state inputs / outputs",
        pinout: "S0 ~G1 ~G2 =G/QG =E/QE =C/QC =A/QA >QA' ~CLR GND SR CLK =B/QB =D/QD =F/QF =H/QH >QH' SL S1 VCC",
        delay_ns: 20,
        eval: universal_register,
    },
    DipDef {
        name: "74367",
        description: "Hex buffer / line driver, 4 and 2, tri-state outputs",
        pinout: "~1G 1A1 }1Y1 1A2 }1Y2 1A3 }1Y3 GND }1Y4 1A4 }2Y1 2A1 }2Y2 2A2 ~2G VCC",
        delay_ns: 10,
        eval: |p| {
            let four: &[(u8, u8)] = &[(2, 3), (4, 5), (6, 7), (10, 9)];
            for (g, buffers) in [(1, four), (15, &[(12, 11), (14, 13)])] {
                for &(a, y) in buffers {
                    let (v, enabled) = (p.bus(&[a]), active_low(p, g));
                    drive_tristate(p, &[y], v, enabled);
                }
            }
        },
    },
    DipDef {
        name: "74373",
        description: "Octal transparent D latch with tri-state outputs",
        pinout: "~OE }1Q 1D 2D }2Q }3Q 3D 4D }4Q GND LE }5Q 5D 6D }6Q }7Q 7D 8D }8Q VCC",
        delay_ns: 18,
        eval: |p| {
            if p.high(11) {
                set_register(p, 0, &OCTAL_D);
            }
            let v = register(p, 0);
            let e = active_low(p, 1);
            drive_tristate(p, &OCTAL_Q, v, e);
        },
    },
    DipDef {
        name: "74374",
        description: "Octal D flip-flop with tri-state outputs",
        pinout: "~OE }1Q 1D 2D }2Q }3Q 3D 4D }4Q GND CLK }5Q 5D 6D }6Q }7Q 7D 8D }8Q VCC",
        delay_ns: 20,
        eval: |p| {
            load_register(p, 0, &OCTAL_D, 11, true);
            let v = register(p, 0);
            let e = active_low(p, 1);
            drive_tristate(p, &OCTAL_Q, v, e);
        },
    },
    DipDef {
        name: "74377",
        description: "Octal D flip-flop with enable",
        pinout: "~E >1Q 1D 2D >2Q >3Q 3D 4D >4Q GND CLK >5Q 5D 6D >6Q >7Q 7D 8D >8Q VCC",
        delay_ns: 20,
        eval: |p| {
            let load = p.low(1);
            load_register(p, 0, &OCTAL_D, 11, load);
            let v = register(p, 0);
            p.set_bus(&OCTAL_Q, v);
        },
    },
    DipDef {
        name: "74390",
        description: "Dual decade ripple counter (divide by 2 and divide by 5)",
        pinout: "1CKA 1CLR >1QA 1CKB >1QB >1QC >1QD GND >2QD >2QC >2QB 2CKB >2QA 2CLR 2CKA VCC",
        delay_ns: 16,
        eval: |p| {
            for (slot, cka, clr, ckb, qa, q) in [(0, 1, 2, 4, 3, [5, 6, 7]), (4, 15, 14, 12, 13, [11, 10, 9])]
            {
                let clear = [(p.level(clr), 0)];
                ripple(p, slot, cka, 2, &clear);
                ripple(p, slot + 2, ckb, 5, &clear);
                let (a, bcd) = (register(p, slot), register(p, slot + 2));
                p.set_bus(&[qa], a);
                p.set_bus(&q, bcd);
            }
        },
    },
    DipDef {
        name: "74393",
        description: "Dual 4-bit binary ripple counter",
        pinout: "1A 1CLR >1QA >1QB >1QC >1QD GND >2QD >2QC >2QB >2QA 2CLR 2A VCC",
        delay_ns: 16,
        eval: |p| {
            for (slot, a, clr, q) in [(0, 1, 2, [3, 4, 5, 6]), (2, 13, 12, [11, 10, 9, 8])] {
                let clear = p.level(clr);
                ripple(p, slot, a, 16, &[(clear, 0)]);
                let count = register(p, slot);
                p.set_bus(&q, count);
            }
        },
    },
    DipDef {
        name: "74541",
        description: "Octal buffer / line driver, tri-state outputs",
        pinout: "~OE1 A1 A2 A3 A4 A5 A6 A7 A8 GND }Y8 }Y7 }Y6 }Y5 }Y4 }Y3 }Y2 }Y1 ~OE2 VCC",
        delay_ns: 12,
        eval: |p| {
            let v = p.bus(&[2, 3, 4, 5, 6, 7, 8, 9]);
            let e = both_low(p, 1, 19);
            drive_tristate(p, &[18, 17, 16, 15, 14, 13, 12, 11], v, e);
        },
    },
    DipDef {
        name: "74573",
        description: "Octal transparent D latch with tri-state outputs, flow-through pinout",
        pinout: "~OE 1D 2D 3D 4D 5D 6D 7D 8D GND LE }8Q }7Q }6Q }5Q }4Q }3Q }2Q }1Q VCC",
        delay_ns: 18,
        eval: |p| {
            if p.high(11) {
                set_register(p, 0, &FLOW_D);
            }
            let v = register(p, 0);
            let e = active_low(p, 1);
            drive_tristate(p, &FLOW_Q, v, e);
        },
    },
    DipDef {
        name: "74574",
        description: "Octal D flip-flop with tri-state outputs, flow-through pinout",
        pinout: "~OE 1D 2D 3D 4D 5D 6D 7D 8D GND CLK }8Q }7Q }6Q }5Q }4Q }3Q }2Q }1Q VCC",
        delay_ns: 20,
        eval: |p| {
            load_register(p, 0, &FLOW_D, 11, true);
            let v = register(p, 0);
            let e = active_low(p, 1);
            drive_tristate(p, &FLOW_Q, v, e);
        },
    },
    DipDef {
        name: "74595",
        description: "8-bit shift register with output latches, tri-state outputs",
        pinout: "}QB }QC }QD }QE }QF }QG }QH GND >QH' ~SRCLR SRCLK RCLK ~OE SER }QA VCC",
        delay_ns: 20,
        eval: |p| {
            // state[0]: shift register (bit 0 = A); state[2]: storage. The
            // one after each has its unknown bits.
            p.on_bits(p.rose(12), [2, 3], |p| p.state.copy_within(0..2, 2));
            if p.low(10) {
                p.state[0] = 0;
                p.state[1] = 0;
            } else {
                p.on_bits(p.rose(11), [0, 1], |p| {
                    let ser = p.level(14).unwrap_or(false) as u64;
                    p.state[0] = (p.state[0] << 1 | ser) & 0xff;
                    p.state[1] = p.state[1] << 1 & 0xff;
                });
            }
            const Q: [u8; 8] = [15, 1, 2, 3, 4, 5, 6, 7];
            match active_low(p, 13) {
                Some(true) => p.set_bits(&Q, p.state[2], p.state[3]),
                enabled => drive_tristate(p, &Q, None, enabled),
            }
            p.set_bits(&[9], p.state[0] >> 7, p.state[1] >> 7);
        },
    },
    DipDef {
        name: "74670",
        description: "4 x 4 register file, separate read and write addresses, tri-state outputs",
        pinout: "D2 D3 D4 RB RA }Q4 }Q3 GND }Q2 }Q1 ~GR ~GW WB WA D1 VCC",
        delay_ns: 24,
        eval: register_file,
    },
    DipDef {
        name: "74688",
        description: "8-bit identity comparator, active-low output",
        pinout: "~G P0 Q0 P1 Q1 P2 Q2 P3 Q3 GND P4 Q4 P5 Q5 P6 Q6 P7 Q7 >~P=Q VCC",
        delay_ns: 20,
        eval: |p| {
            let pv = p.bus(&[2, 4, 6, 8, 11, 13, 15, 17]);
            let qv = p.bus(&[3, 5, 7, 9, 12, 14, 16, 18]);
            let out = match (active_low(p, 1), pv, qv) {
                (Some(false), _, _) => Logic::One,
                (Some(true), Some(a), Some(b)) => Logic::from(a != b),
                _ => Logic::X,
            };
            p.set(19, out);
        },
    },
    DipDef {
        name: "9368",
        description: "Hexadecimal to 7-segment latch / decoder / driver, 0 to F, for common cathode digits",
        pinout: "A1 A2 ~LE &~RBO ~RBI A3 A0 GND >e >d >c >b >a >g >f VCC",
        delay_ns: 50,
        eval: hex_segment,
    },
];

/// The 74273 / 74373 / 74374 / 74377 pinout: D and Q pins, bit 0 first.
const OCTAL_D: [u8; 8] = [3, 4, 7, 8, 13, 14, 17, 18];
const OCTAL_Q: [u8; 8] = [2, 5, 6, 9, 12, 15, 16, 19];
/// The flow-through 74573 / 74574 pinout.
const FLOW_D: [u8; 8] = [2, 3, 4, 5, 6, 7, 8, 9];
const FLOW_Q: [u8; 8] = [19, 18, 17, 16, 15, 14, 13, 12];

/// A transparent latch: the register follows `d`.
fn set_register(p: &mut Pins, slot: usize, d: &[u8]) {
    match p.bus(d) {
        Some(v) => {
            p.state[slot] = v;
            p.state[slot + 1] = 0;
        }
        None => p.state[slot + 1] = 1,
    }
}

fn mux_157(p: &mut Pins, invert: bool) {
    let sel = p.level(1);
    let enabled = active_low(p, 15);
    for (a, b, y) in [(2, 3, 4), (5, 6, 7), (11, 10, 9), (14, 13, 12)] {
        let v = match (enabled, sel) {
            (Some(false), _) => Logic::Zero,
            (Some(true), Some(s)) => and(&[p.get(if s { b } else { a })]),
            _ => Logic::X,
        };
        p.set(y, if invert { not(v) } else { v });
    }
}

fn buffer_244(p: &mut Pins, invert: bool) {
    for (g, pairs) in [(1, [(2, 18), (4, 16), (6, 14), (8, 12)]), (19, [(11, 9), (13, 7), (15, 5), (17, 3)])]
    {
        let e = active_low(p, g);
        for (a, y) in pairs {
            let v = p.level(a).map(|v| (v != invert) as u64);
            drive_tristate(p, &[y], v, e);
        }
    }
}
