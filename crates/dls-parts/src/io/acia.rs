//! Serial interface chips for 6500 / 6800 family processors: the 6850 and
//! 6551 ACIAs (asynchronous communications interface adapters).
//!
//! Both sit on the processor bus and turn bytes into frames on `txd` and
//! back from `rxd`, so wiring `txd` / `rxd` to a `serial` part reaches a
//! terminal window or a telnet client. The bit timing follows the baud
//! rate the chip is set to, as [`super::serial`] does, rather than a 16x
//! clock pin: the 6850's `clock` parameter stands for the clock on its
//! TxC / RxC pins, and the 6551 takes its crystal frequency.
//!
//! Bus cycles: the chip is selected while its chip selects are active; a
//! read drives `d` while the enable clock (`e`, or `phi2`) is high, and a
//! write takes `d` as the clock falls, which is also when a read's side
//! effects (clearing flags) happen. `irq_n` is open drain: it pulls low
//! when an interrupt is pending and is undriven otherwise, so several
//! chips can share a line with a pull-up.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, SEC, Time};

use super::bus::{Bits, BusCycle, Pins, bus_cycle, drive_bit, drive_irq, high};
use super::serial::{Parity, Receiver, RxError, Transmitter, UartConfig};

/// A UART's two halves and the wake-up they asked for.
#[derive(Clone)]
struct Line {
    config: UartConfig,
    rx: Receiver,
    tx: Transmitter,
    /// The wake-up asked for last, so a busy bus does not repeat it.
    asked: Time,
    level: Option<bool>,
}

impl Line {
    fn new(config: UartConfig) -> Line {
        Line { config, rx: Receiver::new(config), tx: Transmitter::new(config), asked: 0, level: None }
    }

    /// Takes a new frame format, dropping any frame in progress.
    fn configure(&mut self, config: UartConfig) {
        if config != self.config {
            *self = Line { asked: self.asked, level: self.level, ..Line::new(config) };
        }
    }

    /// Follows `rxd` and sends what is queued, unless `hold` (no clear to
    /// send) keeps a new frame from starting. `force` overrides the line
    /// level (a break). Returns a received byte, if one finished.
    #[inline(always)]
    fn service(
        &mut self,
        ctx: &mut impl Pins,
        rxd: usize,
        txd: usize,
        hold: bool,
        force: Option<bool>,
    ) -> Option<Result<u8, RxError>> {
        let now = ctx.now();
        let woken = ctx.is_wakeup();
        let (byte, rx_wake) = self.rx.step(ctx.level(rxd), now, woken);
        let (level, tx_wake) = if hold && !self.tx.busy() { (None, None) } else { self.tx.step(now) };
        let level = force.or(level.or(self.level)).unwrap_or(true);
        if self.level != Some(level) {
            self.level = Some(level);
            ctx.put(txd, 1, level as u64, 1);
        }
        // The first of the two: each says again when it is due, whenever
        // this runs.
        let next = rx_wake.into_iter().chain(tx_wake).filter(|&t| t > now).min();
        if let Some(t) = next
            && (self.asked <= now || self.asked > t)
        {
            self.asked = t;
            ctx.wake_after(t - now);
        }
        byte
    }

    /// Asks to run again at once, and then for what is due next.
    fn run_again(&mut self, ctx: &mut impl Pins) {
        self.asked = ctx.now();
        ctx.wake_after(0);
    }
}

fn bus_pins(rs_width: u32) -> Vec<PinSpec> {
    vec![
        PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
        PinSpec::sampled("rs", rs_width),
        PinSpec::sampled("rw", 1),
        PinSpec::output("irq_n", 1),
        PinSpec::output("txd", 1),
        PinSpec::input("rxd", 1),
        PinSpec::output("rts_n", 1),
        PinSpec::sampled("cts_n", 1),
    ]
}

// Pins shared by both chips, after each one's clock and selects.
const D: usize = 0;
const RS: usize = 1;
const RW: usize = 2;
const IRQ: usize = 3;
const TXD: usize = 4;
const RXD: usize = 5;
const RTS: usize = 6;
const CTS: usize = 7;

