//! The floppy disks of the Altair 8800: the MITS 88-DCDD controller, and
//! the Pertec FD-400 drives on its cable.
//!
//! A disk is 8 inches wide and has 77 tracks of 32 sectors of 137 bytes. It
//! is hard-sectored: a hole marks the start of each sector, and one more,
//! halfway sector 31, tells which is sector 0. It turns six times a second.
//!
//! The controller does little for the program: it moves the head a track
//! at a time, tells which sector is passing under it, and turns the bits on
//! the disk into bytes and back, one each 32 us. The program does the rest,
//! in time. The delays here are those of the 88-DCDD's manual.
//!
//! The cable has two buses. `to_drives`, from the controller: the address
//! of a drive (bits 0 to 3), enable (4), step in (5), step out (6), load the
//! head (7), write enable (8) and what to write (9). `from_drives`, from the
//! drive that is enabled, the others letting go: there is a disk in it (0),
//! the head is on track 0 (1), a hole passes (2) and what is read (3).
//!
//! What is read and written is as the head sees it: the line changes its
//! level where the magnetism on the disk turns around. That is at the start
//! of each bit, which takes 4 us, and in the middle of those that are 1.

use std::collections::BTreeMap;
use std::sync::Arc;

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, MS, NS, PinBits, PinSpec, SEC, Time, US};

use super::bus::{Bits, BusCycle, Pins, bus_cycle, drive_changed, drive_irq, high};

pub const TRACKS: u32 = 77;
pub const SECTORS: u32 = 32;
/// Bytes in a sector, from the one that starts with the first 1 bit.
pub const SECTOR: usize = 137;
/// Bytes on a disk.
pub const DISK: usize = TRACKS as usize * SECTORS as usize * SECTOR;
/// Some image files are filled up to a multiple of 256.
const LONGEST_IMAGE: usize = DISK.next_multiple_of(256);

/// From one sector's hole to the next.
pub const SECTOR_TIME: Time = SEC / 6 / SECTORS as Time;
/// How long a bit takes, and its half.
const CELL: Time = 4 * US;
const HALF: Time = 2 * US;
/// How long a hole takes to pass.
const HOLE: Time = 100 * US;
/// Bits in a sector, and the one the bytes start at.
const CELLS: u64 = SECTOR_TIME / CELL;
const FIRST_CELL: u64 = (WRITE_DELAY + 8 * CELL) / CELL;

/// From a sector's start: how long it is true, when reading starts, and
/// when the first byte to write is asked for.
const SECTOR_TRUE: Time = 30 * US;
const READ_DELAY: Time = 140 * US;
const WRITE_DELAY: Time = 280 * US;
/// How long the head takes to settle after it was loaded or moved.
const SETTLE: Time = 40 * MS;
/// After a step, when another may follow, for how long, and when the head
/// may move freely again.
const STEP: Time = 10 * MS;
const STEP_WINDOW: Time = MS;
const STEPPED: Time = 31 * MS;
/// How long the erase head goes on after a sector was written.
const TRIM: Time = 475 * US;
/// The pulse that moves the head.
const PULSE: Time = 10 * US;
/// How long a drive has to answer once enabled.
const ANSWER: Time = 3 * US;
/// Holes closer than this are a sector's and the one that marks sector 0.
const INDEX_GAP: Time = 3900 * US;

// The bits of `to_drives`.
const ENABLE: u64 = 1 << 4;
const STEP_IN: u64 = 1 << 5;
const STEP_OUT: u64 = 1 << 6;
const LOAD: u64 = 1 << 7;
const WRITE: u64 = 1 << 8;
const WRITE_DATA: u64 = 1 << 9;
// And of `from_drives`.
const READY: u64 = 1;
const TRACK_0: u64 = 1 << 1;
const HOLE_PASSES: u64 = 1 << 2;
const READ_DATA: u64 = 1 << 3;

/// The sectors written to a disk, by number: 32 for each track.
pub type Written = BTreeMap<u32, Arc<[u8]>>;

/// A disk, and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    /// What it held at first. Past its end, zeros.
    image: Arc<[u8]>,
    written: Written,
    pub write_protected: bool,
}

impl Disk {
    /// A disk that holds `image`: its sectors one after the other. An empty
    /// one is a new disk, never written to.
    pub fn new(image: Arc<[u8]>) -> Result<Disk, String> {
        if image.len() > LONGEST_IMAGE {
            return Err(format!("a disk of the 88-DCDD holds {DISK} bytes, and this has {}", image.len()));
        }
        Ok(Disk { image, written: Written::new(), write_protected: false })
    }

    /// A disk with nothing on it.
    pub fn blank() -> Disk {
        Disk { image: Arc::new([]), written: Written::new(), write_protected: false }
    }

