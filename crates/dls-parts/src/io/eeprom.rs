//! The 24C series of I2C EEPROMs. See [`Eeprom24`].

use dls_core::{BitCode, Component, EvalContext, PinBits, PinSpec, Time};

use super::bus::{Bits, Pins, drive_irq, high};
use super::i2c::{I2cDevice, I2cSlave};
use crate::memory::Cells;

const SCL: usize = 0;
const SDA: usize = 1;
const A: usize = 2;
const WP: usize = 5;

/// The memory, apart from its bus.
#[derive(Clone)]
struct Memory {
    cells: Cells,
    /// How many bits its addresses have.
    bits: u32,
    write_time: Time,
    /// What its address pins say, and whether it is write-protected.
    pins: u8,
    protected: bool,
    now: Time,
    /// Until when it writes, and does not answer.
    busy: Time,
    address: usize,
    /// How many bytes of the word address are still to come.
    expects: u8,
    /// The bytes to be written once the transfer stops.
    page: Vec<(usize, u8)>,
}

impl Memory {
    /// The bits of the word address that come with the device address: a
    /// small EEPROM takes only one byte of it.
    fn block_bits(&self) -> u32 {
        if self.bits > 11 { 0 } else { self.bits.saturating_sub(8) }
    }

    /// How many bytes are written at once.
    fn page_size(&self) -> usize {
        match self.bits {
            ..=8 => 8,
            9..=11 => 16,
            12 | 13 => 32,
            14 | 15 => 64,
            _ => 128,
        }
    }
}

impl I2cDevice for Memory {
    fn selects(&mut self, address: u8, _: u8) -> bool {
        let block = (1 << self.block_bits()) - 1;
        if self.now < self.busy || address >> 3 != 0b1010 || (address ^ self.pins) & 7 & !block != 0 {
            return false;
        }
        if block != 0 {
            self.address = self.address & 0xff | ((address & block) as usize) << 8;
        }
        true
    }

    fn start(&mut self) {
        self.expects = if self.bits > 11 { 2 } else { 1 };
        self.page.clear();
    }

    fn write(&mut self, byte: u8) {
        if self.expects > 0 {
            self.expects -= 1;
            // The upper byte first, if there are two. A block's stays.
            let shift = 8 * self.expects;
            self.address = self.address & !(0xff << shift) | (byte as usize) << shift;
            self.address &= self.cells.len() - 1;
            return;
        }
        self.page.push((self.address, byte));
        // It goes round within the page.
        let within = self.page_size() - 1;
        self.address = self.address & !within | (self.address + 1) & within;
    }

    fn read(&mut self) -> u8 {
        let byte = self.cells.word(self.address) as u8;
        self.address = (self.address + 1) & (self.cells.len() - 1);
        byte
    }

    fn stop(&mut self) {
        if self.page.is_empty() {
            return;
        }
        let page = std::mem::take(&mut self.page);
        if !self.protected {
            for (address, byte) in page {
                self.cells.set(address, Some(byte.into()));
            }
            self.busy = self.now + self.write_time;
        }
    }
}

/// An EEPROM of the 24C series, from 128 bytes to 64K.
///
/// Pins: `scl`, `sda` (open drain: the bus needs a pull-up), `a0` to
/// `a2`, the lower part of its I2C address 1010xxx, and `wp`, which
/// protects it while high. Those four are low if left open.
///
/// The 24C04, 24C08 and 24C16 take the upper bits of the word address in
/// place of 1, 2 or 3 of the address pins. Bytes written in one transfer go
/// round within a page, and are written as it stops: for the write time the
/// EEPROM does not answer then. A new one is all ones.
#[derive(Clone)]
pub struct Eeprom24 {
    slave: I2cSlave,
    memory: Memory,
    pulls: Option<bool>,
}

impl Eeprom24 {
    /// With 2 to the power of `bits` bytes, which are `image` and then ones.
    pub fn new(bits: u32, image: &[u64], write_time: Time) -> Result<Eeprom24, String> {
        if !(7..=16).contains(&bits) {
            return Err("a 24C EEPROM has 128 bytes to 64K".into());
        }
        let mut cells = Cells::new(bits, 8, false);
        for address in 0..cells.len() {
            cells.set(address, Some(0xff));
        }
        cells.load(image)?;
        let memory = Memory {
            cells,
            bits,
            write_time,
            pins: 0,
            protected: false,
            now: 0,
            busy: 0,
            address: 0,
            expects: 0,
            page: Vec::new(),
        };
        Ok(Eeprom24 { slave: I2cSlave::new(0b1010000), memory, pulls: None })
    }

    /// The word that is read or written next.
    pub(crate) fn address(&self) -> usize {
        self.memory.address & (self.memory.cells.len() - 1)
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.memory.cells
    }

    pub(crate) fn cells_mut(&mut self) -> &mut Cells {
        &mut self.memory.cells
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        self.memory.now = ctx.now();
        self.memory.pins = (0..3).fold(0, |pins, n| pins | (high(ctx, A + n, false) as u8) << n);
        self.memory.protected = high(ctx, WP, false);
        let pulls = self.slave.step(ctx.level(SCL), ctx.level(SDA), &mut self.memory);
        drive_irq(ctx, SDA, &mut self.pulls, pulls);
    }
}

