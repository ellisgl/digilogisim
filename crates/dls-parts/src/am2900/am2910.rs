//! The Am2910 microprogram controller.

use super::{Bits, Shown, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const I: usize = 0;
const CC_N: usize = 1;
const CCEN_N: usize = 2;
const RLD_N: usize = 3;
const CI: usize = 4;
const OE_N: usize = 5;
const CP: usize = 6;
const D: usize = 7;
const Y: usize = 8;
const FULL_N: usize = 9;
/// `pl_n`, `map_n` and `vect_n` are this pin and the two after it.
const PL_N: usize = 10;

const ALL: u16 = 0xfff;
/// The Am2910A's stack; the Am2910's has five words.
const DEPTH: usize = 9;

/// The Am2910: the address of the next microinstruction, of 12 bits, by
/// sixteen instructions for jumps, subroutines and loops, most of them on a
/// condition.
///
/// Pins: `i` (the instruction), `cc_n` (the condition: 0 passes), `ccen_n`
/// (1 passes whatever `cc_n` is), `rld_n` (0 loads the register from `d`,
/// whatever the instruction), `ci` (1 to go on to the next address, 0 to
/// stay), `oe_n` (0 enables `y`), `cp` (the clock), `d` (an address, or the
/// count of a loop), `y` (the address), `full_n` (0 while the stack is
/// full), and `pl_n`, `map_n` and `vect_n`, one of which is 0, to enable
/// what the instruction wants on `d`: the pipeline register, the mapping
/// memory or an interrupt's vector.
///
/// As `cp` rises, the program counter becomes `y` plus `ci`, and the
/// register, which also counts loops, and the stack do as the instruction
/// says. A push onto a full stack is over its top. All start at 0 and the
/// stack empty; the real chip has no reset either, and is started with
/// instruction 0 (JZ), which jumps to 0 and empties the stack.
#[derive(Clone)]
pub struct Am2910 {
    /// How many words the stack has.
    depth: u8,
    state: State,
    clock: Clock,
    shown: Shown<13>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    counter: Bits,
    register: Bits,
    /// How many words are on the stack; if that is not known, neither are
    /// the words.
    used: Option<u8>,
    stack: [Bits; DEPTH],
}

/// Where the next address comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Zero,
    Counter,
    Outside,
    Register,
    /// The top of the stack.
    Top,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stack {
    Hold,
    Push,
    Pop,
    Clear,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Count {
    Hold,
    Load,
    Down,
}

/// The datasheet's table of instructions: for instruction `i`, whether its
/// condition passes, and whether the register is 0.
#[inline(always)]
fn decode(i: u16, pass: bool, zero: bool) -> (Source, Stack, Count) {
    use Count::{Down, Load};
    use Source::*;
    use Stack::*;
    const KEEP: Count = Count::Hold;
    match (i, pass) {
        (0, _) => (Zero, Clear, KEEP),                                 // JZ
        (1, true) => (Outside, Push, KEEP),                            // CJS
        (2, _) => (Outside, Hold, KEEP),                               // JMAP
        (3 | 6, true) => (Outside, Hold, KEEP),                        // CJP, CJV
        (4, _) => (Counter, Push, if pass { Load } else { KEEP }),     // PUSH
        (5, _) => (if pass { Outside } else { Register }, Push, KEEP), // JSRP
        (7, _) => (if pass { Outside } else { Register }, Hold, KEEP), // JRP
        (8, _) if !zero => (Top, Hold, Down),                          // RFCT
        (8, _) => (Counter, Pop, KEEP),
        (9, _) if !zero => (Outside, Hold, Down), // RPCT
        (10, true) => (Top, Pop, KEEP),           // CRTN
        (11, true) => (Outside, Pop, KEEP),       // CJPP
        (12, _) => (Counter, Hold, Load),         // LDCT
        (13, false) => (Top, Hold, KEEP),         // LOOP
        (13, true) => (Counter, Pop, KEEP),
        (15, true) => (Counter, Pop, if zero { KEEP } else { Down }), // TWB
        (15, false) if !zero => (Top, Hold, Down),
        (15, false) => (Outside, Pop, KEEP),
        // CONT, and what does not pass.
        _ => (Counter, Hold, KEEP),
    }
}

/// Which of `pl_n`, `map_n` and `vect_n` is 0.
#[inline(always)]
fn enabled(i: u16) -> usize {
    match i {
        2 => 1,
        6 => 2,
        _ => 0,
    }
}

impl State {
    fn or_maybe(self, other: State) -> State {
        let mut state = State {
            counter: self.counter.or_maybe(other.counter),
            register: self.register.or_maybe(other.register),
            used: self.used.filter(|_| self.used == other.used),
            stack: std::array::from_fn(|n| self.stack[n].or_maybe(other.stack[n])),
        };
        state.forget();
        state
    }

    /// Without knowing how much is on the stack, its words are unknown.
    fn forget(&mut self) {
        if self.used.is_none() {
            self.stack = [Bits::unknown(ALL); DEPTH];
        }
    }

    /// The top of the stack. The real chip's is undefined with nothing on
    /// it; here it is the word that was last at the bottom.
    #[inline(always)]
    fn top(&self) -> Bits {
        self.stack[self.used.unwrap_or(0).saturating_sub(1) as usize]
    }

    #[inline(always)]
    fn address(&self, from: Source, d: Bits) -> Bits {
        match from {
            Source::Zero => Bits::default(),
            Source::Counter => self.counter,
            Source::Outside => d,
            Source::Register => self.register,
            Source::Top => self.top(),
        }
    }

    #[inline(always)]
    fn stack(&mut self, act: Stack, depth: u8) {
        self.used = match (act, self.used) {
            (Stack::Clear, _) => Some(0),
            (Stack::Push, Some(used)) => {
                let used = (used + 1).min(depth);
                self.stack[used as usize - 1] = self.counter;
                Some(used)
            }
            (Stack::Pop, Some(used)) => Some(used.saturating_sub(1)),
            (_, used) => used,
        };
    }

    /// Whether the register may be 0, and whether it may not.
    fn zeros(&self) -> impl Iterator<Item = bool> + Clone + use<> {
        let Bits { v, x } = self.register;
        let (may, may_not) = (v & !x == 0, v | x != 0);
        [(true, may), (false, may_not)].into_iter().filter(|w| w.1).map(|w| w.0)
    }
}

/// What the instruction pins may ask: instructions and whether they pass.
fn asked(ctx: &EvalContext<'_>) -> impl Iterator<Item = (u16, bool)> + Clone + use<> {
    let [i, cc_n, ccen_n] = [I, CC_N, CCEN_N].map(|pin| Bits::read(ctx, pin));
    let fails = Bits::any(ccen_n.possible().map(|high| if high == 1 { Bits::default() } else { cc_n }));
    i.possible().flat_map(move |i| fails.possible().map(move |fail| (i, fail == 0)))
}

impl Am2910 {
    /// With a stack of `depth` words, 5 or 9.
    pub fn new(depth: u8) -> Result<Am2910, String> {
        if !matches!(depth, 5 | 9) {
            return Err(format!("stack: {depth} is not 5 or 9"));
        }
        let zero = Bits::default();
        let state = State { counter: zero, register: zero, used: Some(0), stack: [zero; DEPTH] };
        Ok(Am2910 { depth, state, clock: Clock::new(), shown: Shown::new() })
    }

    fn address(&self, ctx: &EvalContext<'_>) -> Bits {
        let d = Bits::read(ctx, D);
        let ways = asked(ctx).flat_map(|(i, pass)| self.state.zeros().map(move |zero| (i, pass, zero)));
        Bits::any(ways.map(|(i, pass, zero)| self.state.address(decode(i, pass, zero).0, d)))
    }

    fn step(&mut self, edge: Edge, ctx: &EvalContext<'_>) {
        let held = self.state;
        let [ci, rld_n, d] = [CI, RLD_N, D].map(|pin| Bits::read(ctx, pin));
        let ways = asked(ctx).flat_map(|(i, pass)| held.zeros().map(move |zero| (i, pass, zero)));
        let after = |(i, pass, zero)| {
            let (from, stack, count) = decode(i, pass, zero);
            let mut state = held;
            state.stack(stack, self.depth);
            let counted = match count {
                Count::Hold => held.register,
                Count::Load => d,
                Count::Down => held.register.less_one(12),
            };
            state.register = Bits::any(rld_n.possible().map(|high| if high == 1 { counted } else { d }));
            state.counter = held.address(from, d).plus(ci, 12).mask(ALL);
            state
        };
        let state = ways.map(after).reduce(State::or_maybe).unwrap_or(held);
        self.state = edge.hold(held, state, held.or_maybe(state));
    }

    #[inline(always)]
    fn known_way(&self, io: &impl PinBits) -> (Source, Stack, Count) {
        let pass = levels(io, CCEN_N) & 1 == 1 || levels(io, CC_N) & 1 == 0;
        decode(levels(io, I) & 0xf, pass, self.state.register.v == 0)
    }

    #[inline(always)]
    fn known_drive(&self, io: &mut impl PinBits) {
        let (from, ..) = self.known_way(io);
        let y = self.state.address(from, Bits::known(levels(io, D) & ALL)).v;
        io.drive_enabled(Y, y as u64, if levels(io, OE_N) & 1 == 0 { ALL as u64 } else { 0 });
        io.drive(FULL_N, (self.state.used != Some(self.depth)) as u64);
        let on = enabled(levels(io, I) & 0xf);
        for n in 0..3 {
            io.drive(PL_N + n, (n != on) as u64);
        }
    }
}

impl Component for Am2910 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2910");

    fn is_timeless(&self) -> bool {
        true
    }

    /// Its registers make it so, though `y` does follow the inputs too.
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
        "am2910"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("i", 4),
            PinSpec::input("cc_n", 1),
            PinSpec::input("ccen_n", 1),
            PinSpec::sampled("rld_n", 1),
            PinSpec::sampled("ci", 1),
            PinSpec::input("oe_n", 1),
            PinSpec::input("cp", 1),
            PinSpec::input("d", 12),
            PinSpec::output("y", 12),
            PinSpec::output("full_n", 1),
            PinSpec::output("pl_n", 1),
            PinSpec::output("map_n", 1),
            PinSpec::output("vect_n", 1),
        ]
    }

    /// The Am2910A's longest way, from the clock to `y`.
    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            self.step(edge, ctx);
        }
        let y = self.address(ctx).enabled(Bits::read(ctx, OE_N), ALL);
        self.shown.show(ctx, Y, 12, y);
        let full_n = match self.state.used {
            Some(used) => Bits::known((used != self.depth) as u16),
            None => Bits::unknown(1),
        };
        self.shown.show(ctx, FULL_N, 1, Some(full_n));
        let i = Bits::read(ctx, I);
        for n in 0..3 {
            let level = Bits::of(i.possible().map(|i| (enabled(i) != n) as u16));
            self.shown.show(ctx, PL_N + n, 1, Some(level));
        }
    }
}

impl BitCode for Am2910 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.known_drive(io);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        if io.rose(CP) {
            let (from, stack, count) = self.known_way(io);
            let d = Bits::known(levels(io, D) & ALL);
            let y = self.state.address(from, d).v;
            self.state.stack(stack, self.depth);
            if levels(io, RLD_N) & 1 == 0 || count == Count::Load {
                self.state.register = d;
            } else if count == Count::Down {
                self.state.register.v = self.state.register.v.wrapping_sub(1) & ALL;
            }
            self.state.counter = Bits::known((y + (levels(io, CI) & 1)) & ALL);
        }
        self.known_drive(io);
    }
}
