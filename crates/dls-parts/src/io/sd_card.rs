//! An SD card in its slot, on an SPI bus.
//!
//! Pins: `cs_n` (low selects), `mosi` (to the card) and `sclk`, in the
//! order of a card's contacts; the slot's two switches, `wp`, high while
//! the card in it is write-protected, and `cd_n`, low while there is one;
//! and `miso` (from the card, let go while it is not selected). Bits go most significant first, taken on rising
//! `sclk` and changed on falling (SPI mode 0; mode 3 works too).
//!
//! The card starts as a real one does: at least 74 clocks with `cs_n`
//! high, then `CMD0`, then `ACMD41` until it is ready, which takes
//! [`START_UP`]. It knows the commands of the SPI mode for finding out
//! what it is and for reading and writing blocks, one or several at a
//! time; other commands, erasing among them, are answered as illegal. It
//! checks the checksums of `CMD0` and `CMD8`, and of everything once
//! `CMD59` asks for it.
//!
//! What a card holds starts as an image, which is never changed: written
//! blocks are kept beside it ([`Card::written`]), so that a copy of a card
//! costs little, whatever its size. The write-protect switch of a real
//! card only tells the circuit, which may write all the same; here the
//! card refuses to.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use dls_core::{Component, EvalContext, Logic, MS, PinSpec, Time, US, Value};

/// Bytes in a block.
pub const BLOCK: usize = 512;

/// Clocks a card needs with `cs_n` high before it takes `CMD0`.
const WARM_UP: u32 = 74;

/// From the first `ACMD41` until the card is ready.
pub const START_UP: Time = 10 * MS;

/// From a read command to its data, and from one block to the next.
const READ_TIME: Time = 100 * US;

/// How long writing a block takes.
const WRITE_TIME: Time = 500 * US;

/// The blocks written to a card, by number.
pub type Blocks = BTreeMap<u32, Arc<[u8]>>;

/// A card, and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// What it held at first. Past its end, zeros.
    image: Arc<[u8]>,
    /// How many blocks it has.
    blocks: u32,
    written: Blocks,
    /// An SDHC card, addressed by block; an older one is by byte.
    high_capacity: bool,
    pub write_protected: bool,
}

impl Card {
    /// A card that holds `image`, and has room for at least `size` bytes.
    pub fn new(image: Arc<[u8]>, size: u64, high_capacity: bool) -> Result<Card, String> {
        // Cards give their size in units of 1024 blocks.
        let unit = 1024 * BLOCK as u64;
        let size = size.max(image.len() as u64).max(1).div_ceil(unit) * unit;
        let (most, kind) = if high_capacity { (32 << 30, "an SDHC") } else { (1 << 30, "an SDSC") };
        if size > most {
            return Err(format!("{kind} card holds up to {} GB", most >> 30));
        }
        let blocks = (size / BLOCK as u64) as u32;
        Ok(Card { image, blocks, written: Blocks::new(), high_capacity, write_protected: false })
    }

    /// How many blocks of [`BLOCK`] bytes it has.
    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    /// What it held at first: shorter than the card if the rest is zeros.
    pub fn image(&self) -> &Arc<[u8]> {
        &self.image
    }

    /// The card as it was before anything was written to it.
    pub fn at_first(&self) -> Card {
        Card { written: Blocks::new(), ..self.clone() }
    }

    /// A card of the same size and kind with nothing on it.
    pub fn blank(&self) -> Card {
        Card { image: Arc::new([]), write_protected: false, ..self.at_first() }
    }

    /// The blocks written since.
    pub fn written(&self) -> &Blocks {
        &self.written
    }

    /// Puts back blocks written before, in place of any there are.
    pub fn set_written(&mut self, written: Blocks) {
        self.written = written;
    }

    /// Whether it is an SDHC card, addressed by block.
    pub fn is_high_capacity(&self) -> bool {
        self.high_capacity
    }