/// Motorola 6850 ACIA.
///
/// Pins: `e` (enable, the bus clock), `cs0`, `cs1`, `cs2_n` (selected
/// while `cs0` and `cs1` are high and `cs2_n` low; unconnected `cs0` and
/// `cs1` count as high), `rs` (0 = control / status, 1 = data), `rw`
/// (1 = read), `d` (8 bits), `irq_n`, `txd`, `rxd`, `rts_n`, `cts_n` and
/// `dcd_n` (unconnected = active).
///
/// The control register's counter divide (1, 16 or 64) divides `clock` to
/// give the baud rate; writing 3 there is a master reset, which the chip
/// needs after power-on before it sends or receives. Word select picks
/// 7E2, 7O2, 7E1, 7O1, 8N2, 8N1, 8E1 or 8O1. Status: RDRF, TDRE, DCD,
/// CTS, FE, OVRN, PE, IRQ in bits 0 to 7. Reading the data register clears
/// RDRF and the errors; writing it starts a byte when the transmitter is
/// free.
#[derive(Clone)]
pub struct Acia6850 {
    clock: Time,
    line: Line,
    control: u8,
    in_reset: bool,
    rdr: u8,
    rdrf: bool,
    overrun: bool,
    framing: bool,
    parity: bool,
    prev_e: Logic,
    irq: Option<bool>,
    rts: Option<bool>,
}

const E6850: usize = 8;
const CS0: usize = 9;
const CS1: usize = 10;
const CS2: usize = 11;
const DCD: usize = 12;

impl Acia6850 {
    /// A 6850 whose TxC / RxC clock has period `clock`.
    pub fn new(clock: Time) -> Acia6850 {
        Acia6850 {
            clock: clock.max(1),
            line: Line::new(UartConfig::n81(9600)),
            control: 0x03,
            in_reset: true,
            rdr: 0,
            rdrf: false,
            overrun: false,
            framing: false,
            parity: false,
            prev_e: Logic::X,
            irq: None,
            rts: None,
        }
    }

    fn config(&self) -> UartConfig {
        let divide = match self.control & 3 {
            0 => 1,
            1 => 16,
            _ => 64,
        };
        let baud = ((SEC as f64 / self.clock as f64 / divide as f64).round() as u32).max(1);
        let (data_bits, parity, stop_bits) = match (self.control >> 2) & 7 {
            0 => (7, Parity::Even, 2),
            1 => (7, Parity::Odd, 2),
            2 => (7, Parity::Even, 1),
            3 => (7, Parity::Odd, 1),
            4 => (8, Parity::None, 2),
            5 => (8, Parity::None, 1),
            6 => (8, Parity::Even, 1),
            _ => (8, Parity::Odd, 1),
        };
        UartConfig { baud, data_bits, parity, stop_bits }
    }

    fn tdre(&self, cts_high: bool) -> bool {
        !self.in_reset && self.line.tx.queued() == 0 && !cts_high
    }

    #[inline(always)]
    fn status(&self, ctx: &impl Pins) -> u8 {
        let dcd = high(ctx, DCD, false);
        let cts = high(ctx, CTS, false);
        (self.rdrf as u8)
            | (self.tdre(cts) as u8) << 1
            | (dcd as u8) << 2
            | (cts as u8) << 3
            | (self.framing as u8) << 4
            | (self.overrun as u8) << 5
            | (self.parity as u8) << 6
            | (self.irq_active(ctx) as u8) << 7
    }

    #[inline(always)]
    fn irq_active(&self, ctx: &impl Pins) -> bool {
        let rx = self.control & 0x80 != 0 && (self.rdrf || self.overrun || high(ctx, DCD, false));
        let tx = (self.control >> 5) & 3 == 1 && self.tdre(high(ctx, CTS, false));
        !self.in_reset && (rx || tx)
    }

