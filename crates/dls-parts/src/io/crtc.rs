//! The 6845 / 6545 CRTC (CRT controller): the counters and syncs behind a
//! character display. It reads no memory itself: it puts out the address
//! of each character (`ma`) and the scanline within its row (`ra`), and the
//! circuit's RAM and character ROM do the rest. See [`Crtc6845`].

use dls_core::{BitIo, Codegen, Component, Delay, EvalContext, Logic, NS, PinSpec};

use super::bus::{BusCycle, Pins, bus_cycle, high};

const CLK: usize = 0;
const E: usize = 1;
const CS: usize = 2;
const RS: usize = 3;
const RW: usize = 4;
const D: usize = 5;
const MA: usize = 6;
const RA: usize = 7;
const DE: usize = 8;
const HSYNC: usize = 9;
const VSYNC: usize = 10;
const CURSOR: usize = 11;
const RES: usize = 12;

/// The bits each register keeps.
const MASKS: [u8; 18] = [
    0xff, 0xff, 0xff, 0xff, 0x7f, 0x1f, 0x7f, 0x7f, 0x03, 0x1f, 0x7f, 0x1f, 0x3f, 0xff, 0x3f, 0xff, 0x3f,
    0xff,
];

/// Motorola MC6845 or Rockwell / Synertek 6545 CRTC.
///
/// Pins: `clk` (the character clock: the counters step as it falls), `e`
/// (the bus clock), `cs_n`, `rs` (0 = the address register, 1 = the
/// register it names), `rw` (1 = read), `d` (8 bits), `ma` (14 bits),
/// `ra` (5 bits), `de` (display enable), `hsync`, `vsync`, `cursor`, and
/// `res_n` (low holds the counters at the top left of the frame).
///
/// Registers: R0 horizontal total (characters a line, less 1), R1
/// characters shown, R2 hsync position, R3 sync widths (hsync in bits 3..0,
/// 0 = none; vsync in bits 7..4 on the 6545, 0 = 16, while the 6845's
/// vsync is always 16 lines), R4 vertical total (rows, less 1), R5 extra
/// scanlines at the end of the frame, R6 rows shown, R7 vsync position
/// (row), R9 scanlines a row, less 1, R10 / R11 the cursor's first and last
/// scanlines (R10 bits 6..5: 00 steady, 01 off, 10 blinking every 16
/// frames, 11 every 32), R12 / R13 the start address, taken at the start
/// of each frame, R14 / R15 the cursor address. R14 to R17 read back
/// (R16 / R17, the light pen, read 0), and the 6545 reads a status byte at
/// `rs` 0, with bit 5 set during vertical blanking. Interlace (R8) is not
/// modelled.
#[derive(Clone)]
pub struct Crtc6845 {
    rockwell: bool,
    regs: [u8; 18],
    addr: u8,
    /// Character within the line.
    h: u8,
    /// Scanline within the row, or within the extra scanlines.
    sl: u8,
    row: u8,
    /// In the extra scanlines after the last row.
    adjust: bool,
    /// Scanline within the frame, for vsync.
    line: u16,
    row_start: u16,
    frame: u8,
    prev_clk: Logic,
    prev_e: Logic,
    shown: Option<(u16, u8, u8)>,
}

impl Crtc6845 {
    /// A 6845, or with `rockwell` a 6545.
    pub fn new(rockwell: bool) -> Crtc6845 {
        Crtc6845 {
            rockwell,
            regs: [0; 18],
            addr: 0,
            h: 0,
            sl: 0,
            row: 0,
            adjust: false,
            line: 0,
            row_start: 0,
            frame: 0,
            prev_clk: Logic::X,
            prev_e: Logic::X,
            shown: None,
        }
    }

    fn reg16(&self, hi: usize) -> u16 {
        (self.regs[hi] as u16) << 8 | self.regs[hi + 1] as u16
    }

    fn new_frame(&mut self) {
        (self.h, self.sl, self.row, self.adjust, self.line) = (0, 0, 0, false, 0);
        self.row_start = self.reg16(12);
        self.frame = self.frame.wrapping_add(1);
    }

    /// One character clock.
    fn step(&mut self) {
        if self.h < self.regs[0] {
            self.h += 1;
            return;
        }
        self.h = 0;
        self.line += 1;
        self.sl += 1;
        if self.adjust {
            if self.sl >= self.regs[5] {
                self.new_frame();
            }
        } else if self.sl > self.regs[9] {
            self.sl = 0;
            self.row_start = self.row_start.wrapping_add(self.regs[1] as u16) & 0x3fff;
            if self.row < self.regs[4] {
                self.row += 1;
            } else if self.regs[5] > 0 {
                self.adjust = true;
            } else {
                self.new_frame();
            }
        }
    }

    fn blanking(&self) -> bool {
        self.adjust || self.row >= self.regs[6]
    }