    /// What block `block` holds.
    pub fn read(&self, block: u32) -> [u8; BLOCK] {
        let mut out = [0; BLOCK];
        if let Some(written) = self.written.get(&block) {
            out.copy_from_slice(written);
        } else {
            let start = (block as usize * BLOCK).min(self.image.len());
            let held = &self.image[start..(start + BLOCK).min(self.image.len())];
            out[..held.len()].copy_from_slice(held);
        }
        out
    }

    /// The card-specific data register: its size, above all.
    fn csd(&self) -> [u8; 16] {
        let mut r = if self.high_capacity {
            let size = self.blocks / 1024 - 1;
            let [_, a, b, c] = size.to_be_bytes();
            [0x40, 0x0e, 0, 0x32, 0x5b, 0x59, 0, a, b, c, 0x7f, 0x80, 0x0a, 0x40, 0, 0]
        } else {
            // Units of 512 blocks.
            let size = self.blocks / 512 - 1;
            let (a, b, c) = (0x80 | (size >> 10) as u8, (size >> 2) as u8, (size << 6) as u8 | 0x2d);
            [0, 0x26, 0, 0x32, 0x5f, 0x59, a, b, c, 0xb7, 0xff, 0x9f, 0x16, 0x40, 0, 0]
        };
        r[15] = crc7(&r[..15]);
        r
    }

    /// The card identification register.
    fn cid(&self) -> [u8; 16] {
        let mut r = *b"\0DLSDSIM\x10\0\0\0\x01\x01\x9c\0";
        r[15] = crc7(&r[..15]);
        r
    }
}

/// The checksum of a command or a register, with its end bit.
fn crc7(bytes: &[u8]) -> u8 {
    let crc = bytes.iter().fold(0u8, |crc, &byte| {
        (0..8).fold(crc ^ byte, |crc, _| if crc & 0x80 != 0 { crc << 1 ^ 0x12 } else { crc << 1 })
    });
    crc | 1
}

/// The checksum of a block (CRC-16, XMODEM).
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(
            crc ^ u16::from(byte) << 8,
            |crc, _| {
                if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 }
            },
        )
    })
}

// Bits of the first response byte.
const IDLE: u8 = 0x01;
const ILLEGAL: u8 = 0x04;
const BAD_CRC: u8 = 0x08;
const BAD_ADDRESS: u8 = 0x20;
const BAD_PARAMETER: u8 = 0x40;

/// Where a block starts, and where a run of written blocks ends.
const START: u8 = 0xfe;
const START_OF_SEVERAL: u8 = 0xfc;
const STOP: u8 = 0xfd;

/// How far a card has started.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// Not in SPI mode yet: it only takes `CMD0`.
    Asleep,
    /// It was asked to start by `ACMD41`, if at all, and is ready then.
    Idle(Option<Time>),
    Ready,
}

/// What a card is doing, besides taking commands and answering them.
#[derive(Clone, Debug, PartialEq)]
enum Doing {
    Nothing,
    /// Reading `block`, there at `at`; `on`, and then the ones after it.
    Reading {
        block: u32,
        at: Time,
        on: bool,
    },
    /// Waiting for the start of the data for `block`.
    Awaiting {
        block: u32,
        on: bool,
    },
    /// Taking the data for `block`, and its checksum.
    Taking {
        block: u32,
        on: bool,
        data: Vec<u8>,
    },
}

/// An SD card's slot, with a card in it or not.
#[derive(Clone)]
pub struct SdCard {
    card: Option<Card>,
    stage: Stage,
    doing: Doing,
    /// Clocks it had with `cs_n` high.
    warm_up: u32,
    /// It checks checksums.
    checks: bool,
    /// The last command was `CMD55`: the next is one of the `ACMD`s.
    application: bool,
    /// The command coming in.
    command: Vec<u8>,
    /// What it sends next.
    answers: VecDeque<u8>,
    /// Until when it is writing.
    busy: Time,
    /// Tried to write while write-protected, for `CMD13`.
    refused: bool,
    /// The byte coming in and how many bits of it have; the one going out.
    byte_in: u8,
    bits: u8,
    byte_out: u8,
    miso: Logic,
    sclk: Logic,
    selected: bool,
}

