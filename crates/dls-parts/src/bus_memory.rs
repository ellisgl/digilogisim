//! RAM and ROM with the bus interface of memory chips such as the 6116,
//! 62256, 2716 and 28C256.
//!
//! Each has an address `a`, a data bus `d` that it drives while it is read
//! and lets go of otherwise, and active-low controls: chip enable `ce_n`,
//! output enable `oe_n`, and for a RAM or a writable ROM (an EEPROM) write
//! enable `we_n`. The memory is read while `ce_n` and `oe_n` are low and
//! `we_n` is high, and written while `ce_n` and `we_n` are low, whatever
//! `oe_n` is. A control left unconnected reads high, so it is not active.
//! While a control is unknown, a read gives unknown data and nothing is
//! written.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, PinBits, PinSpec, Time, US, Value};

use crate::GATE_DELAY;
use crate::memory::{Cells, check};

const A: usize = 0;
const D: usize = 1;
const CE: usize = 2;
const OE: usize = 3;
const WE: usize = 4;

/// What the pins ask of the memory: `read` and `write` are `One`, `Zero`
/// or `X` (perhaps).
struct Bus {
    read: Logic,
    write: Logic,
    addr: Option<usize>,
    data: Option<u64>,
}

/// True if the controls surely ask for neither a read nor a write.
#[inline]
fn idle(ctx: &EvalContext<'_>, has_we: bool) -> bool {
    let high = |pin| matches!(level(ctx, pin), Logic::One | Logic::Z);
    high(CE) || (high(OE) && (!has_we || high(WE)))
}

/// What a read gives.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Read {
    /// The memory is not read, and lets go of `d`.
    Off,
    /// An unknown word, or one at an unknown address, or perhaps no read.
    Unknown,
    Word(u64),
}

impl Read {
    fn value(self, width: u32) -> Value {
        match self {
            Read::Off => Value::z(width),
            Read::Unknown => Value::x(width),
            Read::Word(v) => Value::from_u64(width, v),
        }
    }
}

/// The level on the 1-bit pin `pin`.
#[inline(always)]
fn level(ctx: &EvalContext<'_>, pin: usize) -> Logic {
    ctx.input(pin).get(0)
}

/// An active-low control: `One` while it is low.
fn active(level: Logic) -> Logic {
    match level {
        Logic::Zero => Logic::One,
        Logic::One | Logic::Z => Logic::Zero,
        Logic::X => Logic::X,
    }
}

fn both(a: Logic, b: Logic) -> Logic {
    match (a, b) {
        (Logic::Zero, _) | (_, Logic::Zero) => Logic::Zero,
        (Logic::One, Logic::One) => Logic::One,
        _ => Logic::X,
    }
}

fn not(a: Logic) -> Logic {
    match a {
        Logic::Zero => Logic::One,
        Logic::One => Logic::Zero,
        _ => Logic::X,
    }
}

impl Bus {
    /// From the control levels; a memory with no `we_n` passes `One`.
    fn new(ce: Logic, oe: Logic, we: Logic, addr: Option<usize>, data: Option<u64>) -> Bus {
        let (ce, oe, we) = (active(ce), active(oe), active(we));
        Bus { read: both(both(ce, oe), not(we)), write: both(ce, we), addr, data }
    }

    #[inline]
    fn of(ctx: &EvalContext<'_>, has_we: bool) -> Bus {
        let addr = ctx.input(A).to_u64().map(|a| a as usize);
        let we = if has_we { level(ctx, WE) } else { Logic::One };
        Bus::new(level(ctx, CE), level(ctx, OE), we, addr, ctx.input(D).to_u64())
    }

    /// Two-state: an unconnected control reads high.
    #[inline(always)]
    fn of_bits(io: &impl PinBits, has_we: bool) -> Bus {
        let low = |pin| low(io, pin);
        let (ce, we) = (low(CE), has_we && low(WE));
        Bus {
            read: Logic::from(ce && !we && low(OE)),
            write: Logic::from(ce && we),
            addr: Some(io.input(A) as usize),
            data: Some(io.input(D)),
        }
    }
}

/// Whether control `pin` is low, two-state.
#[inline(always)]
fn low(io: &impl PinBits, pin: usize) -> bool {
    (io.input(pin) | io.floating(pin)) & 1 == 0
}

