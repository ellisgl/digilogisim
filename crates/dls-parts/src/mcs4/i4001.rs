//! The Intel 4001 ROM.

use super::{A1, A2, A3, Count, Edge, M1, M2, Phases, X2, nibble, one};
use crate::io::bus::{Bits, Pins, drive_changed};
use dls_core::{BitCode, Component, Delay, EvalContext, IdleEdges, NS, PinBits, PinSpec};

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const SYNC: usize = 3;
const RESET: usize = 4;
const CL: usize = 5;
const CM: usize = 6;
const IO: usize = 7;

/// WRR: write the accumulator to the selected ROM's port.
const WRR: u8 = 0x2;
/// RDR: read the selected ROM's port into the accumulator.
const RDR: u8 = 0xa;

/// The Intel 4001: 256 bytes of mask-programmed ROM and a 4-line I/O port,
/// on the MCS-4 bus.
///
/// Pins: `d` (the data bus), `phi1`, `phi2`, `sync`, `reset`, `cl` (1
/// clears the output lines), `cm` (the processor's CM-ROM) and `io` (the
/// port, 4 lines).
///
/// Its chip number, 0 to 15, set by the mask on the real chip, is the
/// address's high nibble it answers to in A3, and the number an SRC picks
/// its port by. Each port line is an output or an input, also set by the
/// mask: WRR latches the bus into the output lines; RDR reads the input
/// lines, and the output lines' latches. Input lines nothing drives read
/// as 1.
#[derive(Clone)]
pub struct I4001 {
    chip: u8,
    /// The port lines that are inputs, io0 in bit 0.
    inputs: u8,
    rom: Box<[u8; 256]>,
    phases: Phases,
    count: Count,
    addr: u8,
    /// This chip's number was sent in A3: it sends the instruction.
    selected: bool,
    /// The last SRC picked this chip's port.
    port: bool,
    /// The I/O instruction of this cycle, by its OPA.
    io: Option<u8>,
    out: u8,
    shown_d: Option<(u64, u64)>,
    shown_io: Option<(u64, u64)>,
}

impl I4001 {
    /// A 4001 with chip number `chip`, input lines `inputs` (io0 in bit
    /// 0) and the bytes `image`.
    pub fn new(chip: u8, inputs: u8, image: &[u64]) -> Result<I4001, String> {
        if chip > 15 {
            return Err(format!("chip: a 4001's number is 0 to 15, not {chip}"));
        }
        if image.len() > 256 {
            return Err(format!("the 4001 holds 256 bytes, but {} were given", image.len()));
        }
        let mut rom = Box::new([0; 256]);
        for (byte, &word) in rom.iter_mut().zip(image) {
            *byte = word as u8;
        }
        Ok(I4001 {
            chip,
            inputs: inputs & 0xf,
            rom,
            phases: Phases::default(),
            count: Count::default(),
            addr: 0,
            selected: false,
            port: false,
            io: None,
            out: 0,
            shown_d: None,
            shown_io: None,
        })
    }

    /// The output lines' latches.
    pub fn port(&self) -> u8 {
        self.out
    }

    fn clear(&mut self) {
        self.selected = false;
        self.port = false;
        self.io = None;
        self.out = 0;
    }

    #[inline(always)]
    fn end_period(&mut self, pins: &impl Pins) {
        let bus = nibble(pins, D);
        let cm = one(pins, CM);
        match self.count.period() {
            Some(A1) => {
                self.addr = bus;
                self.io = None;
            }
            Some(A2) => self.addr |= bus << 4,
            Some(A3) => self.selected = cm && bus == self.chip,
            Some(M2) if cm => self.io = Some(bus),
            Some(X2) => match self.io {
                // SRC: the chip number goes out with CM-ROM.
                None if cm => self.port = bus == self.chip,
                Some(WRR) if self.port => self.out = bus,
                _ => {}
            },
            _ => {}
        }
        if one(pins, RESET) {
            self.clear();
        }
        self.count.end(one(pins, SYNC));
    }

    /// What this chip drives on the bus in the period now.
    #[inline(always)]
    fn bus(&self, pins: &impl Pins) -> Option<u8> {
        let byte = self.rom[self.addr as usize];
        match self.count.period()? {
            M1 if self.selected => Some(byte >> 4),
            M2 if self.selected => Some(byte & 0xf),
            X2 if self.port && self.io == Some(RDR) => {
                let lines = pins.pulled_up(IO) as u8;
                Some((lines & self.inputs | self.out & !self.inputs) & 0xf)
            }
            _ => None,
        }
    }

    #[inline(always)]
    fn drive_port(&mut self, pins: &mut impl Pins) {
        if one(pins, CL) {
            self.out = 0;
        }
        let outputs = !self.inputs & 0xf;
        drive_changed(pins, IO, 4, &mut self.shown_io, (self.out & outputs) as u64, outputs as u64);
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.phases.note(pins, PHI1, PHI2);
        drive_changed(pins, D, 4, &mut self.shown_d, 0, 0);
        self.drive_port(pins);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        match self.phases.edge(pins, PHI1, PHI2) {
            Edge::Start if !one(pins, RESET) => match self.bus(pins) {
                Some(v) => drive_changed(pins, D, 4, &mut self.shown_d, v as u64, 0xf),
                None => drive_changed(pins, D, 4, &mut self.shown_d, 0, 0),
            },
            Edge::End => {
                self.end_period(pins);
                drive_changed(pins, D, 4, &mut self.shown_d, 0, 0);
            }
            _ => {}
        }
        self.drive_port(pins);
    }
}

impl Component for I4001 {
    dls_core::snapshot_by_clone!();
    bit_code!("I4001");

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
        "i4001"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 4) },
            PinSpec::input("phi1", 1),
            PinSpec::input("phi2", 1),
            PinSpec::sampled("sync", 1),
            PinSpec::sampled("reset", 1),
            PinSpec::input("cl", 1),
            PinSpec::sampled("cm", 1),
            PinSpec { sampled: true, ..PinSpec::inout("io", 4) },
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

impl BitCode for I4001 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