    /// What it held at first: shorter than the disk if the rest is zeros.
    pub fn image(&self) -> &Arc<[u8]> {
        &self.image
    }

    /// The disk as it was before anything was written to it.
    pub fn at_first(&self) -> Disk {
        Disk { written: Written::new(), ..self.clone() }
    }

    /// The sectors written since.
    pub fn written(&self) -> &Written {
        &self.written
    }

    /// Puts back sectors written before, in place of any there are.
    pub fn set_written(&mut self, written: Written) {
        self.written = written;
    }

    /// What sector `n` holds, counted from the first of track 0.
    pub fn sector(&self, n: u32) -> [u8; SECTOR] {
        std::array::from_fn(|i| self.byte(n, i))
    }

    fn byte(&self, n: u32, i: usize) -> u8 {
        match self.written.get(&n) {
            Some(sector) => sector[i],
            None => self.image.get(n as usize * SECTOR + i).copied().unwrap_or(0),
        }
    }

    /// Everything it holds, as an image.
    pub fn to_image(&self) -> Vec<u8> {
        let mut bytes = self.image.to_vec();
        bytes.resize(bytes.len().max(DISK), 0);
        for (&n, sector) in &self.written {
            bytes[n as usize * SECTOR..][..SECTOR].copy_from_slice(sector);
        }
        bytes
    }

    /// What was written to it, given all it holds now.
    pub fn written_in(&self, now: &[u8]) -> Option<Written> {
        if now.len() != self.image.len().max(DISK) {
            return None;
        }
        let first = self.at_first();
        let sectors = (0..).zip(now[..DISK].as_chunks::<SECTOR>().0);
        Some(sectors.filter(|(n, s)| first.sector(*n) != **s).map(|(n, s)| (n, s[..].into())).collect())
    }

    /// Bit `cell` of sector `n` as it is on the disk.
    fn bit(&self, n: u32, cell: u64) -> bool {
        let Some(at) = cell.checked_sub(FIRST_CELL) else { return false };
        let (i, bit) = ((at / 8) as usize, 7 - at % 8);
        // The first is what a sector is found by, so an image can lack it
        // only if it was not made from a disk.
        i < SECTOR
            && (self.byte(n, i) >> bit & 1 == 1 || at == 0 && (1..SECTOR).any(|i| self.byte(n, i) != 0))
    }
}

/// Tells the bits from the changes of a line, as they come.
#[derive(Clone, Copy, Debug, Default)]
struct Separator {
    level: bool,
    /// When the bit that comes in started, if one does, and whether it
    /// had a change in its middle.
    start: Option<Time>,
    one: bool,
}

impl Separator {
    /// The bit that just ended, if one did.
    #[inline]
    fn take(&mut self, level: bool, now: Time) -> Option<bool> {
        if level == self.level {
            return None;
        }
        self.level = level;
        match self.start {
            Some(start) if now < start + CELL * 3 / 4 => {
                self.one = true;
                None
            }
            Some(start) if now < start + CELL * 3 / 2 => {
                self.start = Some(now);
                Some(std::mem::take(&mut self.one))
            }
            _ => {
                self.start = Some(now);
                self.one = false;
                None
            }
        }
    }
}

/// Asks to run again at the first of `times` that is still to come.
#[inline]
fn wake_at(ctx: &mut impl Pins, asked: &mut Time, times: impl IntoIterator<Item = Option<Time>>) {
    let now = ctx.now();
    if let Some(t) = times.into_iter().flatten().filter(|&t| t > now).min()
        && (*asked <= now || *asked > t)
    {
        *asked = t;
        ctx.wake_after(t - now);
    }
}

/// A Pertec FD-400 floppy disk drive, with a disk in it or not.
///
/// Pins: `to_drives` (10 bits) and `from_drives` (4 bits), the two buses of
/// the controller's cable. Drives on one cable have different addresses.
#[derive(Clone)]
pub struct FloppyDrive {
    address: u8,
    disk: Option<Disk>,
    track: u32,
    /// The lines from the controller when it last ran, if it was enabled.
    lines: u64,
    /// The sector being written, and what came of it so far.
    writing: Option<(u32, Vec<u8>, u8, u8)>,
    separator: Separator,
    /// What is read, and when that changes next.
    level: bool,
    turns: Option<Time>,
    asked: Time,
    shown: Option<(u64, u64)>,
}

const TO: usize = 0;
const FROM: usize = 1;

impl FloppyDrive {
    /// Drive `address`, 0 to 15, with `disk` in it.
    pub fn new(address: u8, disk: Option<Disk>) -> Result<FloppyDrive, String> {
        if address > 15 {
            return Err("address: expected 0 to 15".into());
        }
        Ok(FloppyDrive {
            address,
            disk,
            track: 0,
            lines: 0,
            writing: None,
            separator: Separator::default(),
            level: false,
            turns: None,
            asked: 0,
            shown: None,
        })
    }

