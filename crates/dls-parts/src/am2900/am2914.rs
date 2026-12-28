//! The Am2914 vectored priority interrupt controller.

use super::{Bits, Shown, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const P_N: usize = 0;
const LB: usize = 1;
const I: usize = 2;
const IE_N: usize = 3;
const ID_N: usize = 4;
const GAR_N: usize = 5;
const GE_N: usize = 6;
const CP: usize = 7;
const M: usize = 8;
const S: usize = 9;
const V: usize = 10;
const IR_N: usize = 11;
const RD_N: usize = 12;
const PD: usize = 13;
const GAS_N: usize = 14;
const GS_N: usize = 15;
const SO_N: usize = 16;

// The instructions, by AMD's names.
const MCLR: u16 = 0;
const CLRIN: u16 = 1;
const CLRMB: u16 = 2;
const CLRMR: u16 = 3;
const CLRVC: u16 = 4;
const RDVC: u16 = 5;
const RDSTA: u16 = 6;
const RDM: u16 = 7;
const SETM: u16 = 8;
const LDSTA: u16 = 9;
const BCLRM: u16 = 10;
const BSETM: u16 = 11;
const CLRM: u16 = 12;
const DISIN: u16 = 13;
const LDM: u16 = 14;
const ENIN: u16 = 15;
/// `ie_n` is 1.
const NONE: u16 = 16;

/// The Am2914: it takes eight interrupt requests, picks the highest that is
/// not masked, and asks for an interrupt if it is no lower than the level in
/// its status register. Several of them work as one for more requests.
///
/// Pins: `p_n` (the requests, by a 0; 7 is the highest), `lb` (0: a request
/// is remembered, however short; 1: it counts only while it is there), `i`
/// (the instruction) and `ie_n` (0 enables it), `m` (the mask register out,
/// or in, or the requests to clear), `s` (the status register out or in),
/// `v` (the number of the request, while it is read), `ir_n` (open
/// collector, so that those of several chips can be joined; it needs a
/// pull-up: 0 asks for an interrupt), `cp` (the clock).
///
/// For several chips: `rd_n` goes to `id_n` of the next lower chip, or `pd`
/// to an Am2902 that makes every chip's `id_n`; `gas_n` goes to `gar_n` of
/// the next higher one; `ge_n` (0: the status loaded is for this chip) and
/// `gs_n` (0: the lowest level allowed is this chip's) are the status's
/// higher bits. The highest chip's `so_n` (0: its level 7 was read, so that
/// no request can pass) goes to its own `id_n`. The lowest one's `gar_n` is
/// 0, and so is `ge_n` of a chip on its own.
///
/// The instructions: 0 clears everything and enables interrupts; 1 clears
/// all requests, 2 those that are 1 on `m`, 3 those that are masked, 4 the
/// one that was read last; 5 reads the request's number, and sets the status
/// to the level above it; 6 reads the status and 9 loads it; 7 reads the
/// mask, 14 loads it, 8 sets all of it and 12 clears it, 11 sets and 10
/// clears the bits that are 1 on `m`; 15 enables interrupts and 13 disables
/// them. A 1 in the mask is a request that is not let through.
///
/// All of it is done as `cp` rises, the clearing of remembered requests too,
/// which the real chip does for as long as the instruction is there. A
/// request reaches the outputs with the next `cp`.
#[derive(Clone)]
pub struct Am2914 {
    /// The requests remembered.
    latches: Bits,
    /// Which of the requests have been known. The others are not remembered:
    /// when the simulation starts every input is unknown for a moment.
    seen: u16,
    registers: Registers,
    clock: Clock,
    shown: Shown<17>,
}

#[derive(Clone, Copy, Default)]
struct Registers {
    /// The requests that are looked at.
    requests: Bits,
    mask: Bits,
    status: Bits,
    /// The number read last, and whether it was this chip's.
    last: Bits,
    was_read: Bits,
    gs_n: Bits,
    /// Interrupts are enabled.
    enabled: Bits,
    so_n: Bits,
}

impl Registers {
    fn or_maybe(self, other: Registers) -> Registers {
        Registers {
            requests: self.requests.or_maybe(other.requests),
            mask: self.mask.or_maybe(other.mask),
            status: self.status.or_maybe(other.status),
            last: self.last.or_maybe(other.last),
            was_read: self.was_read.or_maybe(other.was_read),
            gs_n: self.gs_n.or_maybe(other.gs_n),
            enabled: self.enabled.or_maybe(other.enabled),
            so_n: self.so_n.or_maybe(other.so_n),
        }
    }

    /// The same, whose bits are known to be known.
    #[inline(always)]
    fn known(self) -> Registers {
        let known = |bits: Bits| Bits::known(bits.v);
        Registers {
            requests: known(self.requests),
            mask: known(self.mask),
            status: known(self.status),
            last: known(self.last),
            was_read: known(self.was_read),
            gs_n: known(self.gs_n),
            enabled: known(self.enabled),
            so_n: known(self.so_n),
        }
    }
}

/// What the requests come to.
#[derive(Clone, Copy)]
struct Found {
    /// There is one that is not masked.
    any: Bits,
    /// The highest one's number.
    number: Bits,
    /// It is no lower than the status.
    passes: Bits,
}

/// The number of the highest of the `requests`, 0 if there are none, and
/// whether there is one that is no lower than `status`.
#[inline(always)]
fn highest(requests: u16, status: u16) -> (u16, u16) {
    let number = 15 - (requests | 1).leading_zeros() as u16;
    (number, (requests != 0 && number >= status) as u16)
}

/// One bit, on all of the `all` bits.
#[inline(always)]
fn each(bit: Bits, all: u16) -> Bits {
    let on = |level: u16| if level & 1 == 1 { all } else { 0 };
    Bits { v: on(bit.v), x: on(bit.x) }
}

/// What the pins are given at the clock.
struct Inputs {
    m: Bits,
    s: Bits,
    id_n: Bits,
    gar_n: Bits,
    ge_n: Bits,
}

impl Inputs {
    #[inline(always)]
    fn read(read: impl Fn(usize) -> Bits) -> Inputs {
        Inputs { m: read(M), s: read(S), id_n: read(ID_N), gar_n: read(GAR_N), ge_n: read(GE_N) }
    }
}

impl Default for Am2914 {
    fn default() -> Am2914 {
        Am2914 {
            latches: Bits::default(),
            seen: 0,
            registers: Registers::default(),
            clock: Clock::new(),
            shown: Shown::new(),
        }
    }
}

impl Am2914 {
    pub fn new() -> Am2914 {
        Am2914::default()
    }

    /// The mask register, if it is known.
    pub fn mask(&self) -> Option<u8> {
        self.registers.mask.get().map(|v| v as u8)
    }

    /// The status register, if it is known.
    pub fn status(&self) -> Option<u8> {
        self.registers.status.get().map(|v| v as u8)
    }

    /// The latches after the inputs `wanted`, the requests as ones, and `lb`.
    #[inline(always)]
    fn latch(&self, wanted: Bits, lb: Bits) -> Bits {
        self.latches.and(each(lb.not(1), 0xff)).or(wanted)
    }
}

impl Registers {
    #[inline(always)]
    fn found_known(&self) -> Found {
        let requests = self.requests.v & !self.mask.v & 0xff;
        let (number, passes) = highest(requests, self.status.v);
        Found {
            any: Bits::known((requests != 0) as u16),
            number: Bits::known(number),
            passes: Bits::known(passes),
        }
    }

    fn found(&self) -> Found {
        let requests = self.requests.and(self.mask.not(0xff));
        let ways = requests.possible().flat_map(|r| self.status.possible().map(move |s| highest(r, s)));
        Found {
            any: requests.is_zero().not(1),
            number: Bits::of(ways.clone().map(|way| way.0)),
            passes: Bits::of(ways.map(|way| way.1)),
        }
    }

    /// `gas_n`: 0 while a 7 is read.
    #[inline(always)]
    fn advance(&self, op: u16, found: Found, id_n: Bits) -> Bits {
        if op != RDVC {
            return Bits::known(1);
        }
        found.passes.and(id_n).and(found.number.not(7).is_zero()).not(1)
    }

    /// The requests that instruction `op` clears.
    #[inline(always)]
    fn cleared(&self, op: u16, m: Bits) -> Bits {
        match op {
            MCLR | CLRIN => Bits::known(0xff),
            CLRMB => m,
            CLRMR => self.mask,
            CLRVC => {
                let last = match self.last.get() {
                    Some(n) => Bits::known(1 << (n & 7)),
                    None => Bits::of(self.last.possible().map(|n| 1 << (n & 7))),
                };
                last.and(each(self.was_read, 0xff))
            }
            _ => Bits::known(0),
        }
    }

    /// What the clock makes of the registers with instruction `op`.
    #[inline(always)]
    fn next(&self, op: u16, found: Found, latches: Bits, given: &Inputs) -> Registers {
        let passes = found.passes.and(given.id_n);
        let gas_n = self.advance(op, found, given.id_n);
        let mut next = *self;
        next.requests = latches.and(self.cleared(op, given.m).not(0xff));
        match op {
            MCLR => {
                next.mask = Bits::known(0);
                next.status = Bits::known(0);
                next.was_read = Bits::known(0);
                next.gs_n = given.gar_n;
                next.enabled = Bits::known(1);
                next.so_n = gas_n;
            }
            CLRIN | CLRVC => next.was_read = Bits::known(0),
            RDVC => {
                next.status = found.number.plus(Bits::known(1), 3).mask(7).and(each(passes, 7));
                next.last = found.number;
                next.was_read = passes;
                next.gs_n = given.gar_n.and(found.any.not(1)).or(gas_n.not(1)).or(given.id_n.not(1));
                next.so_n = gas_n;
            }
            LDSTA => {
                next.status = given.s.and(each(given.ge_n.not(1), 7));
                next.gs_n = given.ge_n;
                next.so_n = gas_n;
            }
            SETM => next.mask = Bits::known(0xff),
            CLRM => next.mask = Bits::known(0),
            LDM => next.mask = given.m,
            BSETM => next.mask = self.mask.or(given.m),
            BCLRM => next.mask = self.mask.and(given.m.not(0xff)),
            ENIN => next.enabled = Bits::known(1),
            DISIN => next.enabled = Bits::known(0),
            _ => {}
        }
        next
    }

    /// What goes on `m`, `s` and `v` with instruction `op`: the bits, and a
    /// 0 if they are enabled.
    #[inline(always)]
    fn buses(&self, op: u16, found: Found, id_n: Bits) -> [(Bits, Bits); 3] {
        let off = |off: bool| Bits::known(off as u16);
        let status_off = if op == RDSTA { self.gs_n } else { off(true) };
        let number_off = if op == RDVC { found.passes.and(id_n).not(1) } else { off(true) };
        [(self.mask, off(!matches!(op, RDM | CLRMR))), (self.status, status_off), (found.number, number_off)]
    }

    /// `ir_n`, `rd_n` and `pd`.
    #[inline(always)]
    fn requests(&self, found: Found, id_n: Bits) -> [Bits; 3] {
        [
            found.passes.and(id_n).and(self.enabled).not(1),
            id_n.and(self.gs_n).and(found.passes.not(1)),
            self.gs_n.not(1).or(found.passes),
        ]
    }
}

impl Component for Am2914 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2914");

    fn is_timeless(&self) -> bool {
        true
    }

    /// Its registers make it so. `rd_n` and `gas_n` do follow inputs too,
    /// but between the chips of a cascade they would else look like a loop.
    fn is_sequential(&self) -> bool {
        true
    }

    fn rising_clocks(&self) -> u64 {
        1 << CP
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one clock
    }

    fn type_name(&self) -> &'static str {
        "am2914"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("p_n", 8),
            PinSpec::input("lb", 1),
            PinSpec::input("i", 4),
            PinSpec::input("ie_n", 1),
            PinSpec::input("id_n", 1),
            PinSpec::sampled("gar_n", 1),
            PinSpec::sampled("ge_n", 1),
            PinSpec::input("cp", 1),
            PinSpec { sampled: true, ..PinSpec::inout("m", 8) },
            PinSpec { sampled: true, ..PinSpec::inout("s", 3) },
            PinSpec::output("v", 3),
            PinSpec::output("ir_n", 1),
            PinSpec::output("rd_n", 1),
            PinSpec::output("pd", 1),
            PinSpec::output("gas_n", 1),
            PinSpec::output("gs_n", 1),
            PinSpec::output("so_n", 1),
        ]
    }

    /// About its way from the clock to the number.
    fn default_delay(&self) -> Delay {
        Delay::uniform(70 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let read = |pin| Bits::read(ctx, pin);
        let (p_n, i, ie_n) = (read(P_N), read(I), read(IE_N));
        self.seen |= !p_n.x;
        let wanted = p_n.not(0xff).mask(self.seen);
        self.latches = self.latch(wanted, read(LB));
        // Every instruction that it may be.
        let on = ie_n != Bits::known(1);
        let off = (ie_n != Bits::known(0)).then_some(NONE);
        let ops = i.possible().filter(move |_| on).chain(off);
        let given = Inputs::read(read);
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            let old = self.registers;
            let found = old.found();
            let next = ops.clone().map(|op| old.next(op, found, self.latches, &given));
            let next = next.reduce(Registers::or_maybe).unwrap_or(old);
            let cleared = Bits::any(ops.clone().map(|op| old.cleared(op, given.m)));
            let latches = self.latches.and(cleared.not(0xff)).or(wanted);
            if edge == Edge::Yes {
                (self.registers, self.latches) = (next, latches);
            } else {
                (self.registers, self.latches) = (old.or_maybe(next), self.latches.or_maybe(latches));
            }
        }
        let registers = self.registers;
        let found = registers.found();
        for (n, (pin, width)) in [(M, 8), (S, 3), (V, 3)].into_iter().enumerate() {
            let ways = ops.clone().map(|op| registers.buses(op, found, given.id_n)[n]);
            let off = Bits::any(ways.clone().map(|way| way.1));
            let bits = Bits::any(ways.map(|way| way.0));
            self.shown.show(ctx, pin, width, bits.enabled(off, (1 << width) - 1));
        }
        let [ir_n, rd_n, pd] = registers.requests(found, given.id_n);
        self.shown.show(ctx, IR_N, 1, (ir_n != Bits::known(1)).then_some(ir_n));
        let gas_n = Bits::any(ops.map(|op| registers.advance(op, found, given.id_n)));
        let singles =
            [(RD_N, rd_n), (PD, pd), (GAS_N, gas_n), (GS_N, registers.gs_n), (SO_N, registers.so_n)];
        for (pin, level) in singles {
            self.shown.show(ctx, pin, 1, Some(level));
        }
    }
}

