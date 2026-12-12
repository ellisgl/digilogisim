//! An 84 x 48 graphic LCD with a PCD8544 controller, the Nokia 5110 and
//! 3310 display, on its SPI-style serial bus.
//!
//! Pins `sce` (low selects), `dc` (high for data), `sclk` and `sdin`; bits
//! are taken on rising `sclk`, most significant first, and `dc` is read
//! with the last bit of each byte. `res` low resets the controller.
//! Display RAM is six banks of 84 columns; each byte is one column of a
//! bank, top row in bit 0. The controller runs the PCD8544 instruction
//! set: function set (power down, horizontal or vertical addressing,
//! basic or extended instructions), display blank, normal, all on and
//! inverse, X and Y address, and in the extended set the operating
//! voltage, temperature coefficient and bias. The panel shows nothing
//! until the operating voltage is set, as a real one shows too little
//! contrast to see.

use dls_core::{Component, EvalContext, Logic, PinSpec};

pub const WIDTH: usize = 84;
pub const HEIGHT: usize = 48;

/// The PCD8544 itself.
#[derive(Clone, Debug)]
pub struct Pcd8544 {
    ram: [u8; WIDTH * HEIGHT / 8],
    x: u8,
    y: u8,
    power_down: bool,
    vertical: bool,
    extended: bool,
    /// Display mode: 0 blank, 1 all on, 2 normal, 3 inverse.
    mode: u8,
    /// Operating voltage setting, 0 to 127: the contrast.
    vop: u8,
}

impl Default for Pcd8544 {
    fn default() -> Pcd8544 {
        Pcd8544::new()
    }
}

impl Pcd8544 {
    /// The controller after reset: powered down, blank, RAM clear.
    pub fn new() -> Pcd8544 {
        Pcd8544 {
            ram: [0; WIDTH * HEIGHT / 8],
            x: 0,
            y: 0,
            power_down: true,
            vertical: false,
            extended: false,
            mode: 0,
            vop: 0,
        }
    }

    pub fn command(&mut self, byte: u8) {
        if byte & 0xf8 == 0x20 {
            self.power_down = byte & 4 != 0;
            self.vertical = byte & 2 != 0;
            self.extended = byte & 1 != 0;
            return;
        }
        if self.extended {
            if byte & 0x80 != 0 {
                self.vop = byte & 0x7f;
            }
            // Temperature coefficient and bias change nothing shown here.
            return;
        }
        match byte {
            0x08..=0x0f => self.mode = (byte & 4) >> 1 | byte & 1,
            0x40..=0x47 => self.y = (byte & 7).min(5),
            0x80..=0xff => self.x = (byte & 0x7f).min(WIDTH as u8 - 1),
            _ => {}
        }
    }

    /// A byte for display RAM at the address, which then moves on.
    pub fn data(&mut self, byte: u8) {
        self.ram[self.y as usize * WIDTH + self.x as usize] = byte;
        let last_x = WIDTH as u8 - 1;
        if self.vertical {
            if self.y == 5 {
                self.y = 0;
                self.x = if self.x == last_x { 0 } else { self.x + 1 };
            } else {
                self.y += 1;
            }
        } else if self.x == last_x {
            self.x = 0;
            self.y = if self.y == 5 { 0 } else { self.y + 1 };
        } else {
            self.x += 1;
        }
    }

    /// True if the panel shows anything: powered and with contrast.
    pub fn visible(&self) -> bool {
        !self.power_down && self.vop > 0
    }

    /// The contrast setting, 0 to 127.
    pub fn contrast(&self) -> u8 {
        self.vop
    }

    /// The pixels, row by row, true for dark.
    pub fn pixels(&self) -> Vec<bool> {
        let mut out = vec![false; WIDTH * HEIGHT];
        if !self.visible() {
            return out;
        }
        for (i, px) in out.iter_mut().enumerate() {
            let (x, y) = (i % WIDTH, i / WIDTH);
            let bit = self.ram[y / 8 * WIDTH + x] >> (y % 8) & 1 != 0;
            *px = match self.mode {
                0 => false,
                1 => true,
                2 => bit,
                _ => !bit,
            };
        }
        out
    }
}

/// The LCD module.
#[derive(Clone)]
pub struct NokiaLcd {
    lcd: Pcd8544,
    byte: u8,
    bits: u8,
    sclk: Logic,
    res: Logic,
}