    /// The outputs: `ma`, `ra`, and de / hsync / vsync / cursor in bits 0..3.
    fn outputs(&self) -> (u16, u8, u8) {
        let ma = self.row_start.wrapping_add(self.h as u16) & 0x3fff;
        let de = self.h < self.regs[1] && !self.blanking();
        let hsw = self.regs[3] & 0x0f;
        let hsync = (self.h as u16).wrapping_sub(self.regs[2] as u16) < hsw as u16;
        let vsw = match self.regs[3] >> 4 {
            0 => 16,
            w if self.rockwell => w as u16,
            _ => 16,
        };
        let vstart = self.regs[7] as u16 * (self.regs[9] as u16 + 1);
        let vsync = self.line.wrapping_sub(vstart) < vsw && self.regs[7] <= self.regs[4];
        let blink_on = match (self.regs[10] >> 5) & 3 {
            0 => true,
            1 => false,
            2 => self.frame & 8 == 0,
            _ => self.frame & 16 == 0,
        };
        let in_cursor = (self.regs[10] & 0x1f..=self.regs[11]).contains(&self.sl);
        let cursor = de && blink_on && in_cursor && ma == self.reg16(14);
        let flags = de as u8 | (hsync as u8) << 1 | (vsync as u8) << 2 | (cursor as u8) << 3;
        (ma, if self.adjust { self.sl & 0x1f } else { self.sl }, flags)
    }

    fn drive_outputs(&mut self, ctx: &mut impl Pins) {
        let now = self.outputs();
        let was = self.shown.replace(now);
        if was.map(|w| w.0) != Some(now.0) {
            ctx.put(MA, 14, now.0.into(), 0x3fff);
        }
        if was.map(|w| w.1) != Some(now.1) {
            ctx.put(RA, 5, now.1.into(), 0x1f);
        }
        for (i, pin) in [DE, HSYNC, VSYNC, CURSOR].into_iter().enumerate() {
            let bit = now.2 >> i & 1;
            if was.map(|w| w.2 >> i & 1) != Some(bit) {
                ctx.put(pin, 1, bit.into(), 1);
            }
        }
    }

    fn read(&self, rs: bool) -> Option<u8> {
        if !rs {
            return self.rockwell.then_some(if self.blanking() { 0x20 } else { 0 });
        }
        match self.addr {
            14..=17 => Some(self.regs[self.addr as usize]),
            _ => None,
        }
    }

    fn write(&mut self, rs: bool, v: u8) {
        if !rs {
            self.addr = v & 0x1f;
        } else if self.addr < 16 {
            self.regs[self.addr as usize] = v & MASKS[self.addr as usize];
        }
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.prev_clk = ctx.level(CLK);
        self.prev_e = ctx.level(E);
        ctx.put(D, 8, 0, 0);
        self.drive_outputs(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = !high(ctx, CS, false);
        let read = high(ctx, RW, true);
        let rs = high(ctx, RS, false);
        match bus_cycle(ctx, &mut self.prev_e, E, selected, read, D) {
            BusCycle::ReadStart => {
                if let Some(v) = self.read(rs) {
                    ctx.put(D, 8, v.into(), 0xff);
                }
            }
            BusCycle::ReadEnd => ctx.put(D, 8, 0, 0),
            BusCycle::Write(v) => self.write(rs, v),
            BusCycle::None => {}
        }
        let clk = ctx.level(CLK);
        let was = std::mem::replace(&mut self.prev_clk, clk);
        if was == Logic::One && clk == Logic::Zero {
            if high(ctx, RES, true) {
                self.step();
            } else {
                (self.h, self.sl, self.row, self.adjust, self.line) = (0, 0, 0, false, 0);
                self.row_start = self.reg16(12);
            }
            self.drive_outputs(ctx);
        }
    }
}

impl Component for Crtc6845 {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        if self.rockwell { "6545" } else { "6845" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("clk", 1),
            PinSpec::input("e", 1),
            PinSpec::sampled("cs_n", 1),
            PinSpec::sampled("rs", 1),
            PinSpec::sampled("rw", 1),
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::output("ma", 14),
            PinSpec::output("ra", 5),
            PinSpec::output("de", 1),
            PinSpec::output("hsync", 1),
            PinSpec::output("vsync", 1),
            PinSpec::output("cursor", 1),
            PinSpec::sampled("res_n", 1),
        ]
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

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.start(io);
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        self.run(io);
    }

    fn codegen(&self) -> Option<Codegen> {
        Some(Codegen::new("dls_parts::io::Crtc6845"))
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
    use crate::Input;
    use dls_core::{Circuit, NullObserver, Simulator, Time, Value};

    const TICK: Time = 100 * NS;

    struct Rig {
        sim: Simulator,
    }

    /// The outputs after one character clock.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Char {
        ma: u64,
        ra: u64,
        de: bool,
        hsync: bool,
        vsync: bool,
        cursor: bool,
    }