const CS: usize = 0;
const MOSI: usize = 1;
const SCLK: usize = 2;
const WP: usize = 3;
const CD: usize = 4;
const MISO: usize = 5;

impl SdCard {
    /// A slot with `card` in it.
    pub fn new(card: Card) -> SdCard {
        SdCard { card: Some(card), ..SdCard::empty() }
    }

    /// An empty slot.
    pub fn empty() -> SdCard {
        SdCard {
            card: None,
            stage: Stage::Asleep,
            doing: Doing::Nothing,
            warm_up: 0,
            checks: false,
            application: false,
            command: Vec::new(),
            answers: VecDeque::new(),
            busy: 0,
            refused: false,
            byte_in: 0,
            bits: 0,
            byte_out: 0xff,
            miso: Logic::One,
            sclk: Logic::X,
            selected: false,
        }
    }

    /// The card in the slot.
    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    pub fn card_mut(&mut self) -> Option<&mut Card> {
        self.card.as_mut()
    }

    /// Puts `card` in, not started, or with `None` leaves the slot empty,
    /// and gives back the card that was there. Wake the part afterwards.
    pub fn put(&mut self, card: Option<Card>) -> Option<Card> {
        std::mem::replace(self, SdCard { card, sclk: self.sclk, ..SdCard::empty() }).card
    }

    /// Whether the card is still starting, for the first response byte.
    fn idle(&self) -> u8 {
        if self.stage == Stage::Ready { 0 } else { IDLE }
    }

    /// Takes in `byte` at `now` and gives the one to send next.
    fn exchange(&mut self, byte: u8, now: Time) -> u8 {
        if self.card.is_none() {
            return 0xff;
        }
        if now >= self.busy {
            self.take(byte, now);
        }
        self.next(now)
    }

    fn take(&mut self, byte: u8, now: Time) {
        match &mut self.doing {
            Doing::Awaiting { block, on } => {
                let (block, on) = (*block, *on);
                if byte == if on { START_OF_SEVERAL } else { START } {
                    self.doing = Doing::Taking { block, on, data: Vec::with_capacity(BLOCK + 2) };
                } else if on && byte == STOP {
                    self.doing = Doing::Nothing;
                    self.answers.push_back(0xff);
                    self.busy = now + WRITE_TIME;
                }
            }
            Doing::Taking { block, on, data } => {
                data.push(byte);
                if data.len() == BLOCK + 2 {
                    let (block, on, data) = (*block, *on, std::mem::take(data));
                    let answer = self.write(block, &data);
                    self.answers.push_back(answer);
                    if answer == 0x05 {
                        self.busy = now + WRITE_TIME;
                    }
                    self.doing = if on { Doing::Awaiting { block: block + 1, on } } else { Doing::Nothing };
                }
            }
            Doing::Nothing | Doing::Reading { .. } => {
                if self.command.is_empty() && byte & 0xc0 != 0x40 {
                    return;
                }
                self.command.push(byte);
                if self.command.len() == 6 {
                    let command = std::mem::take(&mut self.command);
                    self.run(&command, now);
                }
            }
        }
    }

    /// Writes `data`, a block and its checksum; gives the data response.
    fn write(&mut self, block: u32, data: &[u8]) -> u8 {
        let (data, sum) = data.split_at(BLOCK);
        if self.checks && crc16(data).to_be_bytes() != sum {
            return 0x0b;
        }
        match &mut self.card {
            Some(card) if card.write_protected => {
                self.refused = true;
                0x0d
            }
            Some(card) if block < card.blocks => {
                card.written.insert(block, data.into());
                0x05
            }
            _ => 0x0d,
        }
    }

    /// The next byte to send.
    fn next(&mut self, now: Time) -> u8 {
        if let Some(byte) = self.answers.pop_front() {
            return byte;
        }
        if now < self.busy {
            return 0;
        }
        let (Doing::Reading { block, at, on }, Some(card)) = (&self.doing, &self.card) else { return 0xff };
        if now < *at {
            return 0xff;
        }
        let (block, on) = (*block, *on);
        if block >= card.blocks {
            // Read past the end: an error token.
            self.doing = Doing::Nothing;
            return 0x08;
        }
        let data = card.read(block);
        self.send(&data);
        self.doing = if on { Doing::Reading { block: block + 1, at: now, on } } else { Doing::Nothing };
        START
    }