const SCE: usize = 0;
const DC: usize = 1;
const SCLK: usize = 2;
const SDIN: usize = 3;
const RES: usize = 4;

impl Default for NokiaLcd {
    fn default() -> NokiaLcd {
        NokiaLcd::new()
    }
}

impl NokiaLcd {
    pub fn new() -> NokiaLcd {
        NokiaLcd { lcd: Pcd8544::new(), byte: 0, bits: 0, sclk: Logic::X, res: Logic::X }
    }

    pub fn controller(&self) -> &Pcd8544 {
        &self.lcd
    }
}

impl Component for NokiaLcd {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "nokia_lcd"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("sce", 1),
            PinSpec::sampled("dc", 1),
            PinSpec::input("sclk", 1),
            PinSpec::sampled("sdin", 1),
            PinSpec::input("res", 1),
        ]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        // An unconnected reset is high: not resetting.
        let res = ctx.input(RES).get(0);
        if res == Logic::Zero && self.res != Logic::Zero {
            self.lcd = Pcd8544::new();
        }
        self.res = res;
        let sclk = ctx.input(SCLK).get(0);
        let rose = self.sclk == Logic::Zero && sclk == Logic::One;
        self.sclk = sclk;
        if ctx.input(SCE).get(0) != Logic::Zero || res == Logic::Zero {
            self.bits = 0;
            return;
        }
        if rose {
            self.byte = self.byte << 1 | (ctx.input(SDIN).get(0) == Logic::One) as u8;
            self.bits += 1;
            if self.bits == 8 {
                self.bits = 0;
                if ctx.input(DC).get(0) == Logic::One {
                    self.lcd.data(self.byte);
                } else {
                    self.lcd.command(self.byte);
                }
            }
        }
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

    fn started() -> Pcd8544 {
        let mut l = Pcd8544::new();
        // The usual start-up: extended set, Vop, temperature, bias; basic
        // set, normal display.
        for c in [0x21, 0xbf, 0x04, 0x14, 0x20, 0x0c] {
            l.command(c);
        }
        l
    }

    #[test]
    fn shows_nothing_until_powered_with_contrast() {
        let mut l = Pcd8544::new();
        l.command(0x09); // all on, but powered down
        assert!(!l.pixels()[0]);
        l.command(0x20); // power up, still no contrast
        l.command(0x09);
        assert!(!l.pixels()[0]);
        l.command(0x21);
        l.command(0xb0);
        assert!(l.pixels().iter().all(|&p| p), "all on");
    }

    #[test]
    fn horizontal_and_vertical_addressing() {
        let mut l = started();
        l.command(0x80 | 83);
        l.command(0x42);
        l.data(0x01);
        l.data(0x80);
        let px = l.pixels();
        assert!(px[16 * WIDTH + 83], "bank 2, last column");
        assert!(px[31 * WIDTH], "wrapped to bank 3, column 0");
        let mut l = started();
        l.command(0x22); // vertical
        l.command(0x45);
        l.data(0xff);
        l.data(0xff);
        let px = l.pixels();
        assert!(px[40 * WIDTH] && px[WIDTH + 1] && !px[WIDTH], "bank 5, then column 1 bank 0");
    }

    #[test]
    fn inverse_and_blank() {
        let mut l = started();
        l.data(0x01);
        l.command(0x0d);
        let px = l.pixels();
        assert!(!px[0] && px[1]);
        l.command(0x08);
        assert!(l.pixels().iter().all(|&p| !p));
    }

    #[test]
    fn takes_bytes_over_its_serial_bus() {
        use crate::bench::Bench;
        let mut b = Bench::new(NokiaLcd::new(), &["res"]);
        b.set(&[("sce", "1")]).set(&[("sce", "0")]);
        let send = |b: &mut Bench, dc: &str, byte: u8| {
            b.set(&[("dc", dc)]);
            for i in (0..8).rev() {
                b.set(&[("sdin", if byte >> i & 1 == 1 { "1" } else { "0" })]).clock("sclk");
            }
        };
        for c in [0x21, 0xbf, 0x20, 0x0c] {
            send(&mut b, "0", c);
        }
        send(&mut b, "1", 0x81);
        let px = b.part::<NokiaLcd>().controller().pixels();
        assert!(px[0] && px[7 * WIDTH] && !px[WIDTH]);
    }
}