/// The pins that do not matter at times (see [`care`]).
const IGNORED: u64 = 1 << A | 1 << D | 1 << OE | 1 << WE;

/// The pins that matter to a memory that is at rest but for what `bus` asks
/// of it now: not selected, it waits for `ce_n` alone.
#[inline(always)]
fn care(io: &impl PinBits, bus: &Bus) -> u64 {
    let controls = 1 << CE | 1 << OE | 1 << WE;
    match () {
        _ if bus.write == Logic::One => !0,
        _ if bus.read == Logic::One => controls | 1 << A,
        _ if low(io, CE) => controls,
        _ => 1 << CE,
    }
}

#[inline]
fn read(cells: &Cells, bus: &Bus) -> Read {
    match (bus.read, bus.addr) {
        (Logic::One, Some(a)) => cells.known(a).map_or(Read::Unknown, Read::Word),
        (Logic::Zero | Logic::Z, _) => Read::Off,
        _ => Read::Unknown,
    }
}

/// Puts what a read gives on `d`, two-state: an unknown word is 0.
#[inline(always)]
fn read_bits(cells: &Cells, bus: &Bus, io: &mut impl PinBits) {
    match (bus.read, bus.addr) {
        (Logic::One, Some(a)) => io.drive(D, cells.word(a)),
        _ => io.drive_enabled(D, 0, 0),
    }
}

fn pins(addr_width: u32, data_width: u32, writable: bool) -> Vec<PinSpec> {
    let mut pins = vec![
        PinSpec::input("a", addr_width),
        if writable { PinSpec::inout("d", data_width) } else { PinSpec::output("d", data_width) },
        PinSpec::input("ce_n", 1),
        PinSpec::input("oe_n", 1),
    ];
    if writable {
        pins.push(PinSpec::input("we_n", 1));
    }
    pins
}

/// Static RAM with a bus interface. It is written for as long as `ce_n`
/// and `we_n` are both low, so a word holds what `d` carries when the
/// write ends. Contents start unknown, except for words given in an image.
#[derive(Clone)]
pub struct BusRam {
    addr_width: u32,
    cells: Cells,
    delay: Delay,
    /// It was [`idle`] when it was last evaluated, so it has let go of `d`.
    off: bool,
}

impl BusRam {
    pub fn new(addr_width: u32, data_width: u32, image: &[u64]) -> Result<BusRam, String> {
        check(addr_width, data_width)?;
        let mut cells = Cells::new(addr_width, data_width, true);
        cells.load(image)?;
        Ok(BusRam { addr_width, cells, delay: Delay::uniform(10 * GATE_DELAY), off: false })
    }

    /// The RAM, with reads taking `time`.
    pub fn with_access(self, time: Time) -> BusRam {
        BusRam { delay: Delay::uniform(time), ..self }
    }

    /// The word at `addr`, two-state: an unknown word reads 0.
    pub fn word(&self, addr: usize) -> u64 {
        self.cells.word(addr)
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.cells
    }

    pub(crate) fn cells_mut(&mut self) -> &mut Cells {
        &mut self.cells
    }

    /// Makes the write that `bus` asks for, if it does.
    #[inline]
    fn write(&mut self, bus: &Bus) {
        // Only a write the controls surely ask for counts: while the
        // circuit starts, before its gates settle, they are unknown.
        if bus.write == Logic::One {
            match bus.addr {
                Some(a) => self.cells.set(a, bus.data),
                // A write to an unknown address may have changed any word.
                None => self.cells = Cells::new(self.addr_width, self.cells.data_width, true),
            }
        }
    }
}

impl Component for BusRam {
    dls_core::snapshot_by_clone!();
    bit_code!("BusRam");

    fn type_name(&self) -> &'static str {
        "ram"
    }

    fn pins(&self) -> Vec<PinSpec> {
        pins(self.addr_width, self.cells.data_width, true)
    }

    fn default_delay(&self) -> Delay {
        self.delay
    }

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        // It drives d only while it is read, and takes d in only while it
        // is written, so d -> d is not a loop.
        true
    }

    fn may_ignore(&self) -> u64 {
        IGNORED
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let off = idle(ctx, true);
        if std::mem::replace(&mut self.off, off) && off {
            return; // Whatever `a` and `d` do.
        }
        let bus = Bus::of(ctx, true);
        self.write(&bus);
        ctx.drive(D, read(&self.cells, &bus).value(self.cells.data_width));
    }
}

