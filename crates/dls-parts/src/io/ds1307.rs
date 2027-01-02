//! The DS1307 clock and calendar with an I2C bus. See [`Ds1307`].

use dls_core::{BitCode, Component, EvalContext, PinBits, PinSpec, SEC, Time};

use super::bus::{Bits, Pins, drive_irq};
use super::i2c::{I2cDevice, I2cSlave};
use crate::memory::Cells;

const SCL: usize = 0;
const SDA: usize = 1;
const SQW: usize = 2;

/// The registers.
const SECONDS: usize = 0;
const MINUTES: usize = 1;
const HOURS: usize = 2;
const DAY: usize = 3;
const DATE: usize = 4;
const MONTH: usize = 5;
const YEAR: usize = 6;
const CONTROL: usize = 7;

/// The bits that each of them has.
const MASKS: [u8; 8] = [0xff, 0x7f, 0x7f, 0x07, 0x3f, 0x1f, 0xff, 0x93];

/// In the seconds: the clock stands still.
const HALT: u8 = 0x80;
/// In the hours: they are from 1 to 12, and after noon.
const TWELVE: u8 = 0x40;
const PM: u8 = 0x20;
/// In the control register: the output's level, or that it is a square wave.
const OUT: u8 = 0x80;
const SQUARE: u8 = 0x10;

fn from_bcd(b: u8) -> u8 {
    (b >> 4) * 10 + (b & 15)
}

fn to_bcd(n: u8) -> u8 {
    ((n / 10) << 4) | (n % 10)
}

/// The clock, apart from its bus.
#[derive(Clone)]
struct Clock {
    /// Eight registers and 56 bytes of RAM.
    cells: Cells,
    /// The time as a transfer began: what is read does not change on the
    /// way.
    shown: [u8; 7],
    pointer: usize,
    /// The next byte written is the pointer.
    expects_pointer: bool,
    now: Time,
    /// When the second began, while the clock runs.
    since: Time,
}

impl Clock {
    fn register(&self, n: usize) -> u8 {
        self.cells.word(n) as u8
    }

    fn set(&mut self, n: usize, byte: u8) {
        self.cells.set(n, Some(byte.into()));
    }

    fn runs(&self) -> bool {
        self.register(SECONDS) & HALT == 0
    }

    fn show(&mut self) {
        self.shown = std::array::from_fn(|n| self.register(n));
    }

    /// Counts register `n` up, back to `first` after `last`; whether it did
    /// that.
    fn count(&mut self, n: usize, first: u8, last: u8) -> bool {
        let value = from_bcd(self.register(n));
        let over = value >= last;
        self.set(n, to_bcd(if over { first } else { value + 1 }));
        over
    }

    fn count_hours(&mut self) -> bool {
        let hours = self.register(HOURS);
        if hours & TWELVE == 0 {
            return self.count(HOURS, 0, 23);
        }
        let (hour, pm) = (from_bcd(hours & 0x1f), hours & PM);
        let (hour, pm) = match hour {
            11 => (12, pm ^ PM),
            12.. => (1, pm),
            _ => (hour + 1, pm),
        };
        self.set(HOURS, TWELVE | pm | to_bcd(hour));
        hour == 12 && pm == 0
    }

    /// A second has gone by.
    fn tick(&mut self) {
        if !(self.count(SECONDS, 0, 59) && self.count(MINUTES, 0, 59) && self.count_hours()) {
            return;
        }
        self.count(DAY, 1, 7);
        let days = match from_bcd(self.register(MONTH)) {
            2 if from_bcd(self.register(YEAR)).is_multiple_of(4) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if self.count(DATE, 1, days) && self.count(MONTH, 1, 12) {
            self.count(YEAR, 0, 99);
        }
    }

    /// How many times a second the output changes.
    fn changes(&self) -> Time {
        [2, 8192, 16384, 65536][(self.register(CONTROL) & 3) as usize]
    }

    /// Goes on to now.
    #[inline]
    fn advance(&mut self, now: Time) {
        self.now = now;
        if self.runs() {
            while now - self.since >= SEC {
                self.since += SEC;
                self.tick();
            }
        }
    }

    /// Whether the output is let go of, and when that may change next.
    fn output(&self) -> (bool, Option<Time>) {
        let control = self.register(CONTROL);
        if !self.runs() {
            return (control & if control & SQUARE != 0 { SQUARE } else { OUT } != 0, None);
        }
        if control & SQUARE == 0 {
            return (control & OUT != 0, Some(self.since + SEC));
        }
        // It falls as the seconds count. The k-th change is at k / changes
        // of the second, rounded up.
        let changes = self.changes();
        let at = |k: Time| (k * SEC).div_ceil(changes);
        let k = (self.now - self.since) * changes / SEC;
        (k % 2 == 1, Some(self.since + at(k + 1)))
    }
}

impl I2cDevice for Clock {
    fn start(&mut self) {
        self.expects_pointer = true;
        self.show();
    }

