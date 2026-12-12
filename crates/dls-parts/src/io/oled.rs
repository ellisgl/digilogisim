//! A graphic OLED with an SSD1306 controller, like the 128x64 and 128x32
//! modules: over I2C, or 4-wire SPI.
//!
//! The controller keeps its picture in 128 x 64 bits of display RAM, in
//! eight pages of eight rows; each byte written is one column of a page,
//! top row in bit 0. It runs the SSD1306 command set: page, horizontal
//! and vertical addressing, column and page windows, display start line
//! and offset, segment and COM remapping, contrast, inverse, entire
//! display on, display on and off, and the charge pump. As on the usual
//! modules the panel stays dark until the charge pump is turned on
//! (`0x8D 0x14`), and is mounted so that the picture is upright with the
//! segment remap (`0xA1`) and COM scan (`0xC8`) their libraries set.
//! Scrolling commands are taken but do not scroll.

use dls_core::{Component, EvalContext, Logic, PinSpec, Value};

use super::i2c::{I2cDevice, I2cSlave};

/// The SSD1306 itself.
#[derive(Clone, Debug)]
pub struct Ssd1306 {
    /// Display RAM: page by page, 128 columns each.
    ram: [u8; 1024],
    /// The command being taken in, with its arguments so far.
    command: Vec<u8>,
    /// Addressing mode: 0 horizontal, 1 vertical, 2 page.
    mode: u8,
    col: u8,
    page: u8,
    col_window: (u8, u8),
    page_window: (u8, u8),
    start_line: u8,
    offset: u8,
    mux: u8,
    contrast: u8,
    seg_remap: bool,
    com_remap: bool,
    inverse: bool,
    entire_on: bool,
    display_on: bool,
    charge_pump: bool,
}

impl Default for Ssd1306 {
    fn default() -> Ssd1306 {
        Ssd1306::new()
    }
}

/// How many argument bytes follow a command byte.
fn arguments(command: u8) -> usize {
    match command {
        0x81 | 0x20 | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb | 0x8d => 1,
        0x21 | 0x22 | 0xa3 => 2,
        0x26 | 0x27 => 6,
        0x29 | 0x2a => 5,
        _ => 0,
    }
}

impl Ssd1306 {
    /// The controller after reset: display off, page addressing, RAM
    /// unknown (here blank).
    pub fn new() -> Ssd1306 {
        Ssd1306 {
            ram: [0; 1024],
            command: Vec::new(),
            mode: 2,
            col: 0,
            page: 0,
            col_window: (0, 127),
            page_window: (0, 7),
            start_line: 0,
            offset: 0,
            mux: 63,
            contrast: 0x7f,
            seg_remap: false,
            com_remap: false,
            inverse: false,
            entire_on: false,
            display_on: false,
            charge_pump: false,
        }
    }

    /// A command byte, or an argument of the command before.
    pub fn command(&mut self, byte: u8) {
        self.command.push(byte);
        if self.command.len() <= arguments(self.command[0]) {
            return;
        }
        let c = std::mem::take(&mut self.command);
        match c[0] {
            0x00..=0x0f => self.col = self.col & 0xf0 | c[0] & 0x0f,
            0x10..=0x1f => self.col = (self.col & 0x0f | (c[0] & 0x0f) << 4) & 0x7f,
            0x20 => self.mode = c[1] & 3,
            0x21 => {
                self.col_window = (c[1] & 0x7f, c[2] & 0x7f);
                self.col = self.col_window.0;
            }
            0x22 => {
                self.page_window = (c[1] & 7, c[2] & 7);
                self.page = self.page_window.0;
            }
            0x40..=0x7f => self.start_line = c[0] & 0x3f,
            0x81 => self.contrast = c[1],
            0x8d => self.charge_pump = c[1] & 0x04 != 0,
            0xa0 | 0xa1 => self.seg_remap = c[0] & 1 != 0,
            0xa4 | 0xa5 => self.entire_on = c[0] & 1 != 0,
            0xa6 | 0xa7 => self.inverse = c[0] & 1 != 0,
            0xa8 => self.mux = (c[1] & 0x3f).max(15),
            0xae | 0xaf => self.display_on = c[0] & 1 != 0,
            0xb0..=0xb7 => self.page = c[0] & 7,
            0xc0..=0xcf => self.com_remap = c[0] & 8 != 0,
            0xd3 => self.offset = c[1] & 0x3f,
            // Timing, voltages, COM pin layout, scrolling, NOP.
            _ => {}
        }
    }