    fn write(&mut self, rs: bool, v: u8) {
        if rs {
            if !self.in_reset {
                self.line.tx.push(v);
            }
            return;
        }
        self.control = v;
        if v & 3 == 3 {
            self.in_reset = true;
            self.line.tx.clear();
            (self.rdrf, self.overrun, self.framing, self.parity) = (false, false, false, false);
        } else {
            self.in_reset = false;
            let config = self.config();
            self.line.configure(config);
        }
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.prev_e = ctx.level(E6850);
        ctx.put(D, 8, 0, 0);
        self.run(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = high(ctx, CS0, true) && high(ctx, CS1, true) && !high(ctx, CS2, false);
        let read = high(ctx, RW, true);
        let rs = high(ctx, RS, false);
        match bus_cycle(ctx, &mut self.prev_e, E6850, selected, read, D) {
            BusCycle::ReadStart => {
                let v = if rs { self.rdr } else { self.status(ctx) };
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                if rs {
                    (self.rdrf, self.overrun, self.framing, self.parity) = (false, false, false, false);
                }
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => self.write(rs, v),
            BusCycle::None => {}
        }
        let transmit = (self.control >> 5) & 3;
        let brk = (!self.in_reset && transmit == 3).then_some(false);
        let hold = self.in_reset || high(ctx, CTS, false);
        if let Some(byte) = self.line.service(ctx, RXD, TXD, hold, brk)
            && !self.in_reset
        {
            if self.rdrf {
                self.overrun = true;
            } else {
                self.rdrf = true;
                self.framing = byte == Err(RxError::Framing);
                self.parity = byte == Err(RxError::Parity);
                self.rdr = byte.unwrap_or(0);
            }
        }
        let irq = self.irq_active(ctx);
        drive_irq(ctx, IRQ, &mut self.irq, irq);
        drive_bit(ctx, RTS, &mut self.rts, transmit == 2);
    }
}

impl Component for Acia6850 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Acia6850");

    fn type_name(&self) -> &'static str {
        "6850"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = bus_pins(1);
        pins.extend([
            PinSpec::input("e", 1),
            PinSpec::sampled("cs0", 1),
            PinSpec::sampled("cs1", 1),
            PinSpec::sampled("cs2_n", 1),
            PinSpec::input("dcd_n", 1),
        ]);
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Acia6850 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}

/// MOS / Rockwell 6551 ACIA, or the WDC W65C51N with its transmitter bug.
///
/// Pins: `phi2` (the bus clock), `cs0` (high) and `cs1_n` (low) select it
/// (unconnected = selected), `rs` (2 bits: 0 = data, 1 = status / reset,
/// 2 = command, 3 = control), `rw` (1 = read), `d` (8 bits), `irq_n`,
/// `txd`, `rxd`, `rts_n`, `cts_n`, `dtr_n`, and `dsr_n`, `dcd_n` (read in
/// the status register; unconnected = active).
///
/// The baud rate comes from the control register and the crystal
/// (1.8432 MHz gives the datasheet's 50 to 19200 baud; setting 0, an
/// external 16x clock, is taken as the crystal / 16). The receiver works
/// while DTR is on (command bit 0); the transmitter while command bits 2
/// and 3 are not both 0. Status: PE, FE, OVRN, RDRF, TDRE, DCD, DSR, IRQ
/// in bits 0 to 7; reading it clears IRQ, and reading the data clears
/// RDRF and the errors. Writing the status register is a programmed
/// reset. On the W65C51N, TDRE always reads 1, the transmitter makes no
/// interrupts, and a byte written while one is going out replaces it, so
/// software must wait a character time between bytes.
#[derive(Clone)]
pub struct Acia6551 {
    xtal: Time,
    w65c51: bool,
    line: Line,
    command: u8,
    control: u8,
    rdr: u8,
    rdrf: bool,
    overrun: bool,
    framing: bool,
    parity: bool,
    /// Status bit 7: an interrupt happened since the last status read.
    irq_flag: bool,
    tdre_was: bool,
    prev_phi2: Logic,
    irq: Option<bool>,
    rts: Option<bool>,
    dtr: Option<bool>,
}

const PHI2: usize = 8;
const CS0_51: usize = 9;
const CS1_51: usize = 10;
const DTR: usize = 11;
const DSR: usize = 12;
const DCD_51: usize = 13;

/// Baud rates of the control register's settings with a 1.8432 MHz
/// crystal (setting 0 is the external clock, taken as the crystal / 16).
const BAUD_6551: [f64; 16] = [
    115200.0, 50.0, 75.0, 109.92, 134.58, 150.0, 300.0, 600.0, 1200.0, 1800.0, 2400.0, 3600.0, 4800.0,
    7200.0, 9600.0, 19200.0,
];

impl Acia6551 {
    /// A 6551 (or W65C51N) with a crystal of period `xtal`.
    pub fn new(xtal: Time, w65c51: bool) -> Acia6551 {
        let mut chip = Acia6551 {
            xtal: xtal.max(1),
            w65c51,
            line: Line::new(UartConfig::n81(9600)),
            command: 0,
            control: 0,
            rdr: 0,
            rdrf: false,
            overrun: false,
            framing: false,
            parity: false,
            irq_flag: false,
            tdre_was: true,
            prev_phi2: Logic::X,
            irq: None,
            rts: None,
            dtr: None,
        };
        chip.line = Line::new(chip.config());
        chip
    }

