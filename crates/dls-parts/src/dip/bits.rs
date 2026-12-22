//! Two-state code for the most used chips: the pins as bits of a word, by
//! pin number, for compiled simulation. Each function does what the
//! chip's [`DipDef::eval`](super::DipDef) does for known levels (checked
//! by the tests), without the cost of a level a pin.

/// A chip's pins as bits: bit `n` is pin `n`.
#[derive(Clone, Debug, Default)]
pub struct BitPins {
    /// Input levels now, and at the evaluation before (to find edges).
    pub now: u64,
    pub before: u64,
    /// Output levels, and the outputs driven (the rest are let go).
    pub out: u64,
    pub enabled: u64,
    /// Free for the chip's registers and counters.
    pub state: [u64; 2],
}

/// A chip's two-state code.
pub type BitEval = fn(&mut BitPins);

impl BitPins {
    #[inline]
    pub fn high(&self, n: u8) -> bool {
        self.now >> n & 1 == 1
    }

    #[inline]
    pub fn low(&self, n: u8) -> bool {
        !self.high(n)
    }

    /// True if pin `n` went from low to high since the last evaluation.
    #[inline]
    pub fn rose(&self, n: u8) -> bool {
        (self.now & !self.before) >> n & 1 == 1
    }

    /// Pins as a number, first pin least significant.
    #[inline]
    pub fn bus(&self, pins: &[u8]) -> u64 {
        pins.iter().enumerate().fold(0, |v, (i, &n)| v | (self.now >> n & 1) << i)
    }

    /// Drives pin `n`.
    #[inline]
    pub fn set(&mut self, n: u8, high: bool) {
        self.out = self.out & !(1 << n) | (high as u64) << n;
        self.enabled |= 1 << n;
    }

    /// Drives pins from a number, first pin least significant.
    #[inline]
    pub fn set_bus(&mut self, pins: &[u8], v: u64) {
        for (i, &n) in pins.iter().enumerate() {
            self.set(n, v >> i & 1 == 1);
        }
    }

    /// Lets go of `pins`.
    #[inline]
    pub fn release(&mut self, pins: &[u8]) {
        for &n in pins {
            self.enabled &= !(1 << n);
        }
    }

    /// Drives `pins` from `v` if `on`, or lets go of them.
    #[inline]
    pub fn set_bus_if(&mut self, pins: &[u8], v: u64, on: bool) {
        if on {
            self.set_bus(pins, v);
        } else {
            self.release(pins);
        }
    }
}

/// The two-state code of chip `name`, if it has some.
pub fn code(name: &str) -> Option<BitEval> {
    CODE.iter().find(|(n, ..)| *n == name).map(|&(_, f, _)| f)
}

/// The name of the function in this module with chip `name`'s two-state
/// code, if it has some: generated code calls it as
/// `dls_parts::dip::bits::<name>`.
pub fn code_fn(name: &str) -> Option<&'static str> {
    CODE.iter().find(|(n, ..)| *n == name).map(|&(.., f)| f)
}

/// Chips' clock inputs whose falling edge does nothing, as pin numbers: a
/// fall there need not compute the chip.
const RISING_CLOCKS: &[(&str, &[u8])] = &[
    ("7474", &[3, 11]),
    ("74160", &[2]),
    ("74161", &[2]),
    ("74162", &[2]),
    ("74163", &[2]),
    ("74173", &[7]),
    ("74273", &[11]),
    ("74374", &[11]),
    ("74377", &[11]),
    ("74574", &[11]),
];

/// The pins of chip `name` (as bits by pin number) whose falling edge
/// changes nothing.
pub fn rising_clocks(name: &str) -> u64 {
    RISING_CLOCKS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(0, |(_, pins)| pins.iter().fold(0, |m, &p| m | 1 << p))
}

const QUAD2: [(u8, u8, u8); 4] = [(1, 2, 3), (4, 5, 6), (9, 10, 8), (12, 13, 11)];
const QUAD2_NOR: [(u8, u8, u8); 4] = [(2, 3, 1), (5, 6, 4), (8, 9, 10), (11, 12, 13)];
const HEX: [(u8, u8); 6] = [(1, 2), (3, 4), (5, 6), (9, 8), (11, 10), (13, 12)];
const OCTAL_D: [u8; 8] = [3, 4, 7, 8, 13, 14, 17, 18];
const OCTAL_Q: [u8; 8] = [2, 5, 6, 9, 12, 15, 16, 19];
const FLOW_D: [u8; 8] = [2, 3, 4, 5, 6, 7, 8, 9];
const FLOW_Q: [u8; 8] = [19, 18, 17, 16, 15, 14, 13, 12];