impl BitCode for BusRam {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let bus = Bus::of_bits(io, true);
        self.write(&bus);
        read_bits(&self.cells, &bus, io);
        io.care(care(io, &bus));
    }
}

/// How long a writable [`BusRom`] waits for the next word of a page before
/// it starts writing them.
pub const BYTE_LOAD: Time = 150 * US;

/// What a writable ROM is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Idle,
    /// Taking words into its page buffer until `until`.
    Loading {
        until: Time,
    },
    /// Writing the page buffer, until `until`.
    Writing {
        until: Time,
    },
}

/// ROM with a bus interface; with a write time, an EEPROM. Words past the
/// end of the image read as 0.
///
/// An EEPROM has `we_n`. A write takes the address when `ce_n` and `we_n`
/// are both low and the data when the write ends. Words written within
/// [`BYTE_LOAD`] of each other are taken as one page, then written
/// together over the write time. Until then, writes are ignored, and a
/// read gives the last word written with its top bit inverted and the bit
/// below it toggling from one read to the next (data polling). With a
/// write time of 0, each word is written at once.
#[derive(Clone)]
pub struct BusRom {
    addr_width: u32,
    cells: Cells,
    delay: Delay,
    /// `None` for a ROM that cannot be written.
    write_time: Option<Time>,
    /// It goes by `we_n`: an EEPROM that is not write-protected (see
    /// [`BusRom::set_write_protected`]). One flag, as every access looks
    /// at it.
    writes: bool,
    phase: Phase,
    /// Words waiting to be written, by address.
    page: Vec<(usize, u64)>,
    /// The write under way: its address, and what `d` carries.
    pulse: Option<(usize, Option<u64>)>,
    /// The last word written, for data polling.
    last: u64,
    /// Data polling's toggle bit; starts over with the first word of a page.
    toggle: bool,
    /// It was read when it was last computed with something to write.
    reading: bool,
    /// It was [`idle`] when it was last evaluated, and not busy, so it has
    /// let go of `d`.
    off: bool,
}

impl BusRom {
    /// A ROM that cannot be written, or with `write_time` an EEPROM.
    pub fn new(
        addr_width: u32,
        data_width: u32,
        image: &[u64],
        write_time: Option<Time>,
    ) -> Result<BusRom, String> {
        check(addr_width, data_width)?;
        let mut cells = Cells::new(addr_width, data_width, false);
        cells.load(image)?;
        Ok(BusRom {
            addr_width,
            cells,
            delay: Delay::uniform(10 * GATE_DELAY),
            write_time,
            writes: write_time.is_some(),
            phase: Phase::Idle,
            page: Vec::new(),
            pulse: None,
            last: 0,
            toggle: false,
            reading: false,
            off: false,
        })
    }

    /// The ROM, with reads taking `time`.
    pub fn with_access(self, time: Time) -> BusRom {
        BusRom { delay: Delay::uniform(time), ..self }
    }

    /// The word at `addr`.
    pub fn word(&self, addr: usize) -> u64 {
        self.cells.word(addr)
    }