    /// Queues a block's data and checksum.
    fn send(&mut self, data: &[u8]) {
        self.answers.extend(data);
        self.answers.extend(crc16(data).to_be_bytes());
    }

    /// Does `command`: its number, argument and checksum.
    fn run(&mut self, command: &[u8], now: Time) {
        let number = command[0] & 0x3f;
        let argument = u32::from_be_bytes([command[1], command[2], command[3], command[4]]);
        let good = crc7(&command[..5]) == command[5];
        if self.stage == Stage::Asleep {
            if number != 0 || !good || self.warm_up < WARM_UP {
                return; // As a card not in SPI mode, it does not answer.
            }
            self.stage = Stage::Idle(None);
        }
        if let Stage::Idle(Some(at)) = self.stage
            && now >= at
        {
            self.stage = Stage::Ready;
        }
        let application = std::mem::take(&mut self.application);
        // Reading on only ends with CMD12, and whatever was still to be
        // sent is dropped, after a byte that means nothing.
        self.answers.clear();
        self.answers.push_back(0xff);
        if !good && (self.checks || number == 8) {
            let answer = self.idle() | BAD_CRC;
            self.answers.push_back(answer);
            return;
        }
        let Some(card) = &self.card else { return };
        let (high_capacity, blocks) = (card.high_capacity, card.blocks);
        let ready = self.stage == Stage::Ready;
        match (application, number) {
            (_, 0) => {
                self.stage = Stage::Idle(None);
                self.doing = Doing::Nothing;
                self.checks = false;
                self.answers.push_back(IDLE);
            }
            (_, 8) => {
                let answer = self.idle();
                // It works at this voltage, and sends the pattern back.
                self.answers.extend([answer, 0, 0, 1, argument as u8]);
            }
            (true, 41) | (false, 1) => {
                // A high-capacity card waits for one that knows of them.
                let known = !high_capacity || number == 1 || argument & 1 << 30 != 0;
                if known && self.stage == Stage::Idle(None) {
                    self.stage = Stage::Idle(Some(now + START_UP));
                }
                self.answers.push_back(self.idle());
            }
            (_, 55) => {
                self.application = true;
                self.answers.push_back(self.idle());
            }
            (_, 58) => {
                let power = if ready { 0x80 | if high_capacity { 0x40 } else { 0 } } else { 0 };
                self.answers.extend([self.idle(), power, 0xff, 0x80, 0]);
            }
            (_, 59) => {
                self.checks = argument & 1 != 0;
                self.answers.push_back(self.idle());
            }
            _ if !ready => self.answers.push_back(IDLE | ILLEGAL),
            (false, 9 | 10) => {
                let register = if number == 9 { card.csd() } else { card.cid() };
                self.answers.extend([0, 0xff, START]);
                self.send(&register);
            }
            (_, 12) => {
                self.doing = Doing::Nothing;
                self.answers.push_back(0);
            }
            (_, 13) => {
                let refused = std::mem::take(&mut self.refused);
                self.answers.extend([0, if refused { 0x20 } else { 0 }]);
            }
            (_, 16) => {
                let answer = if argument as usize == BLOCK { 0 } else { BAD_PARAMETER };
                self.answers.push_back(answer);
            }
            // How many blocks a run of writes will have: a hint.
            (true, 23) => self.answers.push_back(0),
            (_, 17 | 18 | 24 | 25) => {
                let size = BLOCK as u32;
                let block = if high_capacity { argument } else { argument / size };
                let answer = if !high_capacity && !argument.is_multiple_of(size) {
                    BAD_ADDRESS
                } else if block >= blocks {
                    BAD_PARAMETER
                } else {
                    let on = matches!(number, 18 | 25);
                    self.doing = if number < 24 {
                        Doing::Reading { block, at: now + READ_TIME, on }
                    } else {
                        Doing::Awaiting { block, on }
                    };
                    0
                };
                self.answers.push_back(answer);
            }
            _ => self.answers.push_back(ILLEGAL),
        }
    }

