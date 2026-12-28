//! The device side of an I2C bus, for parts that sit on one.
//!
//! [`I2cSlave`] follows `scl` and `sda` as the controller drives them and
//! says when to pull `sda` low. It answers to one 7-bit address; bytes
//! written to it, and bytes the controller reads, go through an
//! [`I2cDevice`]. Both lines are open drain: the bus needs a pull-up.

use dls_core::Logic;

/// What sits behind an I2C address.
pub trait I2cDevice {
    /// Whether it answers to `address`, given the one it was made with.
    fn selects(&mut self, address: u8, own: u8) -> bool {
        address == own
    }
    /// A controller started a transfer to this address.
    fn start(&mut self) {}
    /// A byte the controller wrote.
    fn write(&mut self, byte: u8);
    /// The next byte the controller reads.
    fn read(&mut self) -> u8;
    /// The controller has stopped a transfer in which it wrote.
    fn stop(&mut self) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Not addressed: waiting for a start.
    Idle,
    /// Taking in a byte, most significant bit first.
    Receive { byte: u8, bits: u8, address: bool },
    /// Pulling `sda` low for the acknowledge clock.
    Ack { then_read: bool },
    /// Sending a byte; `bits` already put on `sda`.
    Send { byte: u8, bits: u8 },
    /// Letting the controller acknowledge.
    ControllerAck,
}

/// The bus state machine of one I2C device.
#[derive(Clone, Debug)]
pub struct I2cSlave {
    address: u8,
    phase: Phase,
    scl: Logic,
    sda: Logic,
    /// True while this device pulls `sda` low.
    pulling: bool,
}

impl I2cSlave {
    pub fn new(address: u8) -> I2cSlave {
        I2cSlave { address, phase: Phase::Idle, scl: Logic::One, sda: Logic::One, pulling: false }
    }

    /// Follows the bus lines as they are now. Returns true if `sda` should
    /// be pulled low, false to let it go.
    pub fn step(&mut self, scl: Logic, sda: Logic, device: &mut dyn I2cDevice) -> bool {
        // An unknown level counts as high, as on a pulled-up bus.
        let scl = if scl == Logic::Zero { Logic::Zero } else { Logic::One };
        let sda = if sda == Logic::Zero { Logic::Zero } else { Logic::One };
        let (old_scl, old_sda) = (self.scl, self.sda);
        self.scl = scl;
        self.sda = sda;
        if scl == Logic::One && old_scl == Logic::One && sda != old_sda && !self.pulling {
            // Data changing while the clock is high: start or stop.
            if sda == Logic::Zero {
                self.phase = Phase::Receive { byte: 0, bits: 0, address: true };
            } else {
                // Not in the middle of a byte: the clock's rise for the stop
                // has been taken for a first bit.
                if let Phase::Receive { bits: ..=1, address: false, .. } = self.phase {
                    device.stop();
                }
                self.phase = Phase::Idle;
            }
            self.pulling = false;
            return false;
        }
        let high = sda == Logic::One;
        if old_scl == Logic::Zero && scl == Logic::One {
            self.rising(high);
        } else if old_scl == Logic::One && scl == Logic::Zero {
            self.falling(device);
        }
        self.pulling
    }

    fn rising(&mut self, high: bool) {
        match self.phase {
            Phase::Receive { byte, bits, address } if bits < 8 => {
                self.phase = Phase::Receive { byte: byte << 1 | high as u8, bits: bits + 1, address };
            }
            // A controller that does not acknowledge wants no more bytes.
            Phase::ControllerAck if high => self.phase = Phase::Idle,
            _ => {}
        }
    }

    fn falling(&mut self, device: &mut dyn I2cDevice) {
        match self.phase {
            Phase::Receive { byte, bits: 8, address } => {
                if address {
                    if !device.selects(byte >> 1, self.address) {
                        self.phase = Phase::Idle;
                        return;
                    }
                    device.start();
                    self.phase = Phase::Ack { then_read: byte & 1 == 1 };
                } else {
                    device.write(byte);
                    self.phase = Phase::Ack { then_read: false };
                }
                self.pulling = true;
            }
            Phase::Ack { then_read: true } | Phase::ControllerAck => self.send(device.read()),
            Phase::Ack { then_read: false } => {
                self.pulling = false;
                self.phase = Phase::Receive { byte: 0, bits: 0, address: false };
            }
            Phase::Send { byte, bits } if bits < 8 => {
                self.pulling = byte >> (7 - bits) & 1 == 0;
                self.phase = Phase::Send { byte, bits: bits + 1 };
            }
            Phase::Send { .. } => {
                self.pulling = false;
                self.phase = Phase::ControllerAck;
            }
            _ => {}
        }
    }

    fn send(&mut self, byte: u8) {
        self.pulling = byte & 0x80 == 0;
        self.phase = Phase::Send { byte, bits: 1 };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::rig::Rig;
    use super::*;

    /// A controller on a pulled-up bus with one device: drives `scl` and
    /// `sda` as the I2C standard does, and gives the transferred bytes.
    pub(crate) struct Controller<'a> {
        pub slave: &'a mut I2cSlave,
        pub device: &'a mut dyn I2cDevice,
        scl: bool,
        sda: bool,
        pulled: bool,
    }