    /// True while an EEPROM is taking or writing words.
    pub fn busy(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// True for an EEPROM.
    pub fn is_writable(&self) -> bool {
        self.write_time.is_some()
    }

    pub fn write_protected(&self) -> bool {
        self.is_writable() && !self.writes
    }

    /// Write-protects an EEPROM, or lets it be written again: protected,
    /// it takes `we_n` as high whatever is on it, as with a switch in that
    /// line. Words it has taken in by then are still written.
    pub fn set_write_protected(&mut self, protected: bool) {
        self.writes = self.is_writable() && !protected;
        if protected {
            self.pulse = None;
        }
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.cells
    }

    pub(crate) fn cells_mut(&mut self) -> &mut Cells {
        &mut self.cells
    }

    fn commit(&mut self) {
        for (a, v) in self.page.drain(..) {
            self.cells.set(a, Some(v));
        }
        self.phase = Phase::Idle;
    }

    /// Moves on to the phase `now` is in; returns how long until the next
    /// change.
    fn advance(&mut self, now: Time, write_time: Time) -> Option<Time> {
        loop {
            match self.phase {
                Phase::Loading { until } if now >= until => {
                    self.phase = Phase::Writing { until: until + write_time }
                }
                Phase::Writing { until } if now >= until => self.commit(),
                Phase::Loading { until } | Phase::Writing { until } => return Some(until - now),
                Phase::Idle => return None,
            }
        }
    }

    /// The write time, if it matters now: for an EEPROM that `bus` writes to
    /// or that still has something to write. At rest it only reads, as a
    /// ROM does.
    #[inline(always)]
    fn write_time_now(&self, bus: &Bus) -> Option<Time> {
        let time = self.write_time?;
        let rests = bus.write != Logic::One && self.pulse.is_none() && !self.busy();
        (!rests).then_some(time)
    }

    /// Takes in the pins at `now`: what to put on `d`, and when to be
    /// woken.
    #[inline]
    fn step(&mut self, now: Time, bus: &Bus) -> (Read, Option<Time>) {
        match self.write_time_now(bus) {
            Some(write_time) => self.step_eeprom(now, bus, write_time),
            None => (read(&self.cells, bus), None),
        }
    }

    fn step_eeprom(&mut self, now: Time, bus: &Bus, write_time: Time) -> (Read, Option<Time>) {
        let mut wake = self.advance(now, write_time);
        let writing = matches!(self.phase, Phase::Writing { .. });
        if bus.write == Logic::One && !writing {
            match &mut self.pulse {
                Some((_, data)) => *data = bus.data,
                None => self.pulse = bus.addr.map(|a| (a, bus.data)),
            }
        } else if bus.write != Logic::One
            && let Some((a, data)) = self.pulse.take()
            && let Some(v) = data
            // Compiled, a circuit settles at time 0, and may seem to write
            // on the way. In the simulator, such data is still unknown.
            && now > 0
        {
            if !self.busy() {
                self.toggle = false;
            }
            self.page.retain(|&(b, _)| b != a);
            self.page.push((a, v));
            self.last = v;
            if write_time == 0 {
                self.commit();
            } else {
                self.phase = Phase::Loading { until: now + BYTE_LOAD };
                wake = Some(BYTE_LOAD);
            }
        }
        let reading = bus.read == Logic::One;
        if reading && !self.reading {
            self.toggle = !self.toggle;
        }
        self.reading = reading;
        let out = if reading && self.busy() { Read::Word(self.polled()) } else { read(&self.cells, bus) };
        (out, wake)
    }

    /// What a read gives while the EEPROM is busy.
    fn polled(&self) -> u64 {
        let width = self.cells.data_width;
        let top = 1u64 << (width - 1);
        let mut v = (self.last & !top) | (!self.last & top);
        if width >= 2 {
            let below = top >> 1;
            v = (v & !below) | if self.toggle { below } else { 0 };
        }
        v
    }
}

impl Component for BusRom {
    dls_core::snapshot_by_clone!();
    bit_code!("BusRom");

    fn type_name(&self) -> &'static str {
        "rom"
    }

    fn pins(&self) -> Vec<PinSpec> {
        pins(self.addr_width, self.cells.data_width, self.write_time.is_some())
    }

    fn default_delay(&self) -> Delay {
        self.delay
    }

    fn is_timeless(&self) -> bool {
        self.write_time.is_none()
    }

    fn is_sequential(&self) -> bool {
        self.write_time.is_some()
    }

    fn may_ignore(&self) -> u64 {
        IGNORED
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let has_we = self.writes;
        let off = idle(ctx, has_we) && self.phase == Phase::Idle;
        if std::mem::replace(&mut self.off, off) && off {
            return; // Whatever `a` and `d` do.
        }
        let (out, wake) = self.step(ctx.now(), &Bus::of(ctx, has_we));
        ctx.drive(D, out.value(self.cells.data_width));
        if let Some(t) = wake {
            ctx.wake_after(t);
        }
    }
}