    /// A byte for display RAM, at the current column and page; the
    /// address then moves on as the addressing mode says.
    pub fn data(&mut self, byte: u8) {
        self.ram[self.page as usize * 128 + self.col as usize] = byte;
        let (c0, c1) = self.col_window;
        let (p0, p1) = self.page_window;
        match self.mode {
            0 => {
                if self.col >= c1 {
                    self.col = c0;
                    self.page = if self.page >= p1 { p0 } else { self.page + 1 };
                } else {
                    self.col += 1;
                }
            }
            1 => {
                if self.page >= p1 {
                    self.page = p0;
                    self.col = if self.col >= c1 { c0 } else { self.col + 1 };
                } else {
                    self.page += 1;
                }
            }
            // Page addressing wraps within the page.
            _ => self.col = (self.col + 1) & 0x7f,
        }
    }

    /// The pixels of a `width` by `height` panel, row by row, true for
    /// lit, as the panel shows them now.
    pub fn pixels(&self, width: usize, height: usize) -> Vec<bool> {
        let mut out = vec![false; width * height];
        if !self.display_on || !self.charge_pump {
            return out;
        }
        let rows = (self.mux as usize + 1).min(height);
        for y in 0..rows {
            // Which COM drives this row, and which RAM row that COM shows.
            let com = if self.com_remap { y } else { self.mux as usize - y };
            let row = (com + self.start_line as usize + self.offset as usize) % 64;
            for x in 0..width.min(128) {
                let seg = if self.seg_remap { x } else { 127 - x };
                let bit = self.ram[row / 8 * 128 + seg] >> (row % 8) & 1 != 0;
                out[y * width + x] = (bit || self.entire_on) != self.inverse;
            }
        }
        out
    }

    /// The contrast setting, 0 to 255.
    pub fn contrast(&self) -> u8 {
        self.contrast
    }
}

/// Bytes on the I2C bus: a control byte says whether what follows is
/// commands or data, and whether another control byte comes after one.
#[derive(Clone, Copy, Debug, Default)]
enum I2cState {
    #[default]
    Control,
    /// The rest of the transfer is commands or data.
    Stream { data: bool },
    /// One byte, then another control byte.
    One { data: bool },
}

impl I2cDevice for (&mut Ssd1306, &mut I2cState) {
    fn start(&mut self) {
        *self.1 = I2cState::Control;
    }

    fn write(&mut self, byte: u8) {
        let (oled, state) = self;
        match **state {
            I2cState::Control => {
                let data = byte & 0x40 != 0;
                **state = if byte & 0x80 != 0 { I2cState::One { data } } else { I2cState::Stream { data } };
            }
            I2cState::Stream { data } | I2cState::One { data } => {
                if data {
                    oled.data(byte);
                } else {
                    oled.command(byte);
                }
                if let I2cState::One { .. } = **state {
                    **state = I2cState::Control;
                }
            }
        }
    }

    fn read(&mut self) -> u8 {
        // The status byte: display on in bit 6 is off when off.
        (!self.0.display_on as u8) << 6
    }
}

#[derive(Clone)]
enum Bus {
    I2c {
        slave: I2cSlave,
        state: I2cState,
    },
    /// SPI mode 0: `cs` low selects, bits taken on rising `sck`, most
    /// significant first; `dc` high for data, read with the last bit.
    Spi {
        byte: u8,
        bits: u8,
        sck: Logic,
    },
}

/// An OLED module.
#[derive(Clone)]
pub struct Oled {
    width: usize,
    height: usize,
    oled: Ssd1306,
    bus: Bus,
    color: OledColor,
}

/// The colors of an OLED panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OledColor {
    One(u32),
    /// The top 16 rows yellow, the rest blue, as on two-color modules.
    YellowBlue,
}