impl BitCode for Am2914 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.known_step(io, false);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let rose = io.rose(CP);
        self.known_step(io, rose);
    }
}

impl Am2914 {
    /// The same as `evaluate`, where nothing is unknown.
    #[inline(always)]
    fn known_step(&mut self, io: &mut impl PinBits, rose: bool) {
        let read = |io: &_, pin| Bits::known(levels(io, pin));
        let wanted = Bits::known(!levels(io, P_N) & 0xff);
        self.seen = 0xff;
        self.latches = Bits::known(self.latch(wanted, read(io, LB)).v);
        let op = if levels(io, IE_N) & 1 == 1 { NONE } else { levels(io, I) & 0xf };
        let mut registers = self.registers.known();
        if rose {
            let given = Inputs::read(|pin| read(io, pin));
            let cleared = registers.cleared(op, given.m).v;
            registers = registers.next(op, registers.found_known(), self.latches, &given).known();
            self.registers = registers;
            self.latches = Bits::known(self.latches.v & !cleared | wanted.v);
        }
        let id_n = read(io, ID_N).mask(1);
        let found = registers.found_known();
        let buses = registers.buses(op, found, id_n);
        for ((pin, all), (bits, off)) in [(M, 0xff), (S, 7), (V, 7)].into_iter().zip(buses) {
            io.drive_enabled(pin, (bits.v & all) as u64, if off.v & 1 == 1 { 0 } else { all as u64 });
        }
        let [ir_n, rd_n, pd] = registers.requests(found, id_n);
        io.drive_enabled(IR_N, 0, (ir_n.v & 1 ^ 1) as u64);
        let gas_n = registers.advance(op, found, id_n);
        let singles =
            [(RD_N, rd_n), (PD, pd), (GAS_N, gas_n), (GS_N, registers.gs_n), (SO_N, registers.so_n)];
        for (pin, level) in singles {
            io.drive_enabled(pin, (level.v & 1) as u64, 1);
        }
    }
}