    pub fn disk(&self) -> Option<&Disk> {
        self.disk.as_ref()
    }

    pub fn disk_mut(&mut self) -> Option<&mut Disk> {
        self.disk.as_mut()
    }

    /// Puts `disk` in, or with `None` leaves the drive empty, and gives back
    /// the disk that was there. Wake the part afterwards.
    pub fn put(&mut self, disk: Option<Disk>) -> Option<Disk> {
        self.writing = None;
        std::mem::replace(&mut self.disk, disk)
    }

    /// The track the head is on.
    pub fn track(&self) -> u32 {
        self.track
    }

    /// Whether the controller works this drive, as its lamp shows.
    pub fn enabled(&self) -> bool {
        self.lines & ENABLE != 0
    }

    /// Whether the head is on the disk, as its other lamp shows.
    pub fn head_loaded(&self) -> bool {
        self.lines & LOAD != 0
    }

    /// The sector under the head, counted from the first of track 0.
    fn under(&self, now: Time) -> u32 {
        self.track * SECTORS + (now / SECTOR_TIME % Time::from(SECTORS)) as u32
    }

    /// When the line that is read changes for the first time after `now`.
    fn next_turn(&self, now: Time) -> Option<Time> {
        let disk = self.disk.as_ref()?;
        let start = now - now % SECTOR_TIME;
        let cell = (now - start) / CELL;
        let middle = start + cell * CELL + HALF;
        if now < middle && disk.bit(self.under(now), cell) {
            return Some(middle);
        }
        Some(if cell + 1 < CELLS { start + (cell + 1) * CELL } else { start + SECTOR_TIME })
    }

    /// Takes bit `bit` to write.
    fn write(&mut self, bit: bool) {
        let Some((_, bytes, byte, bits)) = &mut self.writing else { return };
        // The first 1 starts the first byte.
        if bytes.is_empty() && *bits == 0 && !bit {
            return;
        }
        *byte = *byte << 1 | u8::from(bit);
        *bits += 1;
        if *bits == 8 {
            if bytes.len() < SECTOR {
                bytes.push(*byte);
            }
            *bits = 0;
        }
    }