impl BitCode for BusRom {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let bus = Bus::of_bits(io, self.writes);
        let Some(write_time) = self.write_time_now(&bus) else {
            read_bits(&self.cells, &bus, io);
            return io.care(care(io, &bus));
        };
        let (out, wake) = self.step_eeprom(io.now(), &bus, write_time);
        match out {
            Read::Off => io.drive_enabled(D, 0, 0),
            Read::Unknown => io.drive(D, 0),
            Read::Word(v) => io.drive(D, v),
        }
        if let Some(t) = wake {
            io.wake_after(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use dls_core::{BitIo, Circuit, MS, NullObserver, Simulator};

    /// A memory on a bus driven by inputs; `d` is undriven unless set.
    struct Rig {
        sim: Simulator,
    }

    impl Rig {
        fn new(part: impl Component + 'static) -> Rig {
            let mut c = Circuit::new("rig");
            let mut conns = Vec::new();
            for spec in part.pins() {
                let start = match spec.name.as_ref() {
                    "a" => Some(0),
                    "d" => None,
                    _ => Some(1),
                };
                let net = c.add_net(spec.name.as_ref(), spec.width).unwrap();
                let v = start.map_or(Value::z(spec.width), |s| Value::from_u64(spec.width, s));
                if spec.is_input() {
                    c.add_part(format!("{}_in", spec.name), Box::new(Input::new(v)), &[("out", net)])
                        .unwrap();
                }
                conns.push((spec.name.to_string(), net));
            }
            let conns: Vec<(&str, _)> = conns.iter().map(|(n, id)| (n.as_str(), *id)).collect();
            c.add_part("mem", Box::new(part), &conns).unwrap();
            let mut rig = Rig { sim: Simulator::new(c) };
            rig.run(US);
            rig
        }

        fn set(&mut self, name: &str, v: Option<u64>) {
            let id = self.sim.part(&format!("{name}_in")).unwrap();
            let w = self.sim.input_width(id).unwrap();
            self.sim.set_input(id, v.map_or(Value::z(w), |v| Value::from_u64(w, v))).unwrap();
        }

        fn run(&mut self, time: Time) {
            let end = self.sim.now() + time;
            self.sim.run_until(end, &mut NullObserver).unwrap();
        }

        fn d(&self) -> Value {
            self.sim.value(self.sim.net("d").unwrap()).clone()
        }

        /// A read cycle: `ce_n` and `oe_n` low.
        fn read(&mut self, a: u64) -> Value {
            self.set("a", Some(a));
            self.set("ce_n", Some(0));
            self.set("oe_n", Some(0));
            self.run(US);
            let v = self.d();
            self.set("ce_n", Some(1));
            self.set("oe_n", Some(1));
            self.run(US);
            v
        }

        /// A write cycle, its end set by `we_n`.
        fn write(&mut self, a: u64, v: u64) {
            self.set("a", Some(a));
            self.set("ce_n", Some(0));
            self.set("d", Some(v));
            self.run(US);
            self.set("we_n", Some(0));
            self.run(US);
            self.set("we_n", Some(1));
            self.run(US);
            self.set("d", None);
            self.set("ce_n", Some(1));
            self.run(US);
        }

        fn rom(&self) -> &BusRom {
            self.sim.component(self.sim.part("mem").unwrap()).unwrap().downcast_ref::<BusRom>().unwrap()
        }
    }

    fn byte(v: u64) -> Value {
        Value::from_u64(8, v)
    }

    /// Memories left alone while they are off drive the same levels at the
    /// same times as ones that are not.
    #[test]
    fn memories_that_are_off_miss_nothing() {
        let controls = ["ce_n", "oe_n", "we_n"];
        let image: Vec<u64> = (0..16).map(|a| a * 37 % 256).collect();
        crate::bench::alike(BusRam::new(4, 8, &image).unwrap(), |ram| ram.off = false, &controls);
        // A ROM, and EEPROMs that write at once and that take 300 us.
        for write_time in [None, Some(0), Some(300 * US)] {
            let rom = BusRom::new(4, 8, &image, write_time).unwrap();
            crate::bench::alike(rom, |rom| rom.off = false, &controls);
        }
    }

    #[test]
    fn a_bus_ram_reads_and_writes_while_selected() {
        let mut r = Rig::new(BusRam::new(15, 8, &[0x11, 0x22]).unwrap());
        assert_eq!(r.read(1), byte(0x22), "from the image");
        assert_eq!(r.read(0x7fff), Value::x(8), "never written");
        r.write(0x7fff, 0xa5);
        assert_eq!(r.read(0x7fff), byte(0xa5));
        assert_eq!(r.d(), Value::z(8), "lets go of d when not read");

        // Not selected: no write.
        r.set("a", Some(5));
        r.set("d", Some(0x42));
        r.set("we_n", Some(0));
        r.run(US);
        r.set("we_n", Some(1));
        r.set("d", None);
        r.run(US);
        assert_eq!(r.read(5), Value::x(8));

        // Written with oe_n low too: we_n wins, and d holds the data.
        r.set("oe_n", Some(0));
        r.write(6, 0x5a);
        assert_eq!(r.read(6), byte(0x5a));
    }

    #[test]
    fn a_bus_rom_reads_while_selected_and_has_no_we_n() {
        let rom = BusRom::new(4, 8, &[0xea, 0x4c], None).unwrap();
        assert!(!rom.pins().iter().any(|p| p.name == "we_n"));
        let mut r = Rig::new(rom);
        assert_eq!(r.read(1), byte(0x4c));
        assert_eq!(r.read(2), byte(0), "past the image");
        assert_eq!(r.d(), Value::z(8));
    }

    #[test]
    fn an_eeprom_polls_while_it_writes() {
        let mut r = Rig::new(BusRom::new(15, 8, &[0xea], Some(2 * MS)).unwrap());
        assert_eq!(r.read(0), byte(0xea));

        r.write(0x100, 0x5a);
        r.write(0x101, 0xc3);
        // Busy: d7 is the last byte's inverted, d6 toggles.
        let first = r.read(0x101).to_u64().unwrap();
        let second = r.read(0x101).to_u64().unwrap();
        assert_eq!(first & 0x80, !0xc3 & 0x80);
        assert_ne!(first & 0x40, second & 0x40);
        r.write(0x102, 0x77);
        assert!(r.rom().busy());

        r.run(3 * MS);
        assert!(!r.rom().busy());
        assert_eq!(r.read(0x100), byte(0x5a));
        assert_eq!(r.read(0x101), byte(0xc3));
        assert_eq!(r.read(0x102), byte(0x77), "taken with the page");
        assert_eq!(r.read(0), byte(0xea));

        // A write while the page is being written is ignored.
        r.write(0x200, 0x12);
        r.run(BYTE_LOAD + 10 * US);
        r.write(0x201, 0x34);
        r.run(3 * MS);
        assert_eq!(r.read(0x200), byte(0x12));
        assert_eq!(r.read(0x201), byte(0), "written while busy");
    }

    #[test]
    fn an_eeprom_polls_the_same_however_often_it_was_read_before() {
        let polled = |reads: usize| {
            let mut r = Rig::new(BusRom::new(15, 8, &[0xea], Some(2 * MS)).unwrap());
            for _ in 0..reads {
                r.read(0);
            }
            r.write(0x100, 0x5a);
            [r.read(0x100), r.read(0x100)]
        };
        assert_eq!(polled(1), polled(0));
    }

    #[test]
    fn an_eeprom_takes_no_write_while_a_compiled_circuit_settles() {
        let busy = |now: Time| {
            let mut rom = BusRom::new(4, 8, &[], Some(MS)).unwrap();
            for we_n in [0, 1] {
                // a, d, ce_n, oe_n, we_n
                let pins = [1, 0x33, 0, 1, we_n];
                rom.eval_bits(&mut BitIo::new(now, false, &pins, &[0; 5], &mut [(0, 0); 5]));
            }
            rom.busy()
        };
        assert!(!busy(0));
        assert!(busy(1));
    }

    #[test]
    fn an_eeprom_with_no_write_time_writes_at_once() {
        let mut r = Rig::new(BusRom::new(4, 8, &[], Some(0)).unwrap());
        r.write(3, 0x99);
        assert_eq!(r.read(3), byte(0x99));
    }

    #[test]
    fn a_write_protected_eeprom_is_only_read() {
        let mut rom = BusRom::new(4, 8, &[0xea], Some(0)).unwrap();
        rom.set_write_protected(true);
        let mut r = Rig::new(rom);
        r.write(0, 0x99);
        assert_eq!(r.read(0), byte(0xea));
        let part = r.sim.part("mem").unwrap();
        let mem = r.sim.component_mut(part).unwrap();
        mem.downcast_mut::<BusRom>().unwrap().set_write_protected(false);
        r.write(0, 0x99);
        assert_eq!(r.read(0), byte(0x99));
    }

    #[test]
    fn a_bus_ram_works_two_state() {
        // a, d, ce_n, oe_n, we_n
        let steps: [[u64; 5]; 6] = [
            [1, 0, 0, 1, 1],
            [1, 0x33, 0, 1, 0],
            [1, 0x33, 0, 1, 1],
            [1, 0, 0, 0, 1],
            [2, 0, 0, 0, 1],
            [2, 0, 1, 0, 1],
        ];
        let mut ram = BusRam::new(4, 8, &[0, 7, 9]).unwrap();
        let mut seen = Vec::new();
        for s in &steps {
            let floating = [0u64; 5];
            let mut out = [(0u64, 0u64); 5];
            let mut io = BitIo::new(0, false, s, &floating, &mut out);
            ram.eval_bits(&mut io);
            seen.push(out[D]);
        }
        assert_eq!(seen, [(0, 0), (0, 0), (0, 0), (0x33, !0), (9, !0), (0, 0)]);
    }

    /// Runs `memory` with made-up levels on its pins, and each time tries
    /// what it would do if those changed that it says do not matter: drive,
    /// and hold, what it does. `held` is all that it holds.
    fn spares_pins<M: Component + Clone, H: PartialEq + std::fmt::Debug>(
        mut memory: M,
        held: impl Fn(&M) -> H,
    ) {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let widths: Vec<u32> = memory.pins().iter().map(|pin| pin.width).collect();
        let pins = (1 << widths.len()) - 1;
        let mut level = |width: u32| {
            let floating = if random(8) == 0 { (1 << width) - 1 } else { 0 };
            (random(1 << width) & !floating, floating)
        };
        let mut levels: Vec<(u64, u64)> = vec![(0, 0); widths.len()];
        let run = |memory: &mut M, now: Time, levels: &[(u64, u64)]| {
            let (values, floating): (Vec<u64>, Vec<u64>) = levels.iter().copied().unzip();
            let mut out = vec![(0, 0); levels.len()];
            let mut io = BitIo::new(now, false, &values, &floating, &mut out);
            memory.eval_bits(&mut io);
            let matter = io.cares();
            (out, matter)
        };
        let mut spared = 0;
        for step in 0..4000 {
            let now = step * 100 * US;
            for (pin, &width) in widths.iter().enumerate() {
                levels[pin] = level(width);
            }
            let (out, matter) = run(&mut memory, now, &levels);
            assert_eq!(pins & !matter & !memory.may_ignore(), 0, "it says that they may not matter");
            for (pin, &width) in widths.iter().enumerate().filter(|(pin, _)| matter >> pin & 1 == 0) {
                levels[pin] = level(width);
                spared += 1;
            }
            let mut after = memory.clone();
            assert_eq!(run(&mut after, now, &levels).0, out, "{levels:x?}, {matter:#b} matter");
            assert_eq!(held(&after), held(&memory), "{levels:x?}, {matter:#b} matter");
        }
        assert!(spared > 1000, "{spared}");
    }

    #[test]
    fn pins_that_a_memory_does_not_care_for_change_nothing() {
        let image: Vec<u64> = (0..16).map(|i| i * 37 % 256).collect();
        let words = |cells: &Cells| (0..cells.len()).map(|a| cells.known(a)).collect::<Vec<_>>();
        spares_pins(BusRam::new(4, 8, &image).unwrap(), |ram| words(&ram.cells));
        for write_time in [None, Some(0), Some(MS)] {
            spares_pins(BusRom::new(4, 8, &image, write_time).unwrap(), |rom| {
                let writing = (rom.phase, rom.page.clone(), rom.pulse);
                (words(&rom.cells), writing, rom.last, rom.toggle, rom.reading)
            });
        }
    }
}