    impl<'a> Controller<'a> {
        pub fn new(slave: &'a mut I2cSlave, device: &'a mut dyn I2cDevice) -> Controller<'a> {
            Controller { slave, device, scl: true, sda: true, pulled: false }
        }

        fn lines(&mut self, scl: bool, sda: bool) {
            self.scl = scl;
            self.sda = sda;
            let level = |b| if b { Logic::One } else { Logic::Zero };
            // A wired AND: the device pulling low wins.
            let bus = sda && !self.pulled;
            self.pulled = self.slave.step(level(scl), level(bus), self.device);
        }

        fn bus(&self) -> bool {
            self.sda && !self.pulled
        }

        pub fn start(&mut self) {
            self.lines(true, true);
            self.lines(true, false);
            self.lines(false, false);
        }

        pub fn stop(&mut self) {
            self.lines(false, false);
            self.lines(true, false);
            self.lines(true, true);
        }

        /// Writes a byte; true if it was acknowledged.
        pub fn write(&mut self, byte: u8) -> bool {
            for i in (0..8).rev() {
                let bit = byte >> i & 1 == 1;
                self.lines(false, bit);
                self.lines(true, bit);
                self.lines(false, bit);
            }
            self.lines(false, true);
            self.lines(true, true);
            let ack = !self.bus();
            self.lines(false, true);
            ack
        }

        /// Reads a byte, acknowledging it if `more` are wanted.
        pub fn read(&mut self, more: bool) -> u8 {
            let mut byte = 0;
            for _ in 0..8 {
                self.lines(false, true);
                self.lines(true, true);
                byte = byte << 1 | self.bus() as u8;
                self.lines(false, true);
            }
            self.lines(false, !more);
            self.lines(true, !more);
            self.lines(false, !more);
            byte
        }
    }

    /// A controller for a part with `scl` and `sda` on the bench.
    pub(crate) struct Wires<'a>(pub &'a mut Rig);

    impl Wires<'_> {
        fn line(&mut self, name: &str, high: bool) {
            if high {
                self.0.float(name);
            } else {
                self.0.set(name, 0);
            }
        }

        fn clock(&mut self) -> bool {
            self.line("scl", true);
            let high = self.0.get("sda") != Some(0);
            self.line("scl", false);
            high
        }

        /// A start, or a repeated one.
        pub fn start(&mut self) {
            self.line("sda", true);
            self.line("scl", true);
            self.line("sda", false);
            self.line("scl", false);
        }

        pub fn stop(&mut self) {
            self.line("sda", false);
            self.line("scl", true);
            self.line("sda", true);
        }

        /// Writes a byte; true if it was acknowledged.
        pub fn write(&mut self, byte: u8) -> bool {
            for bit in (0..8).rev() {
                self.line("sda", byte >> bit & 1 == 1);
                self.clock();
            }
            self.line("sda", true);
            !self.clock()
        }

        /// Reads a byte, acknowledging it if `more` are wanted.
        pub fn read(&mut self, more: bool) -> u8 {
            self.line("sda", true);
            let byte = (0..8).fold(0, |byte, _| byte << 1 | self.clock() as u8);
            self.line("sda", !more);
            self.clock();
            self.line("sda", true);
            byte
        }
    }

    #[derive(Default)]
    struct Echo {
        stops: usize,
        written: Vec<u8>,
        starts: usize,
    }

    impl I2cDevice for Echo {
        fn start(&mut self) {
            self.starts += 1;
        }
        fn write(&mut self, byte: u8) {
            self.written.push(byte);
        }
        fn read(&mut self) -> u8 {
            self.written.pop().unwrap_or(0xa5)
        }
        fn stop(&mut self) {
            self.stops += 1;
        }
    }

    #[test]
    fn writes_and_reads_at_its_address() {
        let mut slave = I2cSlave::new(0x27);
        let mut echo = Echo::default();
        let mut c = Controller::new(&mut slave, &mut echo);
        c.start();
        assert!(c.write(0x27 << 1), "address acknowledged");
        assert!(c.write(0x12));
        assert!(c.write(0xc3));
        c.stop();
        c.start();
        assert!(c.write(0x27 << 1 | 1));
        assert_eq!(c.read(true), 0xc3);
        assert_eq!(c.read(false), 0x12);
        c.stop();
        assert_eq!((echo.starts, echo.stops), (2, 1), "only of what was written");
    }

    #[test]
    fn ignores_other_addresses() {
        let mut slave = I2cSlave::new(0x27);
        let mut echo = Echo::default();
        let mut c = Controller::new(&mut slave, &mut echo);
        c.start();
        assert!(!c.write(0x3c << 1), "nobody answers");
        assert!(!c.write(0x55));
        c.stop();
        assert!(echo.written.is_empty());
    }
}
