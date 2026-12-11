//! The 4000 series (CD4000B). Pinouts and function tables follow the TI
//! datasheets. Delays are typical values at a 5 V supply.

use dls_core::Logic;

use super::{DipDef, Pins, and, not, or, xor};

/// The quad 2-input pinout of the 4001 / 4011 / 4070 / 4071 / 4077 / 4081
/// / 4093: (A, B, Y) pin numbers.
const QUAD2: [(u8, u8, u8); 4] = [(1, 2, 3), (5, 6, 4), (8, 9, 10), (12, 13, 11)];
const QUAD2_PINOUT: &str = "1A 1B >1Y >2Y 2A 2B VSS 3A 3B >3Y >4Y 4A 4B VDD";

fn quad2(p: &mut Pins, f: fn(Logic, Logic) -> Logic) {
    for (a, b, y) in QUAD2 {
        let v = f(p.get(a), p.get(b));
        p.set(y, v);
    }
}

/// Hex inverting / non-inverting buffer (4049 / 4050 pinout).
fn hex_buffer(p: &mut Pins, invert: bool) {
    for (a, y) in [(3, 2), (5, 4), (7, 6), (9, 10), (11, 12), (14, 15)] {
        let v = p.get(a);
        p.set(y, if invert { not(v) } else { and(&[v]) });
    }
}

/// Dual 4-input gate (4012 / 4082 pinout).
fn dual4(p: &mut Pins, invert: bool) {
    for (inputs, y) in [([2, 3, 4, 5], 1), ([9, 10, 11, 12], 13)] {
        let v = and(&inputs.map(|n| p.get(n)));
        p.set(y, if invert { not(v) } else { v });
    }
}

/// A flip-flop with active-high set and reset (4013 / 4027): returns true
/// if set or reset decided the outputs.
fn set_reset(p: &mut Pins, slot: usize, set: u8, reset: u8, q: u8, nq: u8) -> bool {
    match (p.high(set), p.high(reset)) {
        (true, true) => {
            p.set(q, Logic::One);
            p.set(nq, Logic::One);
            true
        }
        (true, false) => {
            p.state[slot] = 1;
            ff_out(p, slot, q, nq);
            true
        }
        (false, true) => {
            p.state[slot] = 0;
            ff_out(p, slot, q, nq);
            true
        }
        (false, false) => false,
    }
}

fn ff_out(p: &mut Pins, slot: usize, q: u8, nq: u8) {
    let v = p.state[slot] & 1 == 1;
    p.set_bool(q, v);
    p.set_bool(nq, !v);
}

/// Ripple counter outputs: `pins[i]` shows bit `bits[i]` of the count.
fn show_bits(p: &mut Pins, count: u64, pins: &[(u8, u32)]) {
    for &(pin, bit) in pins {
        p.set_bool(pin, count >> bit & 1 == 1);
    }
}

/// A binary ripple counter clocked on the falling edge, with an
/// active-high reset (4020 / 4024 / 4040).
fn ripple(p: &mut Pins, clk: u8, reset: u8, stages: u32, pins: &[(u8, u32)]) {
    if p.high(reset) {
        p.state[0] = 0;
    } else if p.fell(clk) {
        p.state[0] = (p.state[0] + 1) & ((1 << stages) - 1);
    }
    let count = p.state[0];
    show_bits(p, count, pins);
}

/// 4510 / 4516: presettable up / down counter.
fn up_down(p: &mut Pins, decade: bool) {
    // PE Q4 P4 P1 ~CI Q1 ~CO VSS RESET UP/DN Q2 P2 P3 Q3 CLK VDD
    let max = if decade { 9 } else { 15 };
    if p.high(9) {
        p.state[0] = 0;
    } else if p.high(1) {
        p.state[0] = p.bus(&[4, 12, 13, 3]).unwrap_or(0);
    } else if p.rose(15) && p.low(5) {
        p.state[0] = match p.level(10) {
            Some(true) if p.state[0] >= max => 0,
            Some(true) => p.state[0] + 1,
            Some(false) if p.state[0] == 0 => max,
            Some(false) => p.state[0] - 1,
            None => p.state[0],
        };
    }
    let count = p.state[0];
    p.set_bus(&[6, 11, 14, 2], Some(count));
    let at_end = if p.high(10) { count == max } else { count == 0 };
    p.set_bool(7, !(at_end && p.low(5)));
}