    fn config(&self) -> UartConfig {
        let scale = SEC as f64 / self.xtal as f64 / 1_843_200.0;
        let baud = ((BAUD_6551[(self.control & 15) as usize] * scale).round() as u32).max(1);
        let data_bits = 8 - ((self.control >> 5) & 3);
        let parity = match self.command >> 5 {
            p if p & 1 == 0 => Parity::None,
            1 => Parity::Odd,
            3 => Parity::Even,
            5 => Parity::Mark,
            _ => Parity::Space,
        };
        // Two stop bits, except one for 8 bits with parity.
        let two = self.control & 0x80 != 0 && !(data_bits == 8 && parity != Parity::None);
        UartConfig { baud, data_bits, parity, stop_bits: 1 + two as u8 }
    }

    fn transmitter_on(&self) -> bool {
        (self.command >> 2) & 3 != 0
    }

    fn tdre(&self) -> bool {
        self.w65c51 || self.line.tx.queued() == 0
    }

    #[inline(always)]
    fn status(&self, ctx: &impl Pins) -> u8 {
        (self.parity as u8)
            | (self.framing as u8) << 1
            | (self.overrun as u8) << 2
            | (self.rdrf as u8) << 3
            | (self.tdre() as u8) << 4
            | (high(ctx, DCD_51, false) as u8) << 5
            | (high(ctx, DSR, false) as u8) << 6
            | (self.irq_flag as u8) << 7
    }

    fn reconfigure(&mut self) {
        let config = self.config();
        self.line.configure(config);
    }