    /// `cs_n` went high: what was under way is over, but for writing.
    fn deselect(&mut self) {
        self.doing = Doing::Nothing;
        self.command.clear();
        self.answers.clear();
        self.bits = 0;
        self.byte_out = 0xff;
        self.miso = Logic::One;
    }
}

impl Component for SdCard {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "sd_card"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("cs_n", 1),
            PinSpec::sampled("mosi", 1),
            PinSpec::input("sclk", 1),
            PinSpec::output("wp", 1),
            PinSpec::output("cd_n", 1),
            PinSpec::output("miso", 1),
        ]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let sclk = ctx.input(SCLK).get(0);
        let (rose, fell) =
            (self.sclk == Logic::Zero && sclk == Logic::One, self.sclk == Logic::One && sclk == Logic::Zero);
        self.sclk = sclk;
        let selected = ctx.input(CS).get(0) == Logic::Zero;
        if self.selected && !selected {
            self.deselect();
        }
        if selected {
            if !self.selected {
                self.byte_out = if ctx.now() < self.busy { 0 } else { 0xff };
                self.miso = Logic::from(self.byte_out & 0x80 != 0);
            }
            if rose {
                // A floating line is pulled high.
                let bit = ctx.input(MOSI).get(0) != Logic::Zero;
                self.byte_in = self.byte_in << 1 | u8::from(bit);
                self.bits += 1;
                if self.bits == 8 {
                    self.bits = 0;
                    self.byte_out = self.exchange(self.byte_in, ctx.now());
                }
            } else if fell {
                self.miso = Logic::from(self.byte_out >> (7 - self.bits) & 1 == 1);
            }
        } else if rose {
            self.warm_up = self.warm_up.saturating_add(1);
        }
        self.selected = selected;
        let driving = selected && self.card.is_some();
        ctx.drive(MISO, if driving { Value::bit(self.miso) } else { Value::z(1) });
        ctx.drive(CD, Value::from_u64(1, self.card.is_none().into()));
        let protected = self.card.as_ref().is_some_and(|c| c.write_protected);
        ctx.drive(WP, Value::from_u64(1, protected.into()));
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    /// A card with a count in each block, on a bus.
    struct Bus(Bench);

    impl Bus {
        fn new(high_capacity: bool) -> Bus {
            let image: Vec<u8> = (0..8 * BLOCK).map(|i| (i / BLOCK * 16 + i % 16) as u8).collect();
            let card = Card::new(image.into(), 1 << 20, high_capacity).unwrap();
            let mut b = Bench::new(SdCard::new(card), &[]);
            b.set(&[("cs_n", "1"), ("mosi", "1")]);
            Bus(b)
        }

        fn byte(&mut self, out: u8) -> u8 {
            let mut read = 0;
            for i in (0..8).rev() {
                self.0.set(&[("mosi", if out >> i & 1 == 1 { "1" } else { "0" })]);
                read = read << 1 | u8::from(self.0.get("miso") != "0");
                self.0.clock("sclk");
            }
            read
        }

        fn bytes<const N: usize>(&mut self) -> [u8; N] {
            std::array::from_fn(|_| self.byte(0xff))
        }

        /// The first byte that is not `skip`.
        fn after(&mut self, skip: u8) -> u8 {
            (0..2000).map(|_| self.byte(0xff)).find(|&b| b != skip).unwrap_or(skip)
        }

        fn select(&mut self, on: bool) {
            self.0.set(&[("cs_n", if on { "0" } else { "1" })]);
        }

        /// Sends a command and gives the first byte of the answer.
        fn command(&mut self, number: u8, argument: u32) -> u8 {
            let mut c = vec![0x40 | number];
            c.extend(argument.to_be_bytes());
            c.push(crc7(&c));
            for byte in c {
                self.byte(byte);
            }
            (0..8).map(|_| self.byte(0xff)).find(|b| b & 0x80 == 0).unwrap_or(0xff)
        }

        fn started(high_capacity: bool) -> Bus {
            let mut b = Bus::new(high_capacity);
            b.bytes::<10>();
            b.select(true);
            assert_eq!(b.command(0, 0), 1);
            assert_eq!(b.command(8, 0x1aa), 1);
            assert_eq!(b.bytes(), [0, 0, 1, 0xaa]);
            let start = b.0.sim.now();
            let mut last = 1;
            while last == 1 {
                assert!(b.command(55, 0) <= 1);
                last = b.command(41, 1 << 30);
            }
            assert_eq!(last, 0);
            assert!(b.0.sim.now() - start >= START_UP);
            b
        }

        fn block(&mut self) -> Vec<u8> {
            assert_eq!(self.after(0xff), START);
            let data: Vec<u8> = (0..BLOCK).map(|_| self.byte(0xff)).collect();
            assert_eq!(self.bytes(), crc16(&data).to_be_bytes());
            data
        }

        fn send(&mut self, token: u8, data: u8) -> u8 {
            self.byte(token);
            for _ in 0..BLOCK {
                self.byte(data);
            }
            self.bytes::<2>();
            self.byte(0xff) & 0x1f
        }

        fn card(&mut self) -> &Card {
            self.0.part::<SdCard>().card().unwrap()
        }
    }

    #[test]
    fn checksums_are_the_ones_in_the_specification() {
        assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0x95);
        assert_eq!(crc7(&[0x48, 0, 0, 1, 0xaa]), 0x87);
        assert_eq!(crc16(&[0xff; 512]), 0x7fa1);
        assert_eq!(crc16(b"123456789"), 0x31c3);
    }

    #[test]
    fn it_does_not_answer_until_it_had_its_clocks() {
        let mut b = Bus::new(true);
        b.bytes::<9>(); // 72 clocks.
        b.select(true);
        assert_eq!(b.command(0, 0), 0xff);
        b.select(false);
        b.bytes::<1>();
        b.select(true);
        assert_eq!(b.command(17, 0), 0xff, "nor to anything but CMD0");
        assert_eq!(b.command(0, 0), 1);
        assert_eq!(b.command(17, 0), IDLE | ILLEGAL, "nor reads until it is ready");
    }

    #[test]
    fn it_reads_blocks_one_and_several_at_a_time() {
        let mut b = Bus::started(true);
        assert_eq!(b.command(58, 0), 0);
        assert_eq!(b.bytes(), [0xc0, 0xff, 0x80, 0], "a high-capacity card");
        assert_eq!(b.command(17, 3), 0);
        let data = b.block();
        assert_eq!(data[..3], [0x30, 0x31, 0x32]);
        assert_eq!(b.bytes(), [0xff; 4]);

        assert_eq!(b.command(18, 6), 0);
        assert_eq!([b.block()[0], b.block()[0], b.block()[0]], [0x60, 0x70, 0], "and past the image");
        assert_eq!(b.command(12, 0), 0);
        assert_eq!(b.bytes(), [0xff; 4]);
        assert_eq!(b.command(17, 2048), BAD_PARAMETER, "past the end");
        assert_eq!(b.command(5, 0), ILLEGAL);
    }

    #[test]
    fn it_writes_blocks_beside_its_image() {
        let mut b = Bus::started(true);
        assert_eq!(b.command(24, 2), 0);
        assert_eq!(b.send(START, 0x5a), 0x05);
        assert_eq!(b.byte(0xff), 0, "busy");
        assert_eq!(b.after(0), 0xff);
        assert_eq!(b.command(25, 9), 0);
        for data in [1, 2] {
            assert_eq!(b.send(START_OF_SEVERAL, data), 0x05);
            assert_eq!(b.after(0), 0xff);
        }
        b.byte(STOP);
        b.byte(0xff);
        assert_eq!(b.after(0), 0xff);
        assert_eq!(b.command(17, 2), 0);
        assert_eq!(b.block(), [0x5a; BLOCK]);
        let card = b.card();
        assert_eq!(card.written().keys().copied().collect::<Vec<_>>(), [2, 9, 10]);
        assert_eq!(card.read(10), [2; BLOCK]);
        assert_eq!(card.image()[2 * BLOCK], 0x20, "as it was");
    }

    #[test]
    fn a_write_protected_card_refuses() {
        let mut b = Bus::started(true);
        let part = b.0.sim.part("dut").unwrap();
        let slot = b.0.sim.component_mut(part).unwrap().downcast_mut::<SdCard>().unwrap();
        slot.card_mut().unwrap().write_protected = true;
        assert_eq!(b.command(24, 2), 0);
        assert_eq!(b.send(START, 0x5a), 0x0d);
        assert_eq!(b.0.get("wp"), "1");
        assert_eq!(b.command(13, 0), 0);
        assert_eq!(b.byte(0xff), 0x20);
        assert!(b.card().written().is_empty());
    }

    #[test]
    fn an_older_card_is_addressed_by_byte() {
        let mut b = Bus::started(false);
        assert_eq!(b.command(58, 0), 0);
        assert_eq!(b.bytes::<4>()[0], 0x80);
        assert_eq!(b.command(17, 3 * 512), 0);
        assert_eq!(b.block()[0], 0x30);
        assert_eq!(b.command(17, 3), BAD_ADDRESS);
    }

    #[test]
    fn it_says_how_big_it_is() {
        let card = |size, high| Card::new(Arc::from([]), size, high).unwrap();
        let size = |r: [u8; 16]| match r[0] >> 6 {
            1 => (u32::from_be_bytes([0, r[7] & 0x3f, r[8], r[9]]) + 1) * 1024,
            _ => {
                let c = u32::from(r[6] & 3) << 10 | u32::from(r[7]) << 2 | u32::from(r[8] >> 6);
                let mult = (r[9] & 3) << 1 | r[10] >> 7;
                (c + 1) << (mult + 2) << (r[5] & 15) >> 9
            }
        };
        for (bytes, high) in [(1, true), (8 << 20, true), (4 << 30, true), (1, false), (1 << 30, false)] {
            let card = card(bytes, high);
            assert_eq!(size(card.csd()), card.blocks(), "{bytes} bytes");
        }
        assert!(Card::new(Arc::from([]), 2 << 30, false).is_err());
        let mut b = Bus::started(true);
        assert_eq!(b.command(9, 0), 0);
        assert_eq!(b.after(0xff), START);
        let csd = b.bytes::<16>();
        assert_eq!(size(csd), 2048);
        assert_eq!(crc7(&csd[..15]), csd[15]);
    }

    #[test]
    fn a_card_can_be_taken_out_and_another_put_in() {
        let mut b = Bus::started(true);
        let part = b.0.sim.part("dut").unwrap();
        let slot = |b: &mut Bus, change: &dyn Fn(&mut SdCard)| {
            change(b.0.sim.component_mut(part).unwrap().downcast_mut::<SdCard>().unwrap());
            b.0.sim.wake(part);
            b.0.run(US);
        };
        assert_eq!(b.0.get("cd_n"), "0");
        slot(&mut b, &|s| assert!(s.put(None).is_some()));
        assert_eq!((b.0.get("cd_n"), b.0.get("miso")), ("1".into(), "z".into()));
        assert_eq!(b.command(17, 0), 0xff);
        slot(&mut b, &|s| {
            s.put(Some(Card::new(Arc::from([7; BLOCK]), 0, true).unwrap()));
        });
        assert_eq!(b.0.get("cd_n"), "0");
        assert_eq!(b.command(17, 0), 0xff, "it has to be started first");
        assert_eq!(b.card().read(0), [7; BLOCK]);
    }

    /// With checking on, a damaged command and damaged data are refused.
    #[test]
    fn it_checks_checksums_when_asked() {
        let mut b = Bus::started(true);
        assert_eq!(b.command(59, 1), 0);
        for byte in [0x51, 0, 0, 0, 0, 1] {
            b.byte(byte);
        }
        assert_eq!(b.after(0xff), BAD_CRC);
        assert_eq!(b.command(24, 2), 0);
        assert_eq!(b.send(START, 0), 0x0b);
    }
}