impl OledColor {
    pub fn parse(name: &str) -> Option<OledColor> {
        Some(match name {
            "white" => OledColor::One(0xf0f4ff),
            "blue" => OledColor::One(0x40c0ff),
            "yellow" => OledColor::One(0xffe040),
            "yellow_blue" => OledColor::YellowBlue,
            _ => return None,
        })
    }

    /// The color of row `y`.
    pub fn at(self, y: usize) -> u32 {
        match self {
            OledColor::One(c) => c,
            OledColor::YellowBlue if y < 16 => 0xffe040,
            OledColor::YellowBlue => 0x40c0ff,
        }
    }
}

const SCL: usize = 0;
const SDA: usize = 1;
const CS: usize = 0;
const DC: usize = 1;
const SCK: usize = 2;
const MOSI: usize = 3;

impl Oled {
    /// A panel `width` by `height` pixels; over I2C at `address`, or SPI.
    pub fn new(width: usize, height: usize, address: Option<u8>, color: OledColor) -> Result<Oled, String> {
        if !(1..=128).contains(&width) || !(16..=64).contains(&height) {
            return Err("an SSD1306 panel is up to 128 wide and 16 to 64 high".into());
        }
        let bus = match address {
            Some(a) if a < 0x80 => Bus::I2c { slave: I2cSlave::new(a), state: I2cState::default() },
            Some(a) => return Err(format!("address {a:#x} is more than 7 bits")),
            None => Bus::Spi { byte: 0, bits: 0, sck: Logic::X },
        };
        Ok(Oled { width, height, oled: Ssd1306::new(), bus, color })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn controller(&self) -> &Ssd1306 {
        &self.oled
    }

    /// See [`Ssd1306::pixels`].
    pub fn pixels(&self) -> Vec<bool> {
        self.oled.pixels(self.width, self.height)
    }

    pub fn color(&self) -> OledColor {
        self.color
    }
}

impl Component for Oled {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "oled"
    }