    fn write(&mut self, rs: u8, v: u8) {
        match rs {
            0 => {
                if self.w65c51 {
                    // The bug: the byte goes straight to the shifter.
                    self.line.tx.clear();
                }
                self.line.tx.push(v);
            }
            1 => {
                // Programmed reset.
                self.command &= 0xe0;
                self.overrun = false;
                self.reconfigure();
            }
            2 => {
                self.command = v;
                self.reconfigure();
            }
            _ => {
                self.control = v;
                self.reconfigure();
            }
        }
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.prev_phi2 = ctx.level(PHI2);
        ctx.put(D, 8, 0, 0);
        self.run(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = high(ctx, CS0_51, true) && !high(ctx, CS1_51, false);
        let read = high(ctx, RW, true);
        let rs = ctx.number(RS).unwrap_or(0) as u8;
        match bus_cycle(ctx, &mut self.prev_phi2, PHI2, selected, read, D) {
            BusCycle::ReadStart => {
                let v = match rs {
                    0 => self.rdr,
                    1 => self.status(ctx),
                    2 => self.command,
                    _ => self.control,
                };
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                match rs {
                    0 => (self.rdrf, self.overrun, self.framing, self.parity) = (false, false, false, false),
                    1 => self.irq_flag = false,
                    _ => {}
                }
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => self.write(rs, v),
            BusCycle::None => {}
        }
        let echo = self.command & 0x10 != 0 && (self.command >> 2) & 3 == 0;
        let hold = !(self.transmitter_on() || echo) || high(ctx, CTS, false);
        let brk = ((self.command >> 2) & 3 == 3 && !self.line.tx.busy()).then_some(false);
        let receiving = self.command & 1 != 0;
        if let Some(byte) = self.line.service(ctx, RXD, TXD, hold, brk)
            && receiving
        {
            if self.rdrf {
                self.overrun = true;
            } else {
                self.rdrf = true;
                self.framing = byte == Err(RxError::Framing);
                self.parity = byte == Err(RxError::Parity);
                self.rdr = byte.unwrap_or(0);
                if self.command & 2 == 0 {
                    self.irq_flag = true;
                }
                // Echo mode sends what arrives straight back.
                if echo && let Ok(b) = byte {
                    self.line.tx.push(b);
                    self.line.run_again(ctx);
                }
            }
        }
        let tdre = self.tdre();
        if !self.w65c51 && tdre && !self.tdre_was && (self.command >> 2) & 3 == 1 {
            self.irq_flag = true;
        }
        self.tdre_was = tdre;
        let irq = self.irq_flag;
        drive_irq(ctx, IRQ, &mut self.irq, irq);
        drive_bit(ctx, RTS, &mut self.rts, (self.command >> 2) & 3 == 0);
        drive_bit(ctx, DTR, &mut self.dtr, self.command & 1 == 0);
    }
}

impl Component for Acia6551 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Acia6551");

    fn type_name(&self) -> &'static str {
        if self.w65c51 { "w65c51" } else { "6551" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = bus_pins(2);
        pins.extend([
            PinSpec::input("phi2", 1),
            PinSpec::sampled("cs0", 1),
            PinSpec::sampled("cs1_n", 1),
            PinSpec::output("dtr_n", 1),
            PinSpec::sampled("dsr_n", 1),
            PinSpec::sampled("dcd_n", 1),
        ]);
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Acia6551 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use crate::io::SerialPort;
    use dls_core::{BitIo, Circuit, MS, NullObserver, PartId, Simulator, US, Value};

    /// An ACIA on a bus driven by inputs, its serial lines looped to a
    /// host serial port at 9600 8N1.
    struct Rig {
        sim: Simulator,
        clk: PartId,
        d: PartId,
        rs: PartId,
        rw: PartId,
    }

    impl Rig {
        fn new(chip: Box<dyn Component>, clk: &str, rs_width: u32) -> Rig {
            let mut c = Circuit::new("rig");
            let n = |c: &mut Circuit, name: &str, w| c.add_net(name, w).unwrap();
            let (e, d, rs, rw) =
                (n(&mut c, "e", 1), n(&mut c, "d", 8), n(&mut c, "rs", rs_width), n(&mut c, "rw", 1));
            let (irq, txd, rxd) = (n(&mut c, "irq_n", 1), n(&mut c, "txd", 1), n(&mut c, "rxd", 1));
            c.add_part("clk", Box::new(Input::new(Value::from_u64(1, 0))), &[("out", e)]).unwrap();
            c.add_part("d", Box::new(Input::new(Value::z(8))), &[("out", d)]).unwrap();
            c.add_part("rs", Box::new(Input::new(Value::from_u64(rs_width, 0))), &[("out", rs)]).unwrap();
            c.add_part("rw", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", rw)]).unwrap();
            c.add_part("pull", Box::new(crate::Pull::up(1)), &[("out", irq)]).unwrap();
            let pins =
                [(clk, e), ("d", d), ("rs", rs), ("rw", rw), ("irq_n", irq), ("txd", txd), ("rxd", rxd)];
            c.add_part("acia", chip, &pins).unwrap();
            let host = SerialPort::new(UartConfig::n81(9600));
            c.add_part("host", Box::new(host), &[("rx", txd), ("tx", rxd)]).unwrap();
            let sim = Simulator::new(c);
            let part = |name| sim.part(name).unwrap();
            let (clk, d, rs, rw) = (part("clk"), part("d"), part("rs"), part("rw"));
            let mut rig = Rig { sim, clk, d, rs, rw };
            rig.run(US);
            rig
        }

        fn run(&mut self, time: Time) {
            let end = self.sim.now() + time;
            self.sim.run_until(end, &mut NullObserver).unwrap();
        }

        fn set(&mut self, part: PartId, v: Value) {
            self.sim.set_input(part, v).unwrap();
        }

        fn cycle(&mut self, rs: u64, write: Option<u8>) -> u8 {
            let w = self.sim.input_width(self.rs).unwrap();
            self.set(self.rs, Value::from_u64(w, rs));
            self.set(self.rw, Value::from_u64(1, write.is_none() as u64));
            self.set(self.d, write.map_or(Value::z(8), |v| Value::from_u64(8, v as u64)));
            self.run(200 * NS);
            self.set(self.clk, Value::from_u64(1, 1));
            self.run(400 * NS);
            let v = self.net("d").to_u64().unwrap_or(0xff) as u8;
            self.set(self.clk, Value::from_u64(1, 0));
            self.run(400 * NS);
            self.set(self.d, Value::z(8));
            self.set(self.rw, Value::from_u64(1, 1));
            self.run(100 * NS);
            v
        }

        fn write(&mut self, rs: u64, v: u8) {
            self.cycle(rs, Some(v));
        }

        fn read(&mut self, rs: u64) -> u8 {
            self.cycle(rs, None)
        }

        fn net(&self, name: &str) -> Value {
            self.sim.value(self.sim.net(name).unwrap()).clone()
        }

        fn host(&mut self) -> &mut SerialPort {
            let id = self.sim.part("host").unwrap();
            self.sim.component_mut(id).and_then(|c| c.downcast_mut::<SerialPort>()).unwrap()
        }

        fn host_sends(&mut self, bytes: &[u8]) {
            self.host().send(bytes);
            let id = self.sim.part("host").unwrap();
            self.sim.wake(id);
        }

        fn irq(&self) -> bool {
            self.net("irq_n").get(0) == Logic::Zero
        }
    }

    /// 153.6 kHz / 16 = 9600 baud.
    fn acia6850() -> Rig {
        Rig::new(Box::new(Acia6850::new(SEC / 153_600)), "e", 1)
    }

    #[test]
    fn the_6850_sends_and_receives_after_a_master_reset() {
        let mut rig = acia6850();
        rig.write(0, 0x03);
        rig.write(0, 0x15); // /16, 8N1, RTS low, no interrupts
        assert_eq!(rig.read(0) & 0x03, 0x02, "TDRE, no RDRF");
        rig.write(1, b'A');
        rig.write(1, b'B');
        assert_eq!(rig.read(0) & 0x02, 0, "a byte waits behind the one going out");
        rig.run(3 * MS);
        assert_eq!(rig.host().take_received(), b"AB");
        assert_eq!(rig.read(0) & 0x02, 0x02);

        rig.host_sends(b"Z");
        rig.run(2 * MS);
        assert_eq!(rig.read(0) & 0x01, 0x01, "RDRF");
        assert_eq!(rig.read(1), b'Z');
        assert_eq!(rig.read(0) & 0x01, 0);
    }

    #[test]
    fn the_6850_interrupts_on_receipt_and_flags_an_overrun() {
        let mut rig = acia6850();
        rig.write(0, 0x03);
        rig.write(0, 0x95); // receive interrupts on
        assert!(!rig.irq());
        rig.host_sends(b"12");
        rig.run(3 * MS);
        assert!(rig.irq());
        assert_eq!(rig.read(0) & 0xa1, 0xa1, "IRQ, OVRN and RDRF");
        assert_eq!(rig.read(1), b'1', "the second byte was lost");
        assert!(!rig.irq());
        // Transmit interrupts: on while TDRE.
        rig.write(0, 0x35);
        assert!(rig.irq());
    }

    fn acia6551(w65c51: bool) -> Rig {
        Rig::new(Box::new(Acia6551::new(SEC / 1_843_200, w65c51)), "phi2", 2)
    }

    #[test]
    fn the_6551_sends_and_receives_at_its_programmed_rate() {
        let mut rig = acia6551(false);
        rig.write(3, 0x1e); // 9600, 8 bits, 1 stop bit, internal clock
        rig.write(2, 0x09); // no parity, transmitter on, receive interrupts, DTR on
        assert_eq!(rig.read(1) & 0x10, 0x10, "TDRE");
        rig.write(0, b'H');
        rig.write(0, b'i');
        rig.run(3 * MS);
        assert_eq!(rig.host().take_received(), b"Hi");

        rig.host_sends(b"!");
        rig.run(2 * MS);
        assert!(rig.irq());
        assert_eq!(rig.read(1) & 0x88, 0x88, "IRQ and RDRF");
        assert!(!rig.irq(), "reading the status clears IRQ");
        assert_eq!(rig.read(0), b'!');
        assert_eq!(rig.read(1) & 0x08, 0);
        assert_eq!((rig.read(2), rig.read(3)), (0x09, 0x1e));
    }

    /// A compiled program keeps only the earliest wake-up of an evaluation.
    /// A byte that arrives as another starts to go out needs two; both
    /// must still be whole.
    #[test]
    fn a_6551_keeps_time_with_one_wake_up_for_each_evaluation() {
        let mut chip = Acia6551::new(SEC / 1_843_200, true);
        (chip.command, chip.control) = (0x0b, 0x1e); // 9600 baud, transmitter on, DTR on
        chip.reconfigure();
        let bit = SEC / 9600;
        let frame = |byte: u8, i: u64| (u64::from(byte) << 1 | 1 << 9) >> i & 1;
        let (out, into) = (b'A', b'T');

        let pins = chip.pins().len();
        let mut values = vec![0; pins];
        let floating = vec![0; pins];
        values[RXD] = 1;
        let mut drives = vec![(0, 0); pins];
        chip.init_code(&mut BitIo::new(0, false, &values, &floating, &mut drives));

        // Bit `i` of both frames starts at `MS + i * bit`. The chip runs when
        // its input changes and when it asked to.
        chip.line.tx.push(out);
        let mut wakes: Vec<Time> = Vec::new();
        for half in 0..20 {
            let (i, end) = (half / 2, MS + (half + 1) * bit / 2);
            if half % 2 == 0 && values[RXD] != frame(into, i) {
                values[RXD] = frame(into, i);
                wakes.push(MS + i * bit);
            }
            while let Some(now) = wakes.iter().copied().min().filter(|&t| t < end) {
                wakes.retain(|&t| t > now);
                let mut io = BitIo::new(now, true, &values, &floating, &mut drives);
                chip.eval_code(&mut io);
                wakes.extend(io.wake_at());
            }
            if half % 2 == 0 {
                assert_eq!(drives[TXD].0 & 1, frame(out, i), "bit {i} sent");
            }
        }
        assert!(chip.rdrf);
        assert_eq!(chip.rdr, into);
    }

    #[test]
    fn the_6551_echoes_and_ignores_data_without_dtr() {
        let mut rig = acia6551(false);
        rig.write(3, 0x1e);
        rig.write(2, 0x13); // echo, transmitter off, no receive interrupts, DTR on
        rig.host_sends(b"e");
        rig.run(3 * MS);
        assert_eq!(rig.host().take_received(), b"e");
        assert_eq!(rig.read(0), b'e');
        rig.write(1, 0); // programmed reset: DTR off
        rig.host_sends(b"x");
        rig.run(2 * MS);
        assert_eq!(rig.read(1) & 0x08, 0, "the receiver is off");
    }

    #[test]
    fn the_w65c51_always_shows_tdre_and_a_quick_second_byte_replaces_the_first() {
        let mut rig = acia6551(true);
        rig.write(3, 0x1e);
        rig.write(2, 0x0b);
        rig.write(0, b'1');
        assert_eq!(rig.read(1) & 0x10, 0x10);
        rig.write(0, b'2');
        rig.run(3 * MS);
        assert_eq!(rig.host().take_received(), b"2");
    }

    /// The two-state code drives what the simulation code does through
    /// random bus cycles, with `txd` looped back into `rxd` so that whole
    /// frames go out and come back: with every input driven, then with the
    /// ones that may be left unconnected floating.
    #[test]
    fn the_6850s_two_state_code_matches_the_simulation() {
        for float in [false, true] {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let clock = SEC / 153_600;
            let (mut four, mut two) = (Acia6850::new(clock), Acia6850::new(clock));
            let (mut reads, mut interrupts, mut frames) = (0, 0, 0);
            let compared = crate::bench::check_two_state(
                &mut four,
                &mut two,
                40_000,
                US,
                |step, values, floating, out| {
                    values[E6850] = (step & 1) as u64;
                    reads += (out[D].1 != 0) as u32;
                    interrupts += (out[IRQ] == (0, 1)) as u32;
                    // The transmitter's own line back into the receiver,
                    // counting the start bits that cross it.
                    let line = if out[TXD].1 & 1 != 0 { out[TXD].0 & 1 } else { 1 };
                    frames += (values[RXD] == 1 && line == 0) as u32;
                    values[RXD] = line;
                    if step & 1 == 0 {
                        return;
                    }
                    (values[CS0], values[CS1], values[CS2]) = (1, 1, 0);
                    values[DCD] = (random() % 32 == 0) as u64;
                    values[CTS] = (random() % 32 == 0) as u64;
                    // A master reset, then 9600 baud and 8N1; after that
                    // reads and writes of the data register, and writes of
                    // the control register that keep the frame format.
                    let (rs, rw, d) = match step {
                        1 => (0, 0, 0x03),
                        3 => (0, 0, 0x95),
                        _ => {
                            let rs = (random() % 4 != 0) as u64;
                            let d = if rs == 0 { 0x95 | (random() & 0x60) } else { random() & 0xff };
                            (rs, random() & 1, d)
                        }
                    };
                    (values[RS], values[RW], values[D], floating[D]) = (rs, rw, d, 0);
                    if float {
                        for pin in [CS0, CS1, CS2, DCD, CTS] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 400_000, "{compared} known bits compared");
            assert!(reads > 2000, "{reads} reads");
            assert!(interrupts > 100, "{interrupts} interrupts");
            assert!(frames > 20, "{frames} frames on the line");
        }
    }

    /// As the 6850's, with the command and control registers written to
    /// keep the transmitter and receiver on.
    #[test]
    fn the_6551s_two_state_code_matches_the_simulation() {
        for (w65c51, float) in [(false, false), (true, false), (false, true)] {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let xtal = SEC / 1_843_200;
            let (mut four, mut two) = (Acia6551::new(xtal, w65c51), Acia6551::new(xtal, w65c51));
            let (mut reads, mut interrupts, mut frames) = (0, 0, 0);
            let compared = crate::bench::check_two_state(
                &mut four,
                &mut two,
                40_000,
                US,
                |step, values, floating, out| {
                    values[PHI2] = (step & 1) as u64;
                    reads += (out[D].1 != 0) as u32;
                    interrupts += (out[IRQ] == (0, 1)) as u32;
                    let line = if out[TXD].1 & 1 != 0 { out[TXD].0 & 1 } else { 1 };
                    frames += (values[RXD] == 1 && line == 0) as u32;
                    values[RXD] = line;
                    if step & 1 == 0 {
                        return;
                    }
                    (values[CS0_51], values[CS1_51]) = (1, 0);
                    values[DCD_51] = (random() % 32 == 0) as u64;
                    values[DSR] = (random() % 32 == 0) as u64;
                    values[CTS] = (random() % 32 == 0) as u64;
                    // 19200 baud and 8N1, then the receiver and the
                    // transmitter on, and after that reads and writes of
                    // any register: a write of the command or the control
                    // register puts those same settings back.
                    let (rs, rw, d) = match step {
                        1 => (3, 0, 0x1f),
                        3 => (2, 0, 0x05),
                        _ => {
                            let rs = random() & 3;
                            let d = match rs {
                                2 => 0x05,
                                3 => 0x1f,
                                _ => random() & 0xff,
                            };
                            (rs, random() & 1, d)
                        }
                    };
                    (values[RS], values[RW], values[D], floating[D]) = (rs, rw, d, 0);
                    if float {
                        for pin in [CS0_51, CS1_51, DCD_51, DSR, CTS] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 400_000, "{compared} known bits compared");
            assert!(reads > 2000, "{reads} reads");
            assert!(interrupts > 100, "{interrupts} interrupts");
            assert!(frames > 20, "{frames} frames on the line");
        }
    }
}