#[inline]
fn quad(p: &mut BitPins, gates: &[(u8, u8, u8)], f: fn(bool, bool) -> bool) {
    for &(a, b, y) in gates {
        let v = f(p.high(a), p.high(b));
        p.set(y, v);
    }
}

/// Decoder outputs `outs`: the selected one low when enabled, the rest high.
#[inline]
fn decode(p: &mut BitPins, select: u64, enabled: bool, outs: &[u8]) {
    for (i, &y) in outs.iter().enumerate() {
        p.set(y, !(enabled && select == i as u64));
    }
}

/// Decoder outputs `outs`: the selected one high when enabled, the rest low.
#[inline]
fn decode_high(p: &mut BitPins, select: u64, enabled: bool, outs: &[u8]) {
    for (i, &y) in outs.iter().enumerate() {
        p.set(y, enabled && select == i as u64);
    }
}

/// 74160 .. 74163: the Logic version is `ttl::sync_counter`.
#[inline]
fn sync_counter(p: &mut BitPins, decade: bool, sync_clear: bool) {
    const D: [u8; 4] = [3, 4, 5, 6];
    const Q: [u8; 4] = [14, 13, 12, 11];
    let max = if decade { 9 } else { 15 };
    if !sync_clear && p.low(1) {
        p.state[0] = 0;
    } else if p.rose(2) {
        if sync_clear && p.low(1) {
            p.state[0] = 0;
        } else if p.low(9) {
            p.state[0] = p.bus(&D);
        } else if p.high(7) && p.high(10) {
            p.state[0] = if p.state[0] >= max { 0 } else { p.state[0] + 1 };
        }
    }
    let q = p.state[0];
    p.set_bus(&Q, q);
    p.set(15, p.high(10) && q == max);
}

#[inline]
fn alu_74181(p: &mut BitPins) {
    let a = p.bus(&[2, 23, 21, 19]);
    let b = p.bus(&[1, 22, 20, 18]);
    let s = p.bus(&[6, 5, 4, 3]);
    let (m, cn) = (p.high(8), p.high(7));
    let bit = |n: u64| s >> n & 1 == 1;
    let nb = !b & 0xf;
    let mask = |on: bool| if on { 0xf } else { 0 };
    let x = (a | (b & mask(bit(0))) | (nb & mask(bit(1)))) & 0xf;
    let y = a & ((nb & mask(bit(2))) | (b & mask(bit(3)))) & 0xf;
    let (f, carry_out) = if m {
        (!(x ^ y) & 0xf, false)
    } else {
        let sum = x + y + !cn as u64;
        (sum & 0xf, sum > 0xf)
    };
    p.set_bus(&[9, 10, 11, 13], f);
    // A=B is open-collector: high lets go.
    p.set(14, f == 0xf);
    p.set(16, !carry_out);
    p.set(15, x != 0xf);
    let g = (0..4).any(|i| y >> i & 1 == 1 && (i + 1..4).all(|j| x >> j & 1 == 1));
    p.set(17, !g);
}

#[inline]
fn d_ff(p: &mut BitPins, slot: usize, [clr, d, clk, pre, q, nq]: [u8; 6]) {
    match (p.low(pre), p.low(clr)) {
        (true, true) => {
            p.set(q, true);
            p.set(nq, true);
            return;
        }
        (true, false) => p.state[slot] = 1,
        (false, true) => p.state[slot] = 0,
        (false, false) => {
            if p.rose(clk) {
                p.state[slot] = p.high(d) as u64;
            }
        }
    }
    let v = p.state[slot] == 1;
    p.set(q, v);
    p.set(nq, !v);
}

/// Each chip's code, and the name of its function (for generated code,
/// which calls it directly).
macro_rules! chips {
    ($($name:literal => $f:ident),* $(,)?) => {
        const CODE: &[(&str, BitEval, &str)] = &[$(($name, $f, stringify!($f))),*];
    };
}