    fn pins(&self) -> Vec<PinSpec> {
        match self.bus {
            Bus::I2c { .. } => vec![PinSpec::input("scl", 1), PinSpec::inout("sda", 1)],
            Bus::Spi { .. } => vec![
                PinSpec::input("cs", 1),
                PinSpec::sampled("dc", 1),
                PinSpec::input("sck", 1),
                PinSpec::sampled("mosi", 1),
            ],
        }
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        if let Bus::I2c { .. } = self.bus {
            ctx.drive(SDA, Value::z(1));
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        match &mut self.bus {
            Bus::I2c { slave, state } => {
                let (scl, sda) = (ctx.input(SCL).get(0), ctx.input(SDA).get(0));
                let pull = slave.step(scl, sda, &mut (&mut self.oled, state));
                ctx.drive(SDA, if pull { Value::zero(1) } else { Value::z(1) });
            }
            Bus::Spi { byte, bits, sck } => {
                let now = ctx.input(SCK).get(0);
                let rose = *sck == Logic::Zero && now == Logic::One;
                *sck = now;
                if ctx.input(CS).get(0) != Logic::Zero {
                    *bits = 0;
                    return;
                }
                if rose {
                    *byte = *byte << 1 | (ctx.input(MOSI).get(0) == Logic::One) as u8;
                    *bits += 1;
                    if *bits == 8 {
                        *bits = 0;
                        if ctx.input(DC).get(0) == Logic::One {
                            self.oled.data(*byte);
                        } else {
                            self.oled.command(*byte);
                        }
                    }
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
    use crate::io::i2c::tests::Controller;

    /// The usual start-up sequence of a 128x64 module.
    const INIT: &[u8] = &[
        0xae, 0xd5, 0x80, 0xa8, 0x3f, 0xd3, 0x00, 0x40, 0x8d, 0x14, 0x20, 0x00, 0xa1, 0xc8, 0xda, 0x12, 0x81,
        0xcf, 0xd9, 0xf1, 0xdb, 0x40, 0xa4, 0xa6, 0xaf,
    ];

    fn pixel(o: &Ssd1306, x: usize, y: usize) -> bool {
        o.pixels(128, 64)[y * 128 + x]
    }

    #[test]
    fn stays_dark_until_the_charge_pump_is_on() {
        let mut o = Ssd1306::new();
        o.command(0xa5); // entire display on
        o.command(0xaf);
        assert!(!pixel(&o, 0, 0));
        o.command(0x8d);
        o.command(0x14);
        assert!(pixel(&o, 0, 0) && pixel(&o, 127, 63));
    }

    #[test]
    fn horizontal_addressing_fills_a_window() {
        let mut o = Ssd1306::new();
        for &c in INIT {
            o.command(c);
        }
        for c in [0x21, 10, 11, 0x22, 2, 3] {
            o.command(c);
        }
        for b in [0x01, 0x80, 0xff, 0x00, 0x03] {
            o.data(b);
        }
        assert!(pixel(&o, 10, 16), "page 2 row 0, column 10");
        assert!(pixel(&o, 11, 23), "page 2 row 7, column 11");
        assert!((24..32).all(|y| pixel(&o, 10, y)), "page 3, column 10");
        assert!(!pixel(&o, 11, 24));
        assert!(pixel(&o, 10, 17) && pixel(&o, 10, 16), "wrapped to the window's start");
    }

    #[test]
    fn remaps_mirror_the_picture() {
        let mut o = Ssd1306::new();
        for &c in INIT {
            o.command(c);
        }
        // Column 0 of page 0, top row: top left as the module is mounted,
        // bottom right without the remaps.
        o.command(0x21);
        o.command(0);
        o.command(127);
        o.data(0x01);
        assert!(pixel(&o, 0, 0) && !pixel(&o, 127, 63));
        o.command(0xa0);
        o.command(0xc0);
        assert!(pixel(&o, 127, 63) && !pixel(&o, 0, 0));
        o.command(0xa7);
        assert!(!pixel(&o, 127, 63) && pixel(&o, 0, 0), "inverse");
    }

    #[test]
    fn page_addressing_wraps_within_the_page() {
        let mut o = Ssd1306::new();
        o.command(0xb5);
        o.command(0x0e);
        o.command(0x17); // column 0x7e
        for _ in 0..3 {
            o.data(0xff);
        }
        assert_eq!(o.ram[5 * 128 + 0x7e], 0xff);
        assert_eq!(o.ram[5 * 128 + 0x7f], 0xff);
        assert_eq!(o.ram[5 * 128], 0xff, "wrapped to column 0 of page 5");
    }

    #[test]
    fn takes_commands_and_data_over_i2c() {
        let mut o = Ssd1306::new();
        let mut state = I2cState::default();
        let mut slave = I2cSlave::new(0x3c);
        let mut device = (&mut o, &mut state);
        let mut c = Controller::new(&mut slave, &mut device);
        c.start();
        assert!(c.write(0x3c << 1));
        assert!(c.write(0x00), "commands follow");
        for &b in INIT {
            assert!(c.write(b));
        }
        c.stop();
        c.start();
        c.write(0x3c << 1);
        c.write(0x80); // one command
        c.write(0xa1);
        c.write(0x80);
        c.write(0xc8);
        c.write(0x40); // data follows
        c.write(0xff);
        c.write(0x81);
        c.stop();
        assert!((0..8).all(|y| pixel(&o, 0, y)), "column 0 lit");
        assert!(pixel(&o, 1, 0) && pixel(&o, 1, 7) && !pixel(&o, 1, 3));
    }

    #[test]
    fn takes_commands_and_data_over_spi() {
        use crate::bench::Bench;
        let mut b = Bench::new(Oled::new(128, 32, None, OledColor::One(0xffffff)).unwrap(), &[]);
        b.set(&[("cs", "1")]).set(&[("cs", "0")]);
        let send = |b: &mut Bench, dc: &str, byte: u8| {
            b.set(&[("dc", dc)]);
            for i in (0..8).rev() {
                b.set(&[("mosi", if byte >> i & 1 == 1 { "1" } else { "0" })]).clock("sck");
            }
        };
        for c in [0xa8, 0x1f, 0xa1, 0xc8, 0x8d, 0x14, 0xaf] {
            send(&mut b, "0", c);
        }
        send(&mut b, "1", 0x81);
        let o = b.part::<Oled>();
        let px = o.pixels();
        assert!(px[0] && px[7 * 128] && !px[128], "{:?}", &px[..4]);
        assert_eq!(o.size(), (128, 32));
    }
}