    /// The sector is written: it holds that now.
    fn written(&mut self) {
        let Some((n, mut bytes, ..)) = self.writing.take() else { return };
        if let Some(disk) = &mut self.disk
            && !disk.write_protected
        {
            bytes.resize(SECTOR, 0);
            disk.written.insert(n, bytes.into());
        }
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.run(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let now = ctx.now();
        let lines = ctx.number(TO).unwrap_or(0);
        let mine = self.disk.is_some() && lines & ENABLE != 0 && lines & 15 == u64::from(self.address);
        let was = std::mem::replace(&mut self.lines, if mine { lines } else { 0 });
        let rose = self.lines & !was;

        if self.writing.is_some() {
            if let Some(bit) = self.separator.take(lines & WRITE_DATA != 0, now) {
                self.write(bit);
            }
            if self.lines & (WRITE | LOAD) != WRITE | LOAD {
                self.written();
            }
        } else if self.lines & LOAD != 0 && rose & WRITE != 0 {
            self.writing = Some((self.under(now), Vec::with_capacity(SECTOR), 0, 0));
            self.separator = Separator { level: lines & WRITE_DATA != 0, ..Separator::default() };
        }

        if rose & STEP_IN != 0 && self.track + 1 < TRACKS {
            self.track += 1;
        }
        if rose & STEP_OUT != 0 {
            self.track = self.track.saturating_sub(1);
        }

        if self.lines & LOAD != 0 && self.writing.is_none() {
            if self.turns.is_some_and(|t| t <= now) {
                self.level = !self.level;
                self.turns = None;
            }
            if self.turns.is_none() {
                self.turns = self.next_turn(now);
            }
        } else {
            self.turns = None;
        }

        if !mine {
            drive_changed(ctx, FROM, 4, &mut self.shown, 0, 0);
            return;
        }
        // Where the disk is, from the last sector's hole.
        let at = now % SECTOR_TIME;
        let sector = now / SECTOR_TIME % Time::from(SECTORS);
        let index = SECTOR_TIME / 2;
        let marked = sector == Time::from(SECTORS) - 1;
        let hole = at < HOLE || marked && (index..index + HOLE).contains(&at);
        let moves = match at {
            _ if at < HOLE => HOLE,
            _ if marked && at < index => index,
            _ if marked && at < index + HOLE => index + HOLE,
            _ => SECTOR_TIME,
        };
        let out = READY
            | if self.track == 0 { TRACK_0 } else { 0 }
            | if hole { HOLE_PASSES } else { 0 }
            | if self.level { READ_DATA } else { 0 };
        drive_changed(ctx, FROM, 4, &mut self.shown, out, 0xf);
        wake_at(ctx, &mut self.asked, [Some(now - at + moves), self.turns]);
    }
}

/// Implements [`Component`] and [`BitCode`] by the part's own `start` and
/// `run`.
macro_rules! runs {
    ($part:ident, $path:literal, $name:literal, $delay:expr, $pins:expr) => {
        impl Component for $part {
            dls_core::snapshot_by_clone!();
            bit_code!($path);

            fn type_name(&self) -> &'static str {
                $name
            }

            fn pins(&self) -> Vec<PinSpec> {
                $pins
            }

            fn default_delay(&self) -> Delay {
                Delay::uniform($delay)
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

        impl BitCode for $part {
            #[inline]
            fn init_code(&mut self, io: &mut impl PinBits) {
                self.start(&mut Bits(io));
            }

            #[inline(always)]
            fn eval_code(&mut self, io: &mut impl PinBits) {
                self.run(&mut Bits(io));
            }
        }
    };
}

runs!(
    FloppyDrive,
    "io::FloppyDrive",
    "FD-400",
    100 * NS,
    vec![PinSpec::input("to_drives", 10), PinSpec::output("from_drives", 4)]
);

/// A sector being written.
#[derive(Clone, Copy, Debug)]
struct Writing {
    /// When the next bit starts, and the middle of this one if it is 1.
    next: Time,
    middle: Option<Time>,
    /// The byte going out, how many of its bits have, and whether the
    /// zeros before the first are over.
    byte: u8,
    bits: u8,
    asks: bool,
}

/// The MITS 88-DCDD floppy disk controller, for up to 16 drives.
///
/// Pins: `e` (the strobe of a read or a write), `cs` (high selects;
/// unconnected counts as high), `rs` (which of three ports), `rw`
/// (1 = read), `d` (8 bits), `inte` (the processor takes interrupts),
/// `int_n`, and the cable's `to_drives` and `from_drives`.
///
/// The ports are at 08, 09 and 0A in the Altair. All the bits of the first
/// two that are read are true when 0; while no drive is enabled they read
/// FF.
///
/// * 0, written: enables the drive with the address in bits 0 to 3, or, with
///   bit 7, none. Read: a byte to write is wanted (bit 0), the head may move
///   (1), it is on the disk and settled (2), interrupts are on in the
///   processor (5), the head is on track 0 (6), a byte was read (7).
/// * 1, written: step in (bit 0), step out (1), load the head (2), unload it
///   (3), interrupt at each sector (4), or not (5), less current for the
///   head on tracks 43 to 76 (6, which changes nothing here), write this
///   sector (7). Read: the start of a sector (bit 0, for 30 us), and which
///   (1 to 5).
/// * 2: the byte to write, or read.
#[derive(Clone)]
pub struct FloppyController {
    prev_e: Logic,
    /// The drive that is enabled, and since when.
    drive: Option<(u8, Time)>,
    loaded: bool,
    /// When the head is settled, when it may move again after it was
    /// loaded or has written, and when it was last moved.
    settled: Time,
    moves_from: Time,
    stepped: Option<Time>,
    /// The line that moves the head, and until when.
    pulse: (u64, Time),
    interrupts: bool,
    /// The sector under the head, once the hole that marks sector 0 has
    /// passed; when it started; and whether that was as long after the
    /// last hole as a sector takes.
    sector: Option<u8>,
    started: Option<Time>,
    regular: bool,
    marked: bool,
    hole: bool,
    separator: Separator,
    /// The byte coming in and how many of its bits have, from the first 1.
    byte_in: u8,
    bits_in: u8,
    read: u8,
    has_read: bool,
    writing: Option<Writing>,
    to_write: u8,
    wants: bool,
    level: bool,
    /// Until when the head stays on the disk after a write.
    held: Time,
    asked: Time,
    shown: Option<(u64, u64)>,
    irq: Option<bool>,
}

const D: usize = 0;
const RS: usize = 1;
const RW: usize = 2;
const E: usize = 3;
const CS: usize = 4;
const INTE: usize = 5;
const INT: usize = 6;
const CABLE_OUT: usize = 7;
const CABLE_IN: usize = 8;

impl Default for FloppyController {
    fn default() -> FloppyController {
        FloppyController {
            prev_e: Logic::X,
            drive: None,
            loaded: false,
            settled: 0,
            moves_from: 0,
            stepped: None,
            pulse: (0, 0),
            interrupts: false,
            sector: None,
            started: None,
            regular: false,
            marked: false,
            hole: false,
            separator: Separator::default(),
            byte_in: 0,
            bits_in: 0,
            read: 0,
            has_read: false,
            writing: None,
            to_write: 0,
            wants: false,
            level: false,
            held: 0,
            asked: 0,
            shown: None,
            irq: None,
        }
    }
}

impl FloppyController {
    /// Lets go of the drive.
    fn clear(&mut self) {
        *self = FloppyController {
            prev_e: self.prev_e,
            read: self.read,
            level: self.level,
            asked: self.asked,
            shown: self.shown,
            irq: self.irq,
            ..FloppyController::default()
        };
    }

    fn head_ready(&self, now: Time) -> bool {
        self.loaded && now >= self.settled
    }

    fn may_move(&self, now: Time) -> bool {
        let after_step = self
            .stepped
            .is_none_or(|t| now >= t + STEPPED || (t + STEP..t + STEP + STEP_WINDOW).contains(&now));
        self.writing.is_none() && now >= self.moves_from && after_step
    }

    /// Until when the sector just started counts as true.
    fn sector_true(&self, now: Time) -> bool {
        self.head_ready(now)
            && self.sector.is_some()
            && self.started.is_some_and(|start| now < start + SECTOR_TRUE)
    }

    fn status(&self, ctx: &impl Pins, lines: u64) -> u8 {
        if self.drive.is_none() {
            return 0xff;
        }
        let now = ctx.now();
        !(u8::from(self.wants)
            | u8::from(self.may_move(now)) << 1
            | u8::from(self.head_ready(now)) << 2
            | 0x18
            | u8::from(high(ctx, INTE, false)) << 5
            | u8::from(lines & TRACK_0 != 0) << 6
            | u8::from(self.has_read) << 7)
    }

    fn position(&self, now: Time) -> u8 {
        match self.sector {
            Some(sector) if self.head_ready(now) => 0xc0 | sector << 1 | u8::from(!self.sector_true(now)),
            _ => 0xff,
        }
    }

    fn select(&mut self, v: u8, now: Time) {
        if v & 0x80 != 0 {
            self.clear();
        } else if self.drive.is_none_or(|(drive, _)| drive != v & 15) {
            self.clear();
            self.drive = Some((v & 15, now));
        }
    }

    fn control(&mut self, v: u8, now: Time) {
        if self.drive.is_none() {
            return;
        }
        if v & 3 != 0 {
            let line = if v & 1 != 0 { STEP_IN } else { STEP_OUT };
            self.pulse = (line, now + PULSE);
            self.stepped = Some(now);
            self.settled = self.settled.max(now + SETTLE);
        }
        if v & 4 != 0 && !self.loaded {
            self.loaded = true;
            self.settled = now + SETTLE;
            self.moves_from = self.moves_from.max(now + SETTLE);
        }
        if v & 0x10 != 0 {
            self.interrupts = true;
        }
        if v & 0x20 != 0 {
            self.interrupts = false;
        }
        if v & 0x80 != 0 && self.writing.is_none() && self.head_ready(now) && self.sector.is_some() {
            self.writing = Some(Writing { next: now, middle: None, byte: 0, bits: 0, asks: false });
            self.to_write = 0;
            self.has_read = false;
        }
        if v & 8 != 0 {
            self.loaded = false;
        }
    }

    /// A hole passes under its lamp.
    fn hole_passes(&mut self, now: Time) {
        let gap = self.started.map(|start| now - start);
        let regular = gap.is_some_and(|gap| gap >= INDEX_GAP);
        if !regular && self.regular {
            self.marked = true;
            return;
        }
        self.sector = if self.marked { Some(0) } else { self.sector.map(|s| (s + 1) % SECTORS as u8) };
        self.marked = false;
        self.regular = regular;
        self.started = Some(now);
        (self.byte_in, self.bits_in, self.has_read) = (0, 0, false);
        if self.writing.take().is_some() {
            self.wants = false;
            self.held = now + TRIM;
            self.moves_from = self.moves_from.max(now + TRIM);
        }
    }

    /// A bit from the disk.
    fn read_bit(&mut self, bit: bool, now: Time) {
        let reads = self.writing.is_none()
            && self.head_ready(now)
            && self.started.is_some_and(|start| now >= start + READ_DELAY);
        if !reads || self.bits_in == 0 && self.byte_in == 0 && !bit {
            return;
        }
        self.byte_in = self.byte_in << 1 | u8::from(bit);
        self.bits_in += 1;
        if self.bits_in == 8 {
            (self.read, self.has_read) = (self.byte_in, true);
            // Not 0, so that zeros after the first byte count.
            (self.byte_in, self.bits_in) = (0xff, 0);
        }
    }

    /// Sends what is due of the sector being written.
    fn write_bits(&mut self, now: Time) {
        let Some(start) = self.started else { return };
        let Some(w) = &mut self.writing else { return };
        if w.middle.is_some_and(|t| t <= now) {
            w.middle = None;
            self.level = !self.level;
        }
        if w.next > now {
            return;
        }
        if !w.asks && now >= start + WRITE_DELAY {
            // The first byte has as long as any to come.
            (w.asks, w.bits, self.wants) = (true, 0, true);
        } else if w.asks && w.bits == 8 {
            (w.byte, w.bits, self.wants) = (self.to_write, 0, true);
        }
        self.level = !self.level;
        w.middle = (w.byte & 0x80 != 0).then_some(now + HALF);
        w.byte <<= 1;
        w.bits = (w.bits + 1).min(8);
        w.next = now + CELL;
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        ctx.put(D, 8, 0, 0);
        self.run(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let now = ctx.now();
        let lines = ctx.number(CABLE_IN).unwrap_or(0);
        if self.drive.is_some_and(|(_, since)| lines & READY == 0 && now >= since + ANSWER) {
            // No drive, or its door is open.
            self.clear();
        }
        let hole = lines & HOLE_PASSES != 0;
        if hole && !self.hole {
            self.hole_passes(now);
        }
        self.hole = hole;
        if let Some(bit) = self.separator.take(lines & READ_DATA != 0, now) {
            self.read_bit(bit, now);
        }

        let selected = high(ctx, CS, true);
        let read = high(ctx, RW, true);
        let rs = ctx.number(RS).unwrap_or(3);
        match bus_cycle(ctx, &mut self.prev_e, E, selected, read, D) {
            BusCycle::ReadStart => {
                let v = match rs {
                    0 => self.status(ctx, lines),
                    1 => self.position(now),
                    2 => self.read,
                    _ => 0xff,
                };
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                if rs == 2 {
                    self.has_read = false;
                }
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => match rs {
                0 => self.select(v, now),
                1 => self.control(v, now),
                2 => (self.to_write, self.wants) = (v, false),
                _ => {}
            },
            BusCycle::None => {}
        }
        self.write_bits(now);

        let mut out = if self.level { WRITE_DATA } else { 0 };
        if let Some((drive, _)) = self.drive {
            out |= ENABLE | u64::from(drive);
        }
        if now < self.pulse.1 {
            out |= self.pulse.0;
        }
        if self.loaded || self.writing.is_some() || now < self.held {
            out |= LOAD;
        }
        if self.writing.is_some() {
            out |= WRITE;
        }
        drive_changed(ctx, CABLE_OUT, 10, &mut self.shown, out, 0x3ff);
        let interrupt = self.interrupts && self.sector_true(now);
        drive_irq(ctx, INT, &mut self.irq, interrupt);
        let after = |when: bool, t: Time| when.then_some(t);
        let started = self.started.unwrap_or(0);
        wake_at(
            ctx,
            &mut self.asked,
            [
                self.drive.map(|(_, since)| since + ANSWER),
                Some(self.pulse.1),
                Some(self.held),
                after(interrupt, started + SECTOR_TRUE),
                // The head settles while a sector is true.
                after(self.interrupts, self.settled),
                self.writing.map(|w| w.next),
                self.writing.and_then(|w| w.middle),
            ],
        );
    }
}

runs!(
    FloppyController,
    "io::FloppyController",
    "88-DCDD",
    40 * NS,
    vec![
        PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
        PinSpec::sampled("rs", 2),
        PinSpec::sampled("rw", 1),
        PinSpec::input("e", 1),
        PinSpec::sampled("cs", 1),
        PinSpec::sampled("inte", 1),
        PinSpec::output("int_n", 1),
        PinSpec::output("to_drives", 10),
        PinSpec::input("from_drives", 4),
    ]
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use dls_core::{Circuit, NullObserver, PartId, Simulator, Value};

    /// The controller on a bus driven by inputs, and two drives on its
    /// cable. A read or write takes 2 us, as it would the Altair about.
    struct Rig {
        sim: Simulator,
        bus: [PartId; 4],
    }

    impl Rig {
        fn new(disks: [Option<Disk>; 2]) -> Rig {
            let mut c = Circuit::new("t");
            let nets = [("e", 1), ("d", 8), ("rs", 2), ("rw", 1), ("int_n", 1), ("to", 10), ("from", 4)];
            let [e, d, rs, rw, int_n, to, from] = nets.map(|(n, w)| c.add_net(n, w).unwrap());
            for (name, net, w) in [("e", e, 1), ("d", d, 8), ("rs", rs, 2), ("rw", rw, 1)] {
                let start = if name == "d" { Value::z(8) } else { Value::from_u64(w, 0) };
                c.add_part(name, Box::new(Input::new(start)), &[("out", net)]).unwrap();
            }
            let pins = [
                ("e", e),
                ("d", d),
                ("rs", rs),
                ("rw", rw),
                ("int_n", int_n),
                ("to_drives", to),
                ("from_drives", from),
            ];
            c.add_part("controller", Box::new(FloppyController::default()), &pins).unwrap();
            for (i, disk) in disks.into_iter().enumerate() {
                let drive = FloppyDrive::new(i as u8, disk).unwrap();
                c.add_part(format!("drive{i}"), Box::new(drive), &[("to_drives", to), ("from_drives", from)])
                    .unwrap();
            }
            let sim = Simulator::new(c);
            let bus = ["e", "d", "rs", "rw"].map(|n| sim.part(n).unwrap());
            let mut rig = Rig { sim, bus };
            rig.run(US);
            rig
        }

        fn run(&mut self, time: Time) {
            let end = self.sim.now() + time;
            self.sim.run_until(end, &mut NullObserver).unwrap();
        }

        fn cycle(&mut self, port: u64, write: Option<u8>) -> u8 {
            let [e, d, rs, rw] = self.bus;
            self.sim.set_input(rs, Value::from_u64(2, port)).unwrap();
            self.sim.set_input(rw, Value::from_u64(1, write.is_none().into())).unwrap();
            self.sim.set_input(d, write.map_or(Value::z(8), |v| Value::from_u64(8, v.into()))).unwrap();
            self.run(500 * NS);
            self.sim.set_input(e, Value::from_u64(1, 1)).unwrap();
            self.run(500 * NS);
            let v = self.sim.value(self.sim.net("d").unwrap()).to_u64().unwrap_or(0xaa) as u8;
            self.sim.set_input(e, Value::from_u64(1, 0)).unwrap();
            self.run(500 * NS);
            self.sim.set_input(d, Value::z(8)).unwrap();
            self.run(500 * NS);
            v
        }

        fn out(&mut self, port: u64, v: u8) {
            self.cycle(port, Some(v));
        }

        fn read(&mut self, port: u64) -> u8 {
            self.cycle(port, None)
        }

        /// Waits until bit `bit` of the status is true, up to `most`.
        fn wait(&mut self, bit: u8, most: Time) {
            let end = self.sim.now() + most;
            while self.read(0) >> bit & 1 == 1 {
                assert!(self.sim.now() < end, "bit {bit} of the status never comes true");
            }
        }

        /// Waits for the start of `sector`.
        fn find(&mut self, sector: u8) {
            let end = self.sim.now() + SEC / 2;
            while self.read(1) != 0xc0 | sector << 1 {
                assert!(self.sim.now() < end, "sector {sector} never comes");
            }
        }

        /// Reads `sector` of the track the head is on.
        fn read_sector(&mut self, sector: u8) -> Vec<u8> {
            self.find(sector);
            (0..SECTOR)
                .map(|_| {
                    self.wait(7, MS);
                    self.read(2)
                })
                .collect()
        }

        fn write_sector(&mut self, sector: u8, bytes: &[u8]) {
            self.find(sector);
            self.out(1, 0x80);
            for &b in bytes.iter().chain(&[0]) {
                self.wait(0, MS);
                self.out(2, b);
            }
        }

        fn drive(&mut self, i: usize) -> &mut FloppyDrive {
            let id = self.sim.part(&format!("drive{i}")).unwrap();
            self.sim.component_mut(id).and_then(|c| c.downcast_mut::<FloppyDrive>()).unwrap()
        }
    }

    /// A disk whose sectors say which they are.
    fn numbered() -> Disk {
        let mut image = Vec::with_capacity(DISK);
        for track in 0..TRACKS {
            for sector in 0..SECTORS {
                image.extend([0x80 | track as u8, sector as u8, 0, 0xff]);
                image.extend((4..SECTOR).map(|i| (i as u32 * 7 + track + sector) as u8));
            }
        }
        Disk::new(image.into()).unwrap()
    }

    #[test]
    fn a_program_reads_sectors_by_moving_the_head() {
        let disk = numbered();
        let mut rig = Rig::new([Some(disk.clone()), None]);
        assert_eq!((rig.read(0), rig.read(1)), (0xff, 0xff), "no drive is enabled");
        rig.out(0, 0);
        rig.run(10 * US);
        assert_eq!(rig.read(0), 0b1010_0101, "track 0, the head may move, and is not on the disk");
        assert_eq!(rig.read(1), 0xff);
        rig.out(1, 4);
        assert!(rig.read(0) & 2 != 0, "not while it goes down");
        let loaded = rig.sim.now();
        rig.wait(2, 50 * MS);
        assert!((38 * MS..42 * MS).contains(&(rig.sim.now() - loaded)));
        assert_eq!(rig.read_sector(0)[..], disk.sector(0));
        assert_eq!(rig.read_sector(1)[..], disk.sector(1), "in time for the next");
        assert_eq!(rig.read_sector(31)[..], disk.sector(31));
        // In three tracks, as fast as may be.
        for _ in 0..3 {
            rig.wait(1, 50 * MS);
            rig.out(1, 1);
        }
        assert_eq!(rig.drive(0).track(), 3);
        assert_eq!(rig.read(0) & 0x44, 0x44, "not track 0, and the head has to settle");
        rig.wait(2, 50 * MS);
        assert_eq!(rig.read_sector(7)[..], disk.sector(3 * 32 + 7));
        rig.wait(1, 50 * MS);
        rig.out(1, 2);
        assert_eq!(rig.drive(0).track(), 2);
        rig.out(1, 8);
        assert_eq!(rig.read(0) & 4, 4);
        rig.out(0, 0x80);
        assert_eq!(rig.read(0), 0xff);
    }

    #[test]
    fn a_program_writes_a_sector_and_reads_it_back() {
        let first = numbered();
        let mut rig = Rig::new([Some(first.clone()), Some(Disk::blank())]);
        rig.out(0, 1);
        rig.out(1, 4);
        rig.wait(2, 50 * MS);
        let bytes: Vec<u8> = (0..SECTOR).map(|i| if i == 0 { 0x80 } else { (i * 5) as u8 }).collect();
        rig.write_sector(9, &bytes);
        rig.out(1, 8); // The head stays down until the sector is done.
        assert!(rig.read(0) & 2 != 0, "not while it writes");
        rig.run(2 * MS);
        assert_eq!(rig.drive(1).disk().unwrap().sector(9)[..], bytes);
        assert_eq!(rig.drive(1).disk().unwrap().written().len(), 1);
        rig.out(1, 4);
        rig.wait(2, 50 * MS);
        assert_eq!(rig.read_sector(9), bytes);
        // The other disk is as it was, and this one, protected, stays so.
        assert_eq!(rig.drive(0).disk().unwrap(), &first);
        rig.drive(1).disk_mut().unwrap().write_protected = true;
        rig.write_sector(10, &bytes);
        rig.run(2 * MS);
        assert_eq!(rig.drive(1).disk().unwrap().written().len(), 1);
    }

    #[test]
    fn a_drive_without_a_disk_is_not_enabled() {
        let mut rig = Rig::new([Some(numbered()), None]);
        for drive in [1, 5] {
            rig.out(0, drive);
            rig.run(10 * US);
            assert_eq!(rig.read(0), 0xff);
        }
        rig.out(0, 0);
        rig.run(10 * US);
        assert_ne!(rig.read(0), 0xff);
        // Its door is opened.
        rig.drive(0).put(None);
        let id = rig.sim.part("drive0").unwrap();
        rig.sim.wake(id);
        rig.run(10 * US);
        assert_eq!(rig.read(0), 0xff);
    }

    #[test]
    fn it_interrupts_at_each_sector() {
        let mut rig = Rig::new([Some(numbered()), None]);
        let low = |rig: &Rig| rig.sim.value(rig.sim.net("int_n").unwrap()).get(0) == Logic::Zero;
        rig.out(0, 0);
        rig.out(1, 0x14);
        // The program goes on meanwhile: the simulator takes a circuit in
        // which nothing else happens for one that oscillates.
        for _ in 0..250 {
            rig.run(MS);
            rig.read(1);
        }
        let mut starts = 0;
        for _ in 0..1050 {
            let was = low(&rig);
            rig.run(10 * US);
            starts += u32::from(low(&rig) && !was);
        }
        assert_eq!(starts, 2, "in 10.5 ms");
        rig.out(1, 0x20);
        for _ in 0..600 {
            rig.run(10 * US);
            assert!(!low(&rig));
        }
    }

    #[test]
    fn a_disk_gives_and_takes_what_was_written() {
        let mut disk = numbered();
        disk.written.insert(40, vec![7; SECTOR].into());
        let image = disk.to_image();
        assert_eq!(image.len(), DISK);
        assert_eq!(disk.at_first().written_in(&image).as_ref(), Some(disk.written()));
        assert!(disk.written_in(&image[1..]).is_none());
        assert_eq!(Disk::blank().to_image(), vec![0; DISK]);
        assert!(Disk::new(vec![0; LONGEST_IMAGE].into()).is_ok());
        assert!(Disk::new(vec![0; LONGEST_IMAGE + 1].into()).is_err());
    }
}
