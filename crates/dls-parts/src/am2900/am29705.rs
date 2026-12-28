//! The Am29705 register file.

use super::{Bits, Shown, levels};
use crate::edge::Edge;
use dls_core::{BitCode, Component, Delay, EvalContext, NS, PinBits, PinSpec};

const A: usize = 0;
const B: usize = 1;
const D: usize = 2;
const WE1_N: usize = 3;
const WE2_N: usize = 4;
const LE: usize = 5;
const ALO_N: usize = 6;
const OEA_N: usize = 7;
const OEB_N: usize = 8;
const YA: usize = 9;
const YB: usize = 10;

/// The Am29705: sixteen words of four bits that are read at two addresses
/// at once and written at one of them. It gives an Am2903 more registers.
///
/// Pins: `a` and `b` (the addresses; `b` is also the one written), `d`
/// (data in), `we1_n` and `we2_n` (the word at `b` is written for as long as
/// both are 0), `le` (the latches of what is read follow it while this is 1,
/// and hold it while it is 0), `alo_n` (0 clears the latch of `a`), `oea_n`
/// and `oeb_n` (0 enables `ya` and `yb`), and `ya` and `yb`, the words read.
///
/// It has no clock: a word being written is seen on the outputs at once if
/// the latches are open. With the clock on `we1_n` and `le` it works as one
/// that has: the words are read while the clock is high, and written while
/// it is low, when the outputs hold still. The words start at 0.
#[derive(Clone)]
pub struct Am29705 {
    words: [Bits; 16],
    /// The latches.
    a: Bits,
    b: Bits,
    /// What is written, and whether, has been known. Nothing is until then:
    /// when the simulation starts every input is unknown for a moment, which
    /// would else leave every word so.
    started: bool,
    shown: Shown<11>,
}

/// Whether something is done, as an edge that is or is not there: by a 0 on
/// `off`.
fn done(off: Bits) -> Edge {
    Edge::Yes.when(off.get().map(|level| level == 0))
}

fn hold(edge: Edge, held: Bits, next: Bits) -> Bits {
    edge.hold(held, next, held.or_maybe(next))
}

impl Default for Am29705 {
    fn default() -> Am29705 {
        let zero = Bits::default();
        Am29705 { words: [zero; 16], a: zero, b: zero, started: false, shown: Shown::new() }
    }
}

impl Am29705 {
    pub fn new() -> Am29705 {
        Am29705::default()
    }

    /// Word `n`, if it is known.
    pub fn word(&self, n: usize) -> Option<u8> {
        self.words[n].get().map(|v| v as u8)
    }

    /// The word `address` picks.
    fn read(&self, address: Bits) -> Bits {
        address.get().map_or(Bits::unknown(0xf), |n| self.words[n as usize & 0xf])
    }
}

impl Component for Am29705 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am29705");

    fn is_timeless(&self) -> bool {
        true
    }

    /// Its words and latches make it so. Its outputs do follow its inputs
    /// while the latches are open, but with an ALU between them and `d` it
    /// would else look like a loop.
    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "am29705"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", 4),
            PinSpec::input("b", 4),
            PinSpec::input("d", 4),
            PinSpec::input("we1_n", 1),
            PinSpec::input("we2_n", 1),
            PinSpec::input("le", 1),
            PinSpec::input("alo_n", 1),
            PinSpec::input("oea_n", 1),
            PinSpec::input("oeb_n", 1),
            PinSpec::output("ya", 4),
            PinSpec::output("yb", 4),
        ]
    }

    /// About its way from an address to a word.
    fn default_delay(&self) -> Delay {
        Delay::uniform(30 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let read = |pin| Bits::read(ctx, pin);
        let (a, b, d) = (read(A), read(B), read(D));
        let writes = done(read(WE1_N).or(read(WE2_N)));
        self.started |= writes != Edge::Maybe && b.x == 0;
        for address in b.possible().filter(|_| self.started) {
            let word = &mut self.words[address as usize & 0xf];
            *word = hold(writes, *word, if b.x == 0 { d } else { word.or_maybe(d) });
        }
        let open = done(read(LE).not(1));
        self.b = hold(open, self.b, self.read(b));
        self.a = hold(done(read(ALO_N)), hold(open, self.a, self.read(a)), Bits::default());
        let (ya, yb) = (self.a.enabled(read(OEA_N), 0xf), self.b.enabled(read(OEB_N), 0xf));
        self.shown.show(ctx, YA, 4, ya);
        self.shown.show(ctx, YB, 4, yb);
    }
}

impl BitCode for Am29705 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.eval_code(io);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let high = |io: &_, pin| levels(io, pin) & 1 == 1;
        let (a, b) = (levels(io, A) as usize & 0xf, levels(io, B) as usize & 0xf);
        if !high(io, WE1_N) && !high(io, WE2_N) {
            self.words[b] = Bits::known(levels(io, D) & 0xf);
        }
        if high(io, LE) {
            self.a = self.words[a];
            self.b = self.words[b];
        }
        if !high(io, ALO_N) {
            self.a = Bits::default();
        }
        for (pin, off, word) in [(YA, OEA_N, self.a), (YB, OEB_N, self.b)] {
            io.drive_enabled(pin, word.v as u64, if high(io, off) { 0 } else { 0xf });
        }
    }
}