/// 4518 / 4520: dual counters, counting on a rising clock while enabled
/// or a falling enable while the clock is low.
fn dual_counter(p: &mut Pins, decade: bool) {
    let max = if decade { 9 } else { 15 };
    for (slot, clk, en, reset, q) in [(0, 1, 2, 7, [3, 4, 5, 6]), (1, 9, 10, 15, [11, 12, 13, 14])] {
        if p.high(reset) {
            p.state[slot] = 0;
        } else if (p.rose(clk) && p.high(en)) || (p.fell(en) && p.low(clk)) {
            p.state[slot] = if p.state[slot] >= max { 0 } else { p.state[slot] + 1 };
        }
        let v = p.state[slot];
        p.set_bus(&q, Some(v));
    }
}

/// 7-segment patterns (a..g in bits 0..6) for the 4511; 10-15 blank.
const SEGMENTS: [u8; 16] = [
    0b0111111, 0b0000110, 0b1011011, 0b1001111, 0b1100110, 0b1101101, 0b1111100, 0b0000111, 0b1111111,
    0b1100111, 0, 0, 0, 0, 0, 0,
];

pub static CMOS: &[DipDef] = &[
    DipDef {
        name: "4001",
        description: "Quad 2-input NOR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 60,
        eval: |p| quad2(p, |a, b| not(or(&[a, b]))),
    },
    DipDef {
        name: "4008",
        description: "4-bit binary full adder with fast carry",
        pinout: "A4 B3 A3 B2 A2 B1 A1 VSS CIN >S1 >S2 >S3 >S4 >COUT B4 VDD",
        delay_ns: 160,
        eval: |p| {
            let a = p.bus(&[7, 5, 3, 1]);
            let b = p.bus(&[6, 4, 2, 15]);
            let sum = match (a, b, p.level(9)) {
                (Some(a), Some(b), Some(c)) => Some(a + b + c as u64),
                _ => None,
            };
            p.set_bus(&[10, 11, 12, 13, 14], sum);
        },
    },
    DipDef {
        name: "4011",
        description: "Quad 2-input NAND gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 60,
        eval: |p| quad2(p, |a, b| not(and(&[a, b]))),
    },
    DipDef {
        name: "4012",
        description: "Dual 4-input NAND gate",
        pinout: ">1Y 1A 1B 1C 1D NC VSS NC 2A 2B 2C 2D >2Y VDD",
        delay_ns: 60,
        eval: |p| dual4(p, true),
    },
    DipDef {
        name: "4013",
        description: "Dual D flip-flop with set and reset, rising edge",
        pinout: ">1Q >~1Q 1CLK 1RESET 1D 1SET VSS 2SET 2D 2RESET 2CLK >~2Q >2Q VDD",
        delay_ns: 140,
        eval: |p| {
            for (slot, [q, nq, clk, reset, d, set]) in [(0, [1, 2, 3, 4, 5, 6]), (1, [13, 12, 11, 10, 9, 8])]
            {
                if set_reset(p, slot, set, reset, q, nq) {
                    continue;
                }
                if p.rose(clk) {
                    p.state[slot] = p.level(d).unwrap_or(false) as u64;
                }
                ff_out(p, slot, q, nq);
            }
        },
    },
    DipDef {
        name: "4015",
        description: "Dual 4-bit serial-in, parallel-out shift register",
        pinout: "BCLK >B4 >A3 >A2 >A1 ARESET ADATA VSS ACLK >A4 >B3 >B2 >B1 BRESET BDATA VDD",
        delay_ns: 200,
        eval: |p| {
            for (slot, clk, reset, data, q) in [(0, 9, 6, 7, [5, 4, 3, 10]), (1, 1, 14, 15, [13, 12, 11, 2])]
            {
                if p.high(reset) {
                    p.state[slot] = 0;
                } else if p.rose(clk) {
                    let bit = p.level(data).unwrap_or(false) as u64;
                    p.state[slot] = (p.state[slot] << 1 | bit) & 0xf;
                }
                let v = p.state[slot];
                p.set_bus(&q, Some(v));
            }
        },
    },
    DipDef {
        name: "4017",
        description: "Decade counter / divider with 10 decoded outputs",
        pinout: ">Q5 >Q1 >Q0 >Q2 >Q6 >Q7 >Q3 VSS >Q8 >Q4 >Q9 >CO CLKINH CLK RESET VDD",
        delay_ns: 200,
        eval: |p| {
            const Q: [u8; 10] = [3, 2, 4, 7, 10, 1, 5, 6, 9, 11];
            if p.high(15) {
                p.state[0] = 0;
            } else if (p.rose(14) && p.low(13)) || (p.fell(13) && p.high(14)) {
                p.state[0] = (p.state[0] + 1) % 10;
            }
            let n = p.state[0];
            for (i, q) in Q.into_iter().enumerate() {
                p.set_bool(q, i as u64 == n);
            }
            p.set_bool(12, n < 5);
        },
    },
    DipDef {
        name: "4020",
        description: "14-stage binary ripple counter",
        pinout: ">Q12 >Q13 >Q14 >Q6 >Q5 >Q7 >Q4 VSS >Q1 ~CLK RESET >Q9 >Q8 >Q10 >Q11 VDD",
        delay_ns: 180,
        eval: |p| {
            let pins = [
                (9, 0),
                (7, 3),
                (5, 4),
                (4, 5),
                (6, 6),
                (13, 7),
                (12, 8),
                (14, 9),
                (15, 10),
                (1, 11),
                (2, 12),
                (3, 13),
            ];
            ripple(p, 10, 11, 14, &pins);
        },
    },
    DipDef {
        name: "4021",
        description: "8-bit parallel-in / serial-in, serial-out shift register",
        pinout: "P8 >Q6 >Q8 P4 P3 P2 P1 VSS P/~S CLK SER >Q7 P5 P6 P7 VDD",
        delay_ns: 200,
        eval: |p| {
            // Bit 0 is stage 1.
            if p.high(9) {
                p.state[0] = p.bus(&[7, 6, 5, 4, 13, 14, 15, 1]).unwrap_or(0);
            } else if p.rose(10) {
                let bit = p.level(11).unwrap_or(false) as u64;
                p.state[0] = (p.state[0] << 1 | bit) & 0xff;
            }
            let v = p.state[0];
            show_bits(p, v, &[(2, 5), (12, 6), (3, 7)]);
        },
    },
    DipDef {
        name: "4024",
        description: "7-stage binary ripple counter",
        pinout: "~CLK RESET >Q7 >Q6 >Q5 >Q4 VSS NC >Q3 NC >Q2 >Q1 NC VDD",
        delay_ns: 180,
        eval: |p| {
            let pins = [(12, 0), (11, 1), (9, 2), (6, 3), (5, 4), (4, 5), (3, 6)];
            ripple(p, 1, 2, 7, &pins);
        },
    },
    DipDef {
        name: "4027",
        description: "Dual J-K flip-flop with set and reset, rising edge",
        pinout: ">2Q >~2Q 2CLK 2RESET 2K 2J 2SET VSS 1SET 1J 1K 1RESET 1CLK >~1Q >1Q VDD",
        delay_ns: 150,
        eval: |p| {
            for (slot, [q, nq, clk, reset, k, j, set]) in
                [(0, [15, 14, 13, 12, 11, 10, 9]), (1, [1, 2, 3, 4, 5, 6, 7])]
            {
                if set_reset(p, slot, set, reset, q, nq) {
                    continue;
                }
                if p.rose(clk) {
                    let q_now = p.state[slot] & 1;
                    p.state[slot] = match (p.high(j), p.high(k)) {
                        (false, false) => q_now,
                        (false, true) => 0,
                        (true, false) => 1,
                        (true, true) => q_now ^ 1,
                    };
                }
                ff_out(p, slot, q, nq);
            }
        },
    },
    DipDef {
        name: "4028",
        description: "BCD to decimal decoder, active-high outputs",
        pinout: ">Q4 >Q2 >Q0 >Q7 >Q9 >Q5 >Q6 VSS >Q8 A D C B >Q1 >Q3 VDD",
        delay_ns: 175,
        eval: |p| {
            const Q: [u8; 10] = [3, 14, 2, 15, 1, 6, 7, 4, 9, 5];
            let code = p.bus(&[10, 13, 12, 11]);
            for (i, q) in Q.into_iter().enumerate() {
                p.set(q, code.map_or(Logic::X, |c| Logic::from(c == i as u64)));
            }
        },
    },
    DipDef {
        name: "4040",
        description: "12-stage binary ripple counter",
        pinout: ">Q12 >Q6 >Q5 >Q7 >Q4 >Q3 >Q2 VSS >Q1 ~CLK RESET >Q9 >Q8 >Q10 >Q11 VDD",
        delay_ns: 180,
        eval: |p| {
            let pins = [
                (9, 0),
                (7, 1),
                (6, 2),
                (5, 3),
                (3, 4),
                (2, 5),
                (4, 6),
                (13, 7),
                (12, 8),
                (14, 9),
                (15, 10),
                (1, 11),
            ];
            ripple(p, 10, 11, 12, &pins);
        },
    },
    DipDef {
        name: "4042",
        description: "Quad clocked D latch, selectable clock polarity",
        pinout: ">Q4 >Q1 >~Q1 D1 CLK POL D2 VSS >~Q2 >Q2 >Q3 >~Q3 D3 D4 >~Q4 VDD",
        delay_ns: 150,
        eval: |p| {
            if p.level(5).is_some() && p.level(5) == p.level(6) {
                p.state[0] = p.bus(&[4, 7, 13, 14]).unwrap_or(p.state[0]);
            }
            let v = p.state[0];
            p.set_bus(&[2, 10, 11, 1], Some(v));
            p.set_bus(&[3, 9, 12, 15], Some(!v & 0xf));
        },
    },
    DipDef {
        name: "4049",
        description: "Hex inverting buffer",
        pinout: "VDD >1Y 1A >2Y 2A >3Y 3A VSS 4A >4Y 5A >5Y NC 6A >6Y NC",
        delay_ns: 60,
        eval: |p| hex_buffer(p, true),
    },
    DipDef {
        name: "4050",
        description: "Hex non-inverting buffer",
        pinout: "VDD >1Y 1A >2Y 2A >3Y 3A VSS 4A >4Y 5A >5Y NC 6A >6Y NC",
        delay_ns: 70,
        eval: |p| hex_buffer(p, false),
    },
    DipDef {
        name: "4069",
        description: "Hex inverter",
        pinout: "1A >1Y 2A >2Y 3A >3Y VSS >4Y 4A >5Y 5A >6Y 6A VDD",
        delay_ns: 55,
        eval: |p| {
            for (a, y) in [(1, 2), (3, 4), (5, 6), (9, 8), (11, 10), (13, 12)] {
                let v = not(p.get(a));
                p.set(y, v);
            }
        },
    },
    DipDef {
        name: "4070",
        description: "Quad 2-input XOR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 140,
        eval: |p| quad2(p, xor),
    },
    DipDef {
        name: "4071",
        description: "Quad 2-input OR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 90,
        eval: |p| quad2(p, |a, b| or(&[a, b])),
    },
    DipDef {
        name: "4077",
        description: "Quad 2-input XNOR gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 140,
        eval: |p| quad2(p, |a, b| not(xor(a, b))),
    },
    DipDef {
        name: "4081",
        description: "Quad 2-input AND gate",
        pinout: QUAD2_PINOUT,
        delay_ns: 100,
        eval: |p| quad2(p, |a, b| and(&[a, b])),
    },
    DipDef {
        name: "4082",
        description: "Dual 4-input AND gate",
        pinout: ">1Y 1A 1B 1C 1D NC VSS NC 2A 2B 2C 2D >2Y VDD",
        delay_ns: 100,
        eval: |p| dual4(p, false),
    },
    DipDef {
        name: "4093",
        description: "Quad 2-input NAND Schmitt trigger",
        pinout: QUAD2_PINOUT,
        delay_ns: 190,
        eval: |p| quad2(p, |a, b| not(and(&[a, b]))),
    },
    DipDef {
        name: "4094",
        description: "8-stage shift-and-store bus register, tri-state outputs",
        pinout: "STROBE DATA CLK }Q1 }Q2 }Q3 }Q4 VSS >QS >Q'S }Q8 }Q7 }Q6 }Q5 OE VDD",
        delay_ns: 300,
        eval: |p| {
            // state[0]: shift register, bit 0 = stage 1; state[2]: latches.
            if p.rose(3) {
                let bit = p.level(2).unwrap_or(false) as u64;
                p.state[0] = (p.state[0] << 1 | bit) & 0xff;
            }
            if p.fell(3) {
                p.state[3] = p.state[0] >> 7 & 1;
            }
            if p.high(1) {
                p.state[2] = p.state[0];
            }
            const Q: [u8; 8] = [4, 5, 6, 7, 14, 13, 12, 11];
            let (v, oe) = (p.state[2], p.level(15));
            match oe {
                Some(true) => p.set_bus(&Q, Some(v)),
                Some(false) => p.set_all(&Q, Logic::Z),
                None => p.set_all(&Q, Logic::X),
            }
            p.set_bool(9, p.state[0] >> 7 & 1 == 1);
            p.set_bool(10, p.state[3] == 1);
        },
    },
    DipDef {
        name: "4510",
        description: "Presettable BCD up / down counter",
        pinout: "PE >Q4 P4 P1 ~CI >Q1 >~CO VSS RESET UP/~DN >Q2 P2 P3 >Q3 CLK VDD",
        delay_ns: 200,
        eval: |p| up_down(p, true),
    },
    DipDef {
        name: "4511",
        description: "BCD to 7-segment latch / decoder / driver",
        pinout: "B C ~LT ~BL LE D A VSS >e >d >c >b >a >g >f VDD",
        delay_ns: 400,
        eval: |p| {
            if p.low(5)
                && let Some(code) = p.bus(&[7, 1, 2, 6])
            {
                p.state[0] = code;
            }
            let pattern = if p.low(3) {
                0x7f
            } else if p.low(4) {
                0
            } else {
                SEGMENTS[p.state[0] as usize]
            };
            for (i, pin) in [13, 12, 11, 10, 9, 15, 14].into_iter().enumerate() {
                p.set_bool(pin, pattern >> i & 1 == 1);
            }
        },
    },
    DipDef {
        name: "4514",
        description: "4-to-16 line decoder with input latch, active-high outputs",
        pinout: "STROBE A B >S7 >S6 >S5 >S4 >S3 >S1 >S2 >S0 VSS >S13 >S12 >S15 >S14 >S9 >S8 >S11 >S10 C D INHIBIT VDD",
        delay_ns: 400,
        eval: |p| {
            const S: [u8; 16] = [11, 9, 10, 8, 7, 6, 5, 4, 18, 17, 20, 19, 14, 13, 16, 15];
            if p.high(1)
                && let Some(code) = p.bus(&[2, 3, 21, 22])
            {
                p.state[0] = code;
            }
            let (code, inhibit) = (p.state[0], p.high(23));
            for (i, s) in S.into_iter().enumerate() {
                p.set_bool(s, !inhibit && code == i as u64);
            }
        },
    },
    DipDef {
        name: "4516",
        description: "Presettable 4-bit binary up / down counter",
        pinout: "PE >Q4 P4 P1 ~CI >Q1 >~CO VSS RESET UP/~DN >Q2 P2 P3 >Q3 CLK VDD",
        delay_ns: 200,
        eval: |p| up_down(p, false),
    },
    DipDef {
        name: "4518",
        description: "Dual BCD up counter",
        pinout: "ACLK AEN >AQ1 >AQ2 >AQ3 >AQ4 ARESET VSS BCLK BEN >BQ1 >BQ2 >BQ3 >BQ4 BRESET VDD",
        delay_ns: 200,
        eval: |p| dual_counter(p, true),
    },
    DipDef {
        name: "4520",
        description: "Dual 4-bit binary up counter",
        pinout: "ACLK AEN >AQ1 >AQ2 >AQ3 >AQ4 ARESET VSS BCLK BEN >BQ1 >BQ2 >BQ3 >BQ4 BRESET VDD",
        delay_ns: 200,
        eval: |p| dual_counter(p, false),
    },
];