impl Component for Eeprom24 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Eeprom24");

    fn type_name(&self) -> &'static str {
        "24c"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::input("scl", 1), PinSpec::inout("sda", 1)];
        pins.extend(["a0", "a1", "a2", "wp"].map(|p| PinSpec::sampled(p, 1)));
        pins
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

impl BitCode for Eeprom24 {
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
    use super::super::rig::{Rig, STEP};
    use super::*;

    const WRITE: Time = 200 * STEP;

    fn rig(bits: u32) -> Rig {
        let image: Vec<u64> = (0..64).map(|n| n * 3).collect();
        Rig::new(move || Box::new(Eeprom24::new(bits, &image, WRITE).unwrap()))
    }

    /// Writes `bytes` to the device at `address`, and whether each was
    /// acknowledged.
    fn send(rig: &mut Rig, address: u8, bytes: &[u8]) -> Vec<bool> {
        let mut wires = Wires(rig);
        wires.start();
        let mut heard = vec![wires.write(address << 1)];
        heard.extend(bytes.iter().map(|&b| wires.write(b)));
        wires.stop();
        heard
    }

    /// Reads `n` bytes from where it is.
    fn receive(rig: &mut Rig, address: u8, n: usize) -> Vec<u8> {
        let mut wires = Wires(rig);
        wires.start();
        assert!(wires.write(address << 1 | 1));
        let bytes = (1..=n).map(|i| wires.read(i < n)).collect();
        wires.stop();
        bytes
    }

    /// Reads `n` bytes from the word address `at`.
    fn read_at(rig: &mut Rig, address: u8, at: &[u8], n: usize) -> Vec<u8> {
        let mut wires = Wires(rig);
        wires.start();
        assert!(wires.write(address << 1));
        assert!(at.iter().all(|&b| wires.write(b)));
        // A repeated start.
        receive(rig, address, n)
    }

    #[test]
    fn a_small_one_reads_and_writes() {
        let mut rig = rig(8);
        rig.set("a0", 1).set("a2", 1);
        assert_eq!(send(&mut rig, 0x50, &[0]), [false, false], "another one's address");
        assert_eq!(read_at(&mut rig, 0x55, &[2], 3), [6, 9, 12]);
        assert_eq!(receive(&mut rig, 0x55, 2), [15, 18], "it goes on from there");
        assert_eq!(read_at(&mut rig, 0x55, &[0xff], 2), [0xff, 0], "and round");
        // A page is eight bytes.
        assert_eq!(send(&mut rig, 0x55, &[0x16, 1, 2, 3]), [true; 5]);
        assert_eq!(send(&mut rig, 0x55, &[]), [false], "it is writing");
        rig.wait(WRITE);
        assert_eq!(read_at(&mut rig, 0x55, &[0x15], 4), [63, 1, 2, 72]);
        assert_eq!(read_at(&mut rig, 0x55, &[0x10], 1), [3]);
    }

    #[test]
    fn a_large_one_has_two_bytes_of_address() {
        let mut rig = rig(15);
        assert_eq!(read_at(&mut rig, 0x50, &[0, 5], 2), [15, 18]);
        let mut bytes = vec![0x12, 0x3f];
        bytes.extend([7, 8, 9]);
        send(&mut rig, 0x50, &bytes);
        rig.wait(WRITE);
        assert_eq!(read_at(&mut rig, 0x50, &[0x12, 0x3f], 2), [7, 0xff]);
        assert_eq!(read_at(&mut rig, 0x50, &[0x12, 0x00], 3), [8, 9, 0xff]);
        // One bit too many is left out.
        assert_eq!(read_at(&mut rig, 0x50, &[0x92, 0x00], 1), [8]);
    }

    #[test]
    fn one_of_2k_has_eight_addresses() {
        let mut rig = rig(11);
        rig.set("a0", 1).set("a1", 1).set("a2", 1);
        send(&mut rig, 0x53, &[0x10, 0x42]);
        rig.wait(WRITE);
        assert_eq!(read_at(&mut rig, 0x53, &[0x10], 1), [0x42]);
        assert_eq!(read_at(&mut rig, 0x50, &[0x10], 1), [48]);
        // A sequential read goes through all of it.
        assert_eq!(read_at(&mut rig, 0x57, &[0xff], 2), [0xff, 0]);
    }

    #[test]
    fn it_can_be_protected_and_a_write_needs_its_stop() {
        let mut rig = rig(8);
        rig.set("wp", 1);
        assert_eq!(send(&mut rig, 0x50, &[1, 0xaa]), [true; 3]);
        rig.set("wp", 0);
        assert_eq!(read_at(&mut rig, 0x50, &[1], 1), [3]);
        let mut wires = Wires(&mut rig);
        wires.start();
        wires.write(0xa0);
        wires.write(1);
        wires.write(0xbb);
        assert_eq!(read_at(&mut rig, 0x50, &[1], 1), [3], "started over");
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig(8).random(0x24c2, 40_000, &[]);
        rig(15).random(0x24c8, 40_000, &[]);
    }
}
