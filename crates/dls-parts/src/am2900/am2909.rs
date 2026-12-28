//! The Am2909 and Am2911 microprogram sequencer slices.

use super::{Bits, Shown, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const S: usize = 0;
const FE_N: usize = 1;
const PUP: usize = 2;
const RE_N: usize = 3;
const D: usize = 4;
const ZERO_N: usize = 5;
const OE_N: usize = 6;
const CN: usize = 7;
const CP: usize = 8;
const Y: usize = 9;
const CN4: usize = 10;
/// The Am2909 alone has these two.
const R: usize = 11;
const OR: usize = 12;

/// The Am2909, and the Am2911: four bits of the address of the next
/// microinstruction, which comes from the program counter, a register, the
/// top of a stack of four words, or straight from outside. Slices side by
/// side, `cn4` to `cn`, make a longer address.
///
/// Pins: `s` (which of the four `y` is, in that order), `fe_n` (0 enables
/// the stack), `pup` (1 pushes, 0 pops), `re_n` (0 loads the register), `d`
/// (the address from outside), `zero_n` (0 makes `y` 0), `oe_n` (0 enables
/// `y`), `cn` (carry into the incrementer: 1 to go on, 0 to stay), `cp`
/// (the clock), `y` (the address), `cn4` (carry out), and on the Am2909 `r`
/// (what the register loads) and `or` (bits to set in `y`, 0 for none; open,
/// they are 1). The Am2911's register loads `d`.
///
/// As `cp` rises, the program counter becomes `y` plus `cn`, whether `y` is
/// enabled or not; a push stores what it was before. The stack goes round:
/// a fifth push is over the oldest word, and a word popped comes back after
/// three more. All start at 0.
#[derive(Clone)]
pub struct Am2909 {
    /// An Am2911: `r` is `d`, and there is no `or`.
    joined: bool,
    state: State,
    clock: Clock,
    shown: Shown<11>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    counter: Bits,
    register: Bits,
    /// The top first.
    stack: [Bits; 4],
}

impl State {
    /// What is known if it is either this or `other`.
    fn or_maybe(self, other: State) -> State {
        State {
            counter: self.counter.or_maybe(other.counter),
            register: self.register.or_maybe(other.register),
            stack: std::array::from_fn(|n| self.stack[n].or_maybe(other.stack[n])),
        }
    }

    #[inline(always)]
    fn push(&mut self) {
        let [a, b, c, _] = self.stack;
        self.stack = [self.counter, a, b, c];
    }

    #[inline(always)]
    fn pop(&mut self) {
        self.stack.rotate_left(1);
    }
}

impl Am2909 {
    /// An Am2909.
    pub fn new() -> Am2909 {
        let zero = Bits::default();
        Am2909 {
            joined: false,
            state: State { counter: zero, register: zero, stack: [zero; 4] },
            clock: Clock::new(),
            shown: Shown::new(),
        }
    }

    /// An Am2911.
    pub fn am2911() -> Am2909 {
        Am2909 { joined: true, ..Am2909::new() }
    }

    /// The address, enabled or not, and the carry out above it.
    fn address(&self, ctx: &EvalContext<'_>) -> Bits {
        let State { counter, register, stack } = self.state;
        let sources = [counter, register, stack[0], Bits::read(ctx, D)];
        let source = Bits::any(Bits::read(ctx, S).possible().map(|s| sources[s as usize]));
        let set = if self.joined { Bits::default() } else { Bits::read(ctx, OR) };
        let zeroed = Bits::read(ctx, ZERO_N).possible();
        Bits::any(zeroed.map(|high| if high == 1 { source.or(set) } else { Bits::default() }))
    }

    fn step(&mut self, edge: Edge, ctx: &EvalContext<'_>, next: Bits) {
        let held = self.state;
        let mut state = held;
        let [fe_n, pup, re_n] = [FE_N, PUP, RE_N].map(|pin| Bits::read(ctx, pin));
        // Each thing the stack may do.
        let stacks = fe_n.possible().flat_map(|off| pup.possible().map(move |push| (off, push)));
        let after = |(off, push)| {
            let mut state = held;
            match (off, push) {
                (0, 1) => state.push(),
                (0, _) => state.pop(),
                _ => {}
            }
            state
        };
        if let Some(any) = stacks.map(after).reduce(State::or_maybe) {
            state = any;
        }
        let from = Bits::read(ctx, if self.joined { D } else { R });
        state.register = Bits::any(re_n.possible().map(|off| if off == 1 { held.register } else { from }));
        state.counter = next;
        self.state = edge.hold(held, state, held.or_maybe(state));
    }

    #[inline(always)]
    fn known_address(&self, io: &impl PinBits) -> u16 {
        let source = match levels(io, S) & 3 {
            0 => self.state.counter.v,
            1 => self.state.register.v,
            2 => self.state.stack[0].v,
            _ => levels(io, D) & 0xf,
        };
        let set = if self.joined { 0 } else { levels(io, OR) & 0xf };
        if levels(io, ZERO_N) & 1 == 0 { 0 } else { source | set }
    }

    #[inline(always)]
    fn known_drive(&self, io: &mut impl PinBits) {
        let y = self.known_address(io);
        io.drive_enabled(Y, y as u64, if levels(io, OE_N) & 1 == 0 { 0xf } else { 0 });
        io.drive(CN4, ((y + (levels(io, CN) & 1)) >> 4) as u64);
    }
}

impl Default for Am2909 {
    fn default() -> Am2909 {
        Am2909::new()
    }
}

impl Component for Am2909 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2909");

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
        if self.joined { "am2911" } else { "am2909" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![
            PinSpec::input("s", 2),
            PinSpec::sampled("fe_n", 1),
            PinSpec::sampled("pup", 1),
            PinSpec::sampled("re_n", 1),
            PinSpec::input("d", 4),
            PinSpec::input("zero_n", 1),
            PinSpec::input("oe_n", 1),
            PinSpec::input("cn", 1),
            PinSpec::input("cp", 1),
            PinSpec::output("y", 4),
            PinSpec::output("cn4", 1),
        ];
        if !self.joined {
            pins.extend([PinSpec::sampled("r", 4), PinSpec::input("or", 4)]);
        }
        pins
    }

    /// The longest way of the data sheet's Am2909A, from the clock to `y`.
    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let cn = Bits::read(ctx, CN);
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            let next = self.address(ctx).plus(cn, 4).mask(0xf);
            self.step(edge, ctx, next);
        }
        let y = self.address(ctx);
        self.shown.show(ctx, CN4, 1, Some(y.plus(cn, 4).bit(4)));
        let y = y.enabled(Bits::read(ctx, OE_N), 0xf);
        self.shown.show(ctx, Y, 4, y);
    }
}

impl BitCode for Am2909 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.known_drive(io);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        if io.rose(CP) {
            let next = (self.known_address(io) + (levels(io, CN) & 1)) & 0xf;
            if levels(io, FE_N) & 1 == 0 {
                if levels(io, PUP) & 1 == 1 { self.state.push() } else { self.state.pop() }
            }
            if levels(io, RE_N) & 1 == 0 {
                self.state.register = Bits::known(levels(io, if self.joined { D } else { R }) & 0xf);
            }
            self.state.counter = Bits::known(next);
        }
        self.known_drive(io);
    }
}