    impl Rig {
        /// A CRTC with a tiny screen: 10 characters a line, 6 shown, hsync
        /// at 7 for 2; 5 rows of 2 scanlines, 3 shown, then 1 extra
        /// scanline; vsync at row 4 for 2 scanlines; the screen at $100
        /// and the cursor at $107 on both scanlines.
        fn new(rockwell: bool) -> Rig {
            let mut c = Circuit::new("rig");
            let mut pins = Vec::new();
            for (name, width, start) in [
                ("clk", 1, Some(0)),
                ("e", 1, Some(0)),
                ("rs", 1, Some(0)),
                ("rw", 1, Some(1)),
                ("d", 8, None),
            ] {
                let net = c.add_net(name, width).unwrap();
                let v = start.map_or(Value::z(width), |s| Value::from_u64(width, s));
                c.add_part(format!("{name}_in"), Box::new(Input::new(v)), &[("out", net)]).unwrap();
                pins.push((name, net));
            }
            for (name, width) in [("ma", 14), ("ra", 5), ("de", 1), ("hsync", 1), ("vsync", 1), ("cursor", 1)]
            {
                pins.push((name, c.add_net(name, width).unwrap()));
            }
            c.add_part("crtc", Box::new(Crtc6845::new(rockwell)), &pins).unwrap();
            let mut rig = Rig { sim: Simulator::new(c) };
            rig.run(TICK);
            let regs = [9, 6, 7, 0x22, 4, 1, 3, 4, 0, 1, 0, 1, 0x01, 0x00, 0x01, 0x07];
            for (r, v) in regs.into_iter().enumerate() {
                rig.write(false, r as u8);
                rig.write(true, v);
            }
            rig
        }

        fn set(&mut self, name: &str, v: Option<u64>) {
            let id = self.sim.part(&format!("{name}_in")).unwrap();
            let w = self.sim.input_width(id).unwrap();
            let v = v.map_or(Value::z(w), |v| Value::from_u64(w, v));
            self.sim.set_input(id, v).unwrap();
        }

        fn run(&mut self, time: Time) {
            let end = self.sim.now() + time;
            self.sim.run_until(end, &mut NullObserver).unwrap();
        }

        fn net(&self, name: &str) -> Value {
            self.sim.value(self.sim.net(name).unwrap()).clone()
        }

        fn bus(&mut self, rs: bool, write: Option<u8>) -> Value {
            self.set("rs", Some(rs as u64));
            self.set("rw", Some(write.is_none() as u64));
            self.set("d", write.map(u64::from));
            self.run(TICK);
            self.set("e", Some(1));
            self.run(TICK);
            let v = self.net("d");
            self.set("e", Some(0));
            self.run(TICK);
            self.set("d", None);
            v
        }

        fn write(&mut self, rs: bool, v: u8) {
            self.bus(rs, Some(v));
        }

        fn read(&mut self, rs: bool) -> Value {
            self.bus(rs, None)
        }

        /// One character clock; the outputs after it.
        fn tick(&mut self) -> Char {
            self.set("clk", Some(1));
            self.run(TICK);
            self.set("clk", Some(0));
            self.run(TICK);
            let bit = |name| self.net(name).get(0) == Logic::One;
            Char {
                ma: self.net("ma").to_u64().unwrap(),
                ra: self.net("ra").to_u64().unwrap(),
                de: bit("de"),
                hsync: bit("hsync"),
                vsync: bit("vsync"),
                cursor: bit("cursor"),
            }
        }

        /// Clocks to the top left of the next frame, and returns that
        /// frame, character by character.
        fn frame(&mut self) -> Vec<Char> {
            let mut c = self.tick();
            for _ in 0..1000 {
                if c.ma == 0x100 && c.ra == 0 && c.de {
                    break;
                }
                c = self.tick();
            }
            let mut chars = vec![c];
            for _ in 1..110 {
                chars.push(self.tick());
            }
            chars
        }
    }

    #[test]
    fn a_line_shows_its_characters_then_syncs() {
        let mut rig = Rig::new(false);
        let f = rig.frame();
        let line: Vec<bool> = f[..10].iter().map(|c| c.de).collect();
        assert_eq!(line, [true, true, true, true, true, true, false, false, false, false]);
        let hsync: Vec<usize> = (0..10).filter(|&h| f[h].hsync).collect();
        assert_eq!(hsync, [7, 8]);
        assert_eq!(f[5].ma, 0x105);
        assert_eq!(f[10].ma, 0x100, "the row's second scanline starts again");
        assert_eq!(f[10].ra, 1);
        assert_eq!((f[20].ma, f[20].ra), (0x106, 0), "the next row");
    }