    fn write(&mut self, byte: u8) {
        if std::mem::take(&mut self.expects_pointer) {
            self.pointer = byte as usize & 63;
            return;
        }
        let n = self.pointer;
        self.set(n, byte & MASKS.get(n).unwrap_or(&0xff));
        if n == SECONDS {
            // The second starts now.
            self.since = self.now;
        }
        self.pointer = (n + 1) & 63;
    }

    fn read(&mut self) -> u8 {
        let n = self.pointer;
        self.pointer = (n + 1) & 63;
        if n == 0 {
            self.show();
        }
        self.shown.get(n).copied().unwrap_or_else(|| self.register(n))
    }
}

/// Maxim DS1307: a clock and calendar, and 56 bytes of RAM, at the I2C
/// address 68h.
///
/// Pins: `scl`, `sda` and `sqw`, the last two open drain: they need
/// pull-ups. `sqw` is a level, or a square wave of 1 Hz, 4.096, 8.192 or
/// 32.768 kHz, as the control register says.
///
/// The time counts with the simulation's. A new one stands still at the
/// start of the year 2000, until software lets it go.
#[derive(Clone)]
pub struct Ds1307 {
    slave: I2cSlave,
    clock: Clock,
    pulls: Option<bool>,
    pulls_sqw: Option<bool>,
    /// When it is to be woken.
    due: Option<Time>,
}

impl Ds1307 {
    /// Running from `time`, `YYYY-MM-DD hh:mm:ss`, or as from the factory.
    pub fn new(time: Option<&str>) -> Result<Ds1307, String> {
        let mut cells = Cells::new(6, 8, false);
        let start = match time {
            Some(time) => parse(time)?,
            None => [HALT, 0, 0, 1, 1, 1, 0],
        };
        for (n, byte) in start.into_iter().enumerate() {
            cells.set(n, Some(byte.into()));
        }
        let clock = Clock { cells, shown: start, pointer: 0, expects_pointer: true, now: 0, since: 0 };
        Ok(Ds1307 { slave: I2cSlave::new(0x68), clock, pulls: None, pulls_sqw: None, due: None })
    }

    /// The register that is read or written next.
    pub(crate) fn address(&self) -> usize {
        self.clock.pointer
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.clock.cells
    }

    pub(crate) fn cells_mut(&mut self) -> &mut Cells {
        &mut self.clock.cells
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let now = ctx.now();
        self.clock.advance(now);
        let pulls = self.slave.step(ctx.level(SCL), ctx.level(SDA), &mut self.clock);
        drive_irq(ctx, SDA, &mut self.pulls, pulls);
        let (high, next) = self.clock.output();
        drive_irq(ctx, SQW, &mut self.pulls_sqw, !high);
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
        }
        if let Some(next) = next.filter(|&next| self.due.is_none_or(|due| next < due)) {
            self.due = Some(next);
            ctx.wake_after(next - now);
        }
    }
}

/// The registers for a time.
fn parse(time: &str) -> Result<[u8; 7], String> {
    let wrong = || format!("time: {time:?} is not a time like 2026-12-31 23:59:00, from 2000 to 2099");
    let numbers: Vec<u32> =
        time.split(['-', ' ', ':']).map(str::parse).collect::<Result<_, _>>().map_err(|_| wrong())?;
    let &[year, month, date, hour, minute, second] = &numbers[..] else { return Err(wrong()) };
    let leap = year % 4 == 0;
    let days = [31, 28 + leap as u32, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let right = (2000..2100).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days[month as usize - 1]).contains(&date)
        && hour < 24
        && minute < 60
        && second < 60;
    if !right {
        return Err(wrong());
    }
    // 1 is Sunday; the first day of 2000 was a Saturday.
    let year = year - 2000;
    let before = year * 365 + year.div_ceil(4) + days[..month as usize - 1].iter().sum::<u32>() + date - 1;
    let day = (before + 6) % 7 + 1;
    Ok([second, minute, hour, day, date, month, year].map(|n| to_bcd(n as u8)))
}

impl Component for Ds1307 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Ds1307");

    fn type_name(&self) -> &'static str {
        "ds1307"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("scl", 1), PinSpec::inout("sda", 1), PinSpec::output("sqw", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Ds1307 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}

#[cfg(test)]
mod tests {
    use super::super::i2c::tests::Wires;
    use super::super::rig::Rig;
    use super::*;

    fn rig(time: Option<&'static str>) -> Rig {
        Rig::new(move || Box::new(Ds1307::new(time).unwrap()))
    }

    fn write(rig: &mut Rig, at: u8, bytes: &[u8]) {
        let mut wires = Wires(rig);
        wires.start();
        assert!(wires.write(0xd0) && wires.write(at));
        assert!(bytes.iter().all(|&b| wires.write(b)));
        wires.stop();
    }

    fn read(rig: &mut Rig, at: u8, n: usize) -> Vec<u8> {
        let mut wires = Wires(rig);
        wires.start();
        assert!(wires.write(0xd0) && wires.write(at));
        wires.start();
        assert!(wires.write(0xd1));
        let bytes = (1..=n).map(|i| wires.read(i < n)).collect();
        wires.stop();
        bytes
    }