chips! {
    "7400" => chip_7400,
    "7402" => chip_7402,
    "7404" => chip_7404,
    "7414" => chip_7414,
    "7408" => chip_7408,
    "7432" => chip_7432,
    "7486" => chip_7486,
    "7474" => chip_7474,
    "74138" => chip_74138,
    "74139" => chip_74139,
    "74151" => chip_74151,
    "74153" => chip_74153,
    "74154" => chip_74154,
    "74157" => chip_74157,
    "74160" => chip_74160,
    "74161" => chip_74161,
    "74162" => chip_74162,
    "74163" => chip_74163,
    "74173" => chip_74173,
    "74181" => chip_74181,
    "74238" => chip_74238,
    "74244" => chip_74244,
    "74245" => chip_74245,
    "74273" => chip_74273,
    "74283" => chip_74283,
    "74374" => chip_74374,
    "74377" => chip_74377,
    "74541" => chip_74541,
    "74573" => chip_74573,
    "74574" => chip_74574,
    "74688" => chip_74688,
}

#[inline]
pub fn chip_7400(p: &mut BitPins) {
    quad(p, &QUAD2, |a, b| !(a && b));
}

#[inline]
pub fn chip_7402(p: &mut BitPins) {
    quad(p, &QUAD2_NOR, |a, b| !(a || b));
}

#[inline]
pub fn chip_7404(p: &mut BitPins) {
    for (a, y) in HEX {
        p.set(y, p.low(a));
    }
}

/// A Schmitt-trigger inverter: with only two levels, a 7404.
#[inline]
pub fn chip_7414(p: &mut BitPins) {
    chip_7404(p);
}

#[inline]
pub fn chip_7408(p: &mut BitPins) {
    quad(p, &QUAD2, |a, b| a && b);
}

#[inline]
pub fn chip_7432(p: &mut BitPins) {
    quad(p, &QUAD2, |a, b| a || b);
}

#[inline]
pub fn chip_7486(p: &mut BitPins) {
    quad(p, &QUAD2, |a, b| a != b);
}

#[inline]
pub fn chip_7474(p: &mut BitPins) {
    d_ff(p, 0, [1, 2, 3, 4, 5, 6]);
    d_ff(p, 1, [13, 12, 11, 10, 9, 8]);
}

#[inline]
pub fn chip_74138(p: &mut BitPins) {
    let enabled = p.high(6) && p.low(4) && p.low(5);
    let select = p.bus(&[1, 2, 3]);
    decode(p, select, enabled, &[15, 14, 13, 12, 11, 10, 9, 7]);
}

#[inline]
pub fn chip_74139(p: &mut BitPins) {
    let (s1, e1) = (p.bus(&[2, 3]), p.low(1));
    decode(p, s1, e1, &[4, 5, 6, 7]);
    let (s2, e2) = (p.bus(&[14, 13]), p.low(15));
    decode(p, s2, e2, &[12, 11, 10, 9]);
}

#[inline]
pub fn chip_74151(p: &mut BitPins) {
    const D: [u8; 8] = [4, 3, 2, 1, 15, 14, 13, 12];
    let y = p.low(7) && p.high(D[p.bus(&[11, 10, 9]) as usize]);
    p.set(5, y);
    p.set(6, !y);
}

#[inline]
pub fn chip_74153(p: &mut BitPins) {
    let s = p.bus(&[14, 2]) as usize;
    for (g, data, y) in [(1, [6, 5, 4, 3], 7), (15, [10, 11, 12, 13], 9)] {
        p.set(y, p.low(g) && p.high(data[s]));
    }
}

#[inline]
pub fn chip_74154(p: &mut BitPins) {
    let (s, e) = (p.bus(&[23, 22, 21, 20]), p.low(18) && p.low(19));
    decode(p, s, e, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17]);
}

#[inline]
pub fn chip_74157(p: &mut BitPins) {
    let (sel, enabled) = (p.high(1), p.low(15));
    for (a, b, y) in [(2, 3, 4), (5, 6, 7), (11, 10, 9), (14, 13, 12)] {
        p.set(y, enabled && p.high(if sel { b } else { a }));
    }
}

#[inline]
pub fn chip_74160(p: &mut BitPins) {
    sync_counter(p, true, false);
}

