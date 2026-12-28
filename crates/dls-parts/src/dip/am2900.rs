//! The small chips of AMD's Am2900 family. Pinouts and functions follow the
//! datasheets in AMD's Bipolar Microprocessor Logic and Interface data book
//! of 1985. Delays are typical values. The large chips, whose pins are
//! grouped, are in [`crate::am2900`].

use super::{DipDef, Pins, and, not, or};

pub const AM2900: &[DipDef] = &[DipDef {
    name: "am2902",
    description: "Look-ahead carry generator for four ALU slices",
    pinout: "~G1 ~P1 ~G0 ~P0 ~G3 ~P3 >~P GND >Cn+z >~G >Cn+y >Cn+x Cn ~G2 ~P2 VCC",
    delay_ns: 6,
    eval: look_ahead_2902,
}];

fn look_ahead_2902(p: &mut Pins) {
    // Generate and propagate are active low.
    let g = [3, 1, 14, 5].map(|n| not(p.get(n)));
    let pr = [4, 2, 15, 6].map(|n| not(p.get(n)));
    let cn = p.get(13);
    // A slice's carry out is generated in it, or in a lower one, or comes
    // from Cn, and is passed on by all the slices above that.
    let carry = |slices: usize, cn: Option<dls_core::Logic>| {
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