    #[test]
    fn a_new_one_stands_still_until_it_is_set() {
        let mut rig = rig(None);
        rig.wait(3 * SEC);
        assert_eq!(read(&mut rig, 0, 8), [0x80, 0, 0, 1, 1, 1, 0, 0]);
        write(&mut rig, 0, &[0x58, 0x59, 0x23, 0x07, 0x31, 0x12, 0x99]);
        rig.wait(SEC);
        assert_eq!(read(&mut rig, 0, 7), [0x59, 0x59, 0x23, 0x07, 0x31, 0x12, 0x99]);
        rig.wait(SEC);
        assert_eq!(read(&mut rig, 0, 7), [0, 0, 0, 1, 1, 1, 0]);
    }

    /// The registers a second after `before`.
    fn after(before: [u8; 7]) -> [u8; 7] {
        let mut clock = Ds1307::new(None).unwrap().clock;
        for (n, byte) in before.into_iter().enumerate() {
            clock.set(n, byte);
        }
        clock.tick();
        clock.show();
        clock.shown
    }

    #[test]
    fn it_knows_the_calendar() {
        let midnight = |date, month, year| {
            let next = after([0x59, 0x59, 0x23, 3, date, month, year]);
            assert_eq!(next[..4], [0, 0, 0, 4]);
            [next[4], next[5], next[6]]
        };
        assert_eq!(midnight(0x28, 0x02, 0x23), [0x01, 0x03, 0x23]);
        assert_eq!(midnight(0x28, 0x02, 0x24), [0x29, 0x02, 0x24]);
        assert_eq!(midnight(0x29, 0x02, 0x24), [0x01, 0x03, 0x24]);
        assert_eq!(midnight(0x30, 0x09, 0x26), [0x01, 0x10, 0x26]);
        assert_eq!(midnight(0x30, 0x10, 0x26), [0x31, 0x10, 0x26]);
        // Twelve hours: 11 am, 12 pm, 1 pm, 11 pm, and 12 am the next day.
        let hour = |hours| {
            let next = after([0x59, 0x59, hours, 1, 1, 1, 0]);
            (next[2], next[4])
        };
        assert_eq!([0x51, 0x72, 0x61, 0x49].map(hour), [(0x72, 1), (0x61, 1), (0x62, 1), (0x50, 1)]);
        assert_eq!([0x71, 0x52, 0x09, 0x19].map(hour), [(0x52, 2), (0x41, 1), (0x10, 1), (0x20, 1)]);
    }

    #[test]
    fn it_starts_from_a_given_time() {
        let mut rig = rig(Some("2026-12-28 13:45:59"));
        rig.wait(SEC);
        // A Monday.
        assert_eq!(read(&mut rig, 0, 7), [0, 0x46, 0x13, 2, 0x28, 0x12, 0x26]);
        assert_eq!(parse("2000-01-01 00:00:00").unwrap()[DAY], 7);
        assert_eq!(parse("2024-03-01 00:00:00").unwrap()[DAY], 6);
        for wrong in
            ["", "2026-02-29 00:00:00", "2026-13-01 00:00:00", "1999-01-01 00:00:00", "2026-01-01 24:00:00"]
        {
            assert!(Ds1307::new(Some(wrong)).is_err(), "{wrong}");
        }
    }

    #[test]
    fn it_has_ram_and_an_output() {
        let mut rig = rig(None);
        write(&mut rig, 0x08, &[1, 2, 3]);
        write(&mut rig, 0x3f, &[0x42, 0x80]);
        assert_eq!(read(&mut rig, 0x3f, 2), [0x42, 0x80], "round to the seconds");
        assert_eq!(read(&mut rig, 0x08, 3), [1, 2, 3]);
        // A level, while the clock stands still.
        assert_eq!(rig.get("sqw"), Some(0));
        write(&mut rig, 7, &[0xff]);
        assert_eq!(read(&mut rig, 7, 1), [0x93]);
        write(&mut rig, 7, &[0x80]);
        assert_eq!(rig.get("sqw"), None);
        // 1 Hz, which falls as the second changes.
        write(&mut rig, 7, &[0x10]);
        write(&mut rig, 0, &[0]);
        rig.wait(SEC * 4 / 10);
        assert_eq!(rig.get("sqw"), Some(0));
        rig.wait(SEC * 2 / 10);
        assert_eq!(rig.get("sqw"), None);
        rig.wait(SEC * 45 / 100);
        assert_eq!((rig.get("sqw"), read(&mut rig, 0, 1)), (Some(0), vec![1]));
        // 4096 Hz.
        write(&mut rig, 7, &[0x11]);
        write(&mut rig, 0, &[0]);
        assert_eq!(rig.changes("sqw", SEC / 4), 2048);
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig(Some("2026-12-28 13:45:59")).random(0x1307, 40_000, &[]);
    }
}