#[inline]
pub fn chip_74161(p: &mut BitPins) {
    sync_counter(p, false, false);
}

#[inline]
pub fn chip_74162(p: &mut BitPins) {
    sync_counter(p, true, true);
}

#[inline]
pub fn chip_74163(p: &mut BitPins) {
    sync_counter(p, false, true);
}

#[inline]
pub fn chip_74173(p: &mut BitPins) {
    const D: [u8; 4] = [14, 13, 12, 11];
    if p.high(15) {
        p.state[0] = 0;
    } else if p.rose(7) && p.low(9) && p.low(10) {
        p.state[0] = p.bus(&D);
    }
    let on = p.low(1) && p.low(2);
    p.set_bus_if(&[3, 4, 5, 6], p.state[0], on);
}

#[inline]
pub fn chip_74181(p: &mut BitPins) {
    alu_74181(p);
}

#[inline]
pub fn chip_74238(p: &mut BitPins) {
    let enabled = p.high(6) && p.low(4) && p.low(5);
    let select = p.bus(&[1, 2, 3]);
    decode_high(p, select, enabled, &[15, 14, 13, 12, 11, 10, 9, 7]);
}

#[inline]
pub fn chip_74244(p: &mut BitPins) {
    for (g, pairs) in [(1, [(2, 18), (4, 16), (6, 14), (8, 12)]), (19, [(11, 9), (13, 7), (15, 5), (17, 3)])]
    {
        let on = p.low(g);
        for (a, y) in pairs {
            p.set_bus_if(&[y], p.high(a) as u64, on);
        }
    }
}

#[inline]
pub fn chip_74245(p: &mut BitPins) {
    const A: [u8; 8] = [2, 3, 4, 5, 6, 7, 8, 9];
    const B: [u8; 8] = [18, 17, 16, 15, 14, 13, 12, 11];
    if p.high(19) {
        p.release(&A);
        p.release(&B);
    } else {
        let (from, to) = if p.high(1) { (A, B) } else { (B, A) };
        p.release(&from);
        let v = p.bus(&from);
        p.set_bus(&to, v);
    }
}

#[inline]
pub fn chip_74273(p: &mut BitPins) {
    if p.low(1) {
        p.state[0] = 0;
    } else if p.rose(11) {
        p.state[0] = p.bus(&OCTAL_D);
    }
    p.set_bus(&OCTAL_Q, p.state[0]);
}

#[inline]
pub fn chip_74283(p: &mut BitPins) {
    let a = p.bus(&[5, 3, 14, 12]);
    let b = p.bus(&[6, 2, 15, 11]);
    p.set_bus(&[4, 1, 13, 10, 9], a + b + p.high(7) as u64);
}

#[inline]
pub fn chip_74374(p: &mut BitPins) {
    if p.rose(11) {
        p.state[0] = p.bus(&OCTAL_D);
    }
    p.set_bus_if(&OCTAL_Q, p.state[0], p.low(1));
}

#[inline]
pub fn chip_74377(p: &mut BitPins) {
    if p.rose(11) && p.low(1) {
        p.state[0] = p.bus(&OCTAL_D);
    }
    p.set_bus(&OCTAL_Q, p.state[0]);
}

#[inline]
pub fn chip_74541(p: &mut BitPins) {
    let v = p.bus(&[2, 3, 4, 5, 6, 7, 8, 9]);
    p.set_bus_if(&[18, 17, 16, 15, 14, 13, 12, 11], v, p.low(1) && p.low(19));
}

/// A transparent latch: follows D while LE is high.
#[inline]
pub fn chip_74573(p: &mut BitPins) {
    if p.high(11) {
        p.state[0] = p.bus(&FLOW_D);
    }
    p.set_bus_if(&FLOW_Q, p.state[0], p.low(1));
}

#[inline]
pub fn chip_74574(p: &mut BitPins) {
    if p.rose(11) {
        p.state[0] = p.bus(&FLOW_D);
    }
    p.set_bus_if(&FLOW_Q, p.state[0], p.low(1));
}

#[inline]
pub fn chip_74688(p: &mut BitPins) {
    let pv = p.bus(&[2, 4, 6, 8, 11, 13, 15, 17]);
    let qv = p.bus(&[3, 5, 7, 9, 12, 14, 16, 18]);
    p.set(19, p.high(1) || pv != qv);
}
