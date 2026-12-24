//! The Intel 4002 RAM.

use super::{A1, Count, Edge, M2, Phases, X2, X3, nibble, one};
use crate::io::bus::{Bits, Pins, drive_changed};
use dls_core::{BitCode, Component, Delay, EvalContext, IdleEdges, NS, PinBits, PinSpec};

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const SYNC: usize = 3;
const RESET: usize = 4;
const P0: usize = 5;
const CM: usize = 6;
const O: usize = 7;

const WRM: u8 = 0x0;
const WMP: u8 = 0x1;
const SBM: u8 = 0x8;
const RDM: u8 = 0x9;
const ADM: u8 = 0xb;

/// The Intel 4002: 320 bits of RAM, in four registers of sixteen 4-bit
/// main characters and four status characters, and a 4-line output port,
/// on the MCS-4 bus.
///
/// Pins: `d` (the data bus), `phi1`, `phi2`, `sync`, `reset` (1 clears the
/// memory and the port), `p0` (the chip select), `cm` (one of the
/// processor's CM-RAM lines) and `o` (the output port).
///
/// The four chips on one CM-RAM line are told apart by their number:
/// 0 and 1 for a 4002-1 with `p0` at 0 and at 1, 2 and 3 for a 4002-2. An
/// SRC sends the chip number and register in X2 (the chip in the high two
/// bits) and the character in X3; WRM, RDM, ADM, SBM, WR0 to WR3, RD0 to
/// RD3 and WMP then work on the chip it picked.
#[derive(Clone)]
pub struct I4002 {
    /// 4002-1 or 4002-2: 0 or 2, added to `p0` for the chip number.
    base: u8,
    main: [[u8; 16]; 4],
    status: [[u8; 4]; 4],
    out: u8,
    phases: Phases,
    count: Count,
    /// The last SRC picked this chip.
    selected: bool,
    /// The register, and the main character, the last SRC picked.
    reg: usize,
    character: usize,
    /// An SRC to this chip is under way: its X3 nibble is the character.
    src: bool,
    /// The I/O instruction of this cycle, by its OPA.
    io: Option<u8>,
    shown_d: Option<(u64, u64)>,
    shown_o: Option<(u64, u64)>,
}

impl I4002 {
    /// A 4002-1 (`variant` 1) or 4002-2 (`variant` 2).
    pub fn new(variant: u8) -> Result<I4002, String> {
        if !(1..=2).contains(&variant) {
            return Err(format!("variant: the 4002 is the 4002-1 or the 4002-2, not {variant}"));
        }
        Ok(I4002 {
            base: (variant - 1) * 2,
            main: [[0; 16]; 4],
            status: [[0; 4]; 4],
            out: 0,
            phases: Phases::default(),
            count: Count::default(),
            selected: false,
            reg: 0,
            character: 0,
            src: false,
            io: None,
            shown_d: None,
            shown_o: None,
        })
    }

    /// Main character `character` of register `reg`.
    pub fn main(&self, reg: usize, character: usize) -> u8 {
        self.main[reg][character]
    }

    /// Status character `n` of register `reg`.
    pub fn status(&self, reg: usize, n: usize) -> u8 {
        self.status[reg][n]
    }

    /// The output port's latch.
    pub fn port(&self) -> u8 {
        self.out
    }

    fn clear(&mut self) {
        self.main = [[0; 16]; 4];
        self.status = [[0; 4]; 4];
        self.out = 0;
        self.selected = false;
        self.src = false;
        self.io = None;
    }

    /// Carries out an I/O instruction that writes, with `v` from the bus.
    fn write(&mut self, op: u8, v: u8) {
        match op {
            WRM => self.main[self.reg][self.character] = v,
            WMP => self.out = v,
            4..=7 => self.status[self.reg][op as usize - 4] = v,
            _ => {}
        }
    }

    #[inline(always)]
    fn end_period(&mut self, pins: &impl Pins) {
        let bus = nibble(pins, D);
        let cm = one(pins, CM);
        match self.count.period() {
            Some(A1) => {
                self.io = None;
                self.src = false;
            }
            Some(M2) if cm => self.io = Some(bus),
            Some(X2) => match self.io {
                // SRC: the chip and register go out with CM-RAM.
                None if cm => {
                    let chip = self.base + one(pins, P0) as u8;
                    self.selected = bus >> 2 == chip;
                    self.src = self.selected;
                    if self.selected {
                        self.reg = (bus & 3) as usize;
                    }
                }
                Some(op) if self.selected => self.write(op, bus),
                _ => {}
            },
            Some(X3) if self.src => self.character = bus as usize,
            _ => {}
        }
        if one(pins, RESET) {
            self.clear();
        }
        self.count.end(one(pins, SYNC));
    }

    /// What this chip drives on the bus in the period now.
    fn bus(&self) -> Option<u8> {
        if self.count.period()? != X2 || !self.selected {
            return None;
        }
        match self.io? {
            SBM | RDM | ADM => Some(self.main[self.reg][self.character]),
            op @ 0xc..=0xf => Some(self.status[self.reg][op as usize - 0xc]),
            _ => None,
        }
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.phases.note(pins, PHI1, PHI2);
        drive_changed(pins, D, 4, &mut self.shown_d, 0, 0);
        drive_changed(pins, O, 4, &mut self.shown_o, self.out as u64, 0xf);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        match self.phases.edge(pins, PHI1, PHI2) {
            Edge::Start if !one(pins, RESET) => match self.bus() {
                Some(v) => drive_changed(pins, D, 4, &mut self.shown_d, v as u64, 0xf),
                None => drive_changed(pins, D, 4, &mut self.shown_d, 0, 0),
            },
            Edge::End => {
                self.end_period(pins);
                drive_changed(pins, D, 4, &mut self.shown_d, 0, 0);
                drive_changed(pins, O, 4, &mut self.shown_o, self.out as u64, 0xf);
            }
            _ => {}
        }
    }
}

impl Component for I4002 {
    dls_core::snapshot_by_clone!();
    bit_code!("I4002");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn idle_edges(&self) -> IdleEdges {
        Phases::idle(PHI2)
    }

    fn clocks_moved(&mut self, _fell: u64, _rose: u64) {
        self.phases.phi2_rose();
    }

    fn type_name(&self) -> &'static str {
        "i4002"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 4) },
            PinSpec::input("phi1", 1),
            PinSpec::input("phi2", 1),
            PinSpec::sampled("sync", 1),
            PinSpec::sampled("reset", 1),
            PinSpec::sampled("p0", 1),
            PinSpec::sampled("cm", 1),
            PinSpec::output("o", 4),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(100 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for I4002 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