    #[test]
    fn a_frame_is_its_rows_and_extra_scanlines() {
        let mut rig = Rig::new(false);
        let f = rig.frame();
        // 5 rows of 2 scanlines and 1 extra: 11 lines of 10.
        let lines_shown = f.chunks(10).filter(|l| l[0].de).count();
        assert_eq!(lines_shown, 6, "3 rows of 2 scanlines");
        let next = rig.tick();
        assert_eq!((next.ma, next.ra, next.de), (0x100, 0, true), "110 characters a frame");
        // The 6845's vsync is 16 lines, from row 4's first scanline.
        let vsync_lines: Vec<usize> = (0..11).filter(|&l| f[l * 10].vsync).collect();
        assert_eq!(vsync_lines, [8, 9, 10]);
    }

    #[test]
    fn the_6545_sets_its_vsync_width_and_reads_its_status() {
        let mut rig = Rig::new(true);
        let f = rig.frame();
        let vsync_lines: Vec<usize> = (0..11).filter(|&l| f[l * 10].vsync).collect();
        assert_eq!(vsync_lines, [8, 9]);
        assert_eq!(rig.read(false).to_u64(), Some(0x20), "the extra scanline");
        rig.tick();
        assert_eq!(rig.read(false).to_u64(), Some(0x00), "showing a row");
        while rig.tick().de {}
        for _ in 0..70 {
            rig.tick();
        }
        assert_eq!(rig.read(false).to_u64(), Some(0x20), "vertical blanking");
    }

    #[test]
    fn the_cursor_shows_at_its_address() {
        let mut rig = Rig::new(false);
        let f = rig.frame();
        let at: Vec<(u64, u64)> = f.iter().filter(|c| c.cursor).map(|c| (c.ma, c.ra)).collect();
        assert_eq!(at, [(0x107, 0), (0x107, 1)]);
        rig.write(false, 14);
        assert_eq!(rig.read(true).to_u64(), Some(0x01));
        rig.write(false, 15);
        assert_eq!(rig.read(true).to_u64(), Some(0x07));
        rig.write(false, 1);
        assert_eq!(rig.read(true).to_string(), "0bZZZZZZZZ", "R1 is write-only");

        rig.write(false, 10);
        rig.write(true, 0x20); // cursor off
        let f = rig.frame();
        assert!(f.iter().all(|c| !c.cursor));
    }

    /// The two-state code drives what the simulation code does through a
    /// small screen's frames and random bus cycles, with every input
    /// driven and then with the ones that may be left unconnected
    /// floating.
    #[test]
    fn two_state_code_matches_the_simulation() {
        // A screen of 6 characters by 3 rows of 3 scanlines, in 8 by 13.
        const SETUP: [u8; 16] = [7, 5, 6, 0x11, 3, 1, 2, 2, 0, 2, 0, 2, 0, 0, 0, 5];
        for (rockwell, float) in [(false, false), (true, false), (false, true)] {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let (mut four, mut two) = (Crtc6845::new(rockwell), Crtc6845::new(rockwell));
            let (mut reads, mut vsyncs, mut cursors) = (0, 0, 0);
            let compared = crate::bench::check_two_state(
                &mut four,
                &mut two,
                40_000,
                0,
                |step, values, floating, out| {
                    // The character clock runs at half the bus clock.
                    values[CLK] = (step >> 1 & 1) as u64;
                    values[E] = (step & 1) as u64;
                    reads += (out[D].1 != 0) as u32;
                    vsyncs += (out[VSYNC] == (1, 1)) as u32;
                    cursors += (out[CURSOR] == (1, 1)) as u32;
                    if step & 1 == 0 {
                        return;
                    }
                    values[CS] = 0;
                    values[RES] = (random() % 2000 != 0) as u64;
                    // Every register is written first, two bus cycles each;
                    // after that the cursor registers are written and read
                    // at random, and the status with them.
                    let cycle = step / 2;
                    let (rs, rw, d) = if cycle < 2 * SETUP.len() {
                        let reg = (cycle / 2) as u64;
                        if cycle % 2 == 0 { (0, 0, reg) } else { (1, 0, SETUP[reg as usize].into()) }
                    } else {
                        match random() % 4 {
                            0 => (0, 0, 14 + (random() & 3)),
                            1 => (1, 0, random() & 0xff),
                            2 => (0, 1, 0),
                            _ => (1, 1, 0),
                        }
                    };
                    (values[RS], values[RW], values[D], floating[D]) = (rs, rw, d, 0);
                    if float {
                        for pin in [CS, RES] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 400_000, "{compared} known bits compared");
            assert!(reads > 2000, "{reads} reads");
            // Steps with the line driven high, not pulses of it.
            assert!(vsyncs > 100, "{vsyncs} steps in vsync");
            assert!(cursors > 0, "{cursors} steps with the cursor shown");
        }
    }
}
