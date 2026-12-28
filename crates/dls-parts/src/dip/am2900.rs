//! The small chips of AMD's Am2900 family. Pinouts and functions follow the
//! datasheets in AMD's Bipolar Microprocessor Logic and Interface data book
//! of 1985. Delays are typical values. The large chips, whose pins are
//! grouped, are in [`crate::am2900`].

use super::ttl::{active_low, both_low, drive_tristate, load_register, register};
use super::{DipDef, Pins, and, not, or, xor};
use dls_core::Logic;

pub const AM2900: &[DipDef] = &[
    DipDef {
        name: "am2902",
        description: "Look-ahead carry generator for four ALU slices",
        pinout: "~G1 ~P1 ~G0 ~P0 ~G3 ~P3 >~P GND >Cn+z >~G >Cn+y >Cn+x Cn ~G2 ~P2 VCC",
        delay_ns: 6,
        eval: look_ahead_2902,
    },
    DipDef {
        name: "am2918",
        description: "Quad D register with standard and three-state outputs",
        pinout: "D0 >Q0 }Y0 D1 >Q1 }Y1 ~OE GND CP }Y2 >Q2 D2 }Y3 >Q3 D3 VCC",
        delay_ns: 8,
        eval: |p| {
            load_register(p, 0, &[1, 4, 12, 15], 9, true);
            let v = register(p, 0);
            p.set_bus(&[2, 5, 11, 14], v);
            let e = active_low(p, 7);
            drive_tristate(p, &[3, 6, 10, 13], v, e);
        },
    },
    DipDef {
        name: "am2920",
        description: "Octal D register with clear, clock enable and three-state outputs",
        pinout: "~CLR }Y0 D0 D1 }Y1 }Y2 D2 D3 }Y3 CP GND }Y4 D4 D5 }Y5 }Y6 D6 D7 }Y7 ~OE ~E VCC",
        delay_ns: 24,
        eval: |p| {
            clocked_with_clear(p, &[3, 4, 7, 8, 13, 14, 17, 18], [10, 21, 1]);
            let v = register(p, 0);
            let e = active_low(p, 20);
            drive_tristate(p, &[2, 5, 6, 9, 12, 15, 16, 19], v, e);
        },
    },
    DipDef {
        name: "am2921",
        description: "One-of-eight decoder with three-state outputs of either polarity",
        pinout: "}Y2 }Y1 }Y0 ~OE1 ~OE2 A B }Y5 }Y6 GND }Y7 POL E4 E3 ~E2 ~E1 C }Y4 }Y3 VCC",
        delay_ns: 20,
        eval: |p| {
            let enabled = and(&[not(p.get(16)), not(p.get(15)), p.get(14), p.get(13)]);
            let select = [p.get(6), p.get(7), p.get(17)];
            let shown = both_low(p, 4, 5);
            for (n, pin) in [3, 2, 1, 19, 18, 8, 9, 11].into_iter().enumerate() {
                let [a, b, c] =
                    [0, 1, 2].map(|bit| if n >> bit & 1 == 1 { select[bit] } else { not(select[bit]) });
                let level = xor(and(&[enabled, a, b, c]), p.get(12));
                p.set(
                    pin,
                    match shown {
                        Some(true) => level,
                        Some(false) => Logic::Z,
                        None => Logic::X,
                    },
                );
            }
        },
    },
    DipDef {
        name: "am2922",
        description: "Eight-input multiplexer with a register for its select and polarity",
        pinout: "D0 ~ME ~RE A C B CP ~CLR POL GND D7 D6 D5 D4 }Y ~OE D3 D2 D1 VCC",
        delay_ns: 21,
        eval: |p| {
            const D: [u8; 8] = [1, 19, 18, 17, 14, 13, 12, 11];
            clocked_with_clear(p, &[4, 6, 5, 9], [7, 3, 8]);
            let level = match register(p, 0) {
                Some(q) => {
                    let picked = and(&[not(p.get(2)), p.get(D[q as usize & 7])]);
                    if q >> 3 & 1 == 1 { picked } else { not(picked) }
                }
                None => Logic::X,
            };
            p.set(
                15,
                match active_low(p, 16) {
                    Some(true) => level,
                    Some(false) => Logic::Z,
                    None => Logic::X,
                },
            );
        },
    },
];

/// A register that loads `d` as `clock` rises, if `enable` is low, and is 0
/// while `clear` is low, whatever the clock does.
fn clocked_with_clear(p: &mut Pins, d: &[u8], [clock, enable, clear]: [u8; 3]) {
    let load = p.level(enable).map(|high| !high);
    p.on(p.rose(clock).when(load), [0, 1], |p| {
        let v = p.bus(d);
        p.state[0] = v.unwrap_or(0);
        p.state[1] = v.is_none() as u64;
    });
    match p.level(clear) {
        Some(true) => {}
        Some(false) => {
            p.state[0] = 0;
            p.state[1] = 0;
        }
        None => p.state[1] |= (p.state[0] != 0) as u64,
    }
}

fn look_ahead_2902(p: &mut Pins) {
    // Generate and propagate are active low.
    let g = [3, 1, 14, 5].map(|n| not(p.get(n)));
    let pr = [4, 2, 15, 6].map(|n| not(p.get(n)));
    let cn = p.get(13);
    // A slice's carry out is generated in it, or in a lower one, or comes
    // from Cn, and is passed on by all the slices above that.
    let carry = |slices: usize, cn: Option<Logic>| {
        let mut ways: Vec<_> = (0..slices)
            .map(|from| {
                let mut way = vec![g[from]];
                way.extend(&pr[from + 1..slices]);
                and(&way)
            })
            .collect();
        ways.extend(cn.map(|cn| and(&[&[cn], &pr[..slices]].concat())));
        or(&ways)
    };
    let out = [
        (12, carry(1, Some(cn))),
        (11, carry(2, Some(cn))),
        (9, carry(3, Some(cn))),
        (10, not(carry(4, None))),
        (7, not(and(&pr))),
    ];
    for (pin, level) in out {
        p.set(pin, level);
    }
}
