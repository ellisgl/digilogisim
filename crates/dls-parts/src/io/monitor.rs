//! A CRT / VGA monitor that draws the video signals it is given.
//!
//! The monitor does not sample at a pixel clock. It is evaluated only when
//! an input changes, and paints the span since the last change in the
//! color that was showing, at the position the beam had reached: time
//! since the last horizontal sync gives the column, lines since the last
//! vertical sync give the row. A circuit that changes its color output a
//! few times per line costs a few events per line, whatever the
//! resolution.

use dls_core::{Component, Device, EvalContext, Logic, NS, Picture, PinSpec, Time, US, Value};

/// A finished picture: `width` x `height` pixels, `0xRRGGBB`, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

impl Frame {
    pub(super) fn new(width: usize, height: usize) -> Frame {
        Frame { width, height, pixels: vec![0; width * height] }
    }

    /// The frame as a device's picture ([`Device::picture`]), numbered
    /// `frames` and shown `aspect` times as wide as high.
    pub fn picture(&self, frames: u64, aspect: f32) -> Picture<'_> {
        Picture { width: self.width, height: self.height, pixels: &self.pixels, frames, aspect }
    }
}

/// Where the picture sits in the signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// One whole line, sync and blanking included.
    pub line: Time,
    /// From the start of a horizontal sync pulse to the first visible
    /// pixel.
    pub h_start: Time,
    /// The visible part of a line.
    pub h_active: Time,
    /// Lines in a frame (or field), counted from the start of a vertical
    /// sync pulse.
    pub lines: u32,
    /// Lines from the start of a vertical sync pulse to the first visible
    /// line.
    pub v_start: u32,
    /// Visible lines.
    pub v_active: u32,
}

/// How sync reaches the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// `hsync` and `vsync` pins, like VGA.
    Separate,
    /// One `sync` pin carrying both, like composite video: a pulse longer
    /// than a quarter of a line is vertical sync.
    Composite,
}

/// How color reaches the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// `r`, `g`, `b` pins of `bits` each.
    Rgb,
    /// One `video` pin of `bits`: brightness.
    Mono,
}

/// A monitor's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorConfig {
    pub timing: Timing,
    pub sync: Sync,
    /// True if sync pulses are low (VGA 640 x 480, composite video).
    pub sync_active_low: bool,
    pub color: Color,
    /// Bits per color channel (or of brightness).
    pub bits: u32,
    /// Pixels across the picture.
    pub width: usize,
}

impl MonitorConfig {
    /// A named standard: `vga` (640 x 480, 60 Hz), `ntsc` (240 lines,
    /// 60 Hz), `pal` or `secam` (288 lines, 50 Hz). The composite
    /// standards are monochrome: color carried on a subcarrier is not
    /// decoded.
    pub fn standard(name: &str) -> Option<MonitorConfig> {
        let ps = |ns: f64| (ns * 1000.0).round() as Time;
        Some(match name.to_ascii_lowercase().as_str() {
            "vga" => MonitorConfig {
                // 25.175 MHz pixel clock: 800 pixels a line, of which 96
                // sync and 48 back porch come before the 640 visible.
                timing: Timing {
                    line: ps(800.0 / 0.025175),
                    h_start: ps(144.0 / 0.025175),
                    h_active: ps(640.0 / 0.025175),
                    lines: 525,
                    v_start: 35,
                    v_active: 480,
                },
                sync: Sync::Separate,
                sync_active_low: true,
                color: Color::Rgb,
                bits: 1,
                width: 640,
            },
            "ntsc" => MonitorConfig {
                timing: Timing {
                    line: ps(63_556.0),
                    h_start: 10_900 * NS,
                    h_active: 52_600 * NS,
                    lines: 262,
                    v_start: 16,
                    v_active: 240,
                },
                sync: Sync::Composite,
                sync_active_low: true,
                color: Color::Mono,
                bits: 1,
                width: 640,
            },
            "pal" | "secam" => MonitorConfig {
                timing: Timing {
                    line: 64 * US,
                    h_start: 10_500 * NS,
                    h_active: 52 * US,
                    lines: 312,
                    v_start: 20,
                    v_active: 288,
                },
                sync: Sync::Composite,
                sync_active_low: true,
                color: Color::Mono,
                bits: 1,
                width: 640,
            },
            _ => return None,
        })
    }
}

const X_COLOR: u32 = 0x80_00_00;

/// A monitor. Pins: `hsync` and `vsync`, or `sync` (see [`Sync`]); `r`,
/// `g` and `b`, or `video` (see [`Color`]). Unknown color bits show dark
/// red.
#[derive(Clone)]
pub struct Monitor {
    config: MonitorConfig,
    /// The picture being drawn.
    back: Frame,
    /// The last finished picture.
    front: Frame,
    frames: u64,
    /// Start of the current line (its horizontal sync).
    line_start: Time,
    /// Lines since vertical sync.
    line: u32,
    /// The color showing since `painted`.
    color: u32,
    painted: Time,
    /// Sync levels as last seen (true = in a sync pulse).
    hsync: bool,
    vsync: bool,
    /// Composite sync: when the current pulse began, and the line count
    /// at the last vertical sync.
    pulse_start: Time,
    vsync_seen: bool,
}

impl Monitor {
    pub fn new(config: MonitorConfig) -> Result<Monitor, String> {
        let t = config.timing;
        if config.width == 0 || config.width > 4096 || t.v_active == 0 || t.v_active > 4096 {
            return Err("a monitor's picture is 1 to 4096 pixels each way".into());
        }
        if t.line == 0 || t.h_active == 0 || t.h_start + t.h_active > t.line {
            return Err("the visible part of a line must fit in the line".into());
        }
        if t.v_start + t.v_active > t.lines {
            return Err("the visible lines must fit in the frame".into());
        }
        if !(1..=8).contains(&config.bits) {
            return Err("a monitor takes 1 to 8 bits per color".into());
        }
        let frame = Frame::new(config.width, t.v_active as usize);
        Ok(Monitor {
            config,
            back: frame.clone(),
            front: frame,
            frames: 0,
            line_start: 0,
            line: 0,
            color: 0,
            painted: 0,
            hsync: false,
            vsync: false,
            pulse_start: 0,
            vsync_seen: false,
        })
    }

    pub fn config(&self) -> &MonitorConfig {
        &self.config
    }

    /// The last finished picture.
    pub fn frame(&self) -> &Frame {
        &self.front
    }

    /// The number of pictures finished so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The picture as drawn so far, for a still or slow-running circuit.
    pub fn drawing(&self) -> &Frame {
        &self.back
    }

    /// Paints from `painted` up to `now` in the current color, letting the
    /// beam run on by itself where sync pulses are missing.
    fn paint_until(&mut self, now: Time) {
        let t = self.config.timing;
        // No horizontal sync for a line and a half: the beam flies back on
        // its own, as a CRT's oscillator would.
        while now.saturating_sub(self.line_start) > t.line + t.line / 2 {
            let end = self.line_start + t.line;
            self.paint_span(self.painted.max(self.line_start), end);
            self.painted = end;
            self.next_line(end);
            if now - end > 4 * t.line * t.lines as Time {
                // Nothing for several frames: skip ahead.
                self.line_start = now - (now - end) % t.line;
                break;
            }
        }
        self.paint_span(self.painted, now);
        self.painted = now;
    }

    fn paint_span(&mut self, from: Time, to: Time) {
        let t = self.config.timing;
        let Some(row) = self.line.checked_sub(t.v_start).filter(|&r| r < t.v_active) else { return };
        let column = |time: Time| -> usize {
            let into = time.saturating_sub(self.line_start).saturating_sub(t.h_start);
            ((into as u128 * self.config.width as u128) / t.h_active as u128).min(self.config.width as u128)
                as usize
        };
        let (x0, x1) = (column(from), column(to));
        if x1 > x0 {
            let start = row as usize * self.config.width;
            self.back.pixels[start + x0..start + x1].fill(self.color);
        }
    }

    fn next_line(&mut self, at: Time) {
        self.line_start = at;
        self.line += 1;
        let lines = self.config.timing.lines;
        if self.line >= lines + lines / 2 {
            // No vertical sync: the beam returns to the top on its own.
            self.next_frame();
        }
    }

    fn next_frame(&mut self) {
        self.line = 0;
        self.front.pixels.copy_from_slice(&self.back.pixels);
        self.frames += 1;
    }

    fn level(&self, l: Logic) -> bool {
        (l == Logic::One) != self.config.sync_active_low
    }

    fn read_color(&self, ctx: &EvalContext<'_>, first: usize) -> u32 {
        let bits = self.config.bits;
        let max = (1u64 << bits) - 1;
        let channel = |v: &Value| -> Option<u32> { v.to_u64().map(|n| (n * 255 / max) as u32) };
        match self.config.color {
            Color::Rgb => {
                match (
                    channel(ctx.input(first)),
                    channel(ctx.input(first + 1)),
                    channel(ctx.input(first + 2)),
                ) {
                    (Some(r), Some(g), Some(b)) => (r << 16) | (g << 8) | b,
                    _ => X_COLOR,
                }
            }
            Color::Mono => channel(ctx.input(first)).map_or(X_COLOR, |y| (y << 16) | (y << 8) | y),
        }
    }

    fn color_pin(&self) -> usize {
        match self.config.sync {
            Sync::Separate => 2,
            Sync::Composite => 1,
        }
    }
}

impl Component for Monitor {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "monitor"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = match self.config.sync {
            Sync::Separate => vec![PinSpec::input("hsync", 1), PinSpec::input("vsync", 1)],
            Sync::Composite => vec![PinSpec::input("sync", 1)],
        };
        let bits = self.config.bits;
        match self.config.color {
            Color::Rgb => {
                pins.extend(["r", "g", "b"].map(|n| PinSpec::input(n, bits)));
            }
            Color::Mono => pins.push(PinSpec::input("video", bits)),
        }
        pins
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.color = self.read_color(ctx, self.color_pin());
        self.hsync = self.level(ctx.input(0).get(0));
        if self.config.sync == Sync::Separate {
            self.vsync = self.level(ctx.input(1).get(0));
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        self.paint_until(now);
        self.color = self.read_color(ctx, self.color_pin());
        let line = self.config.timing.line;
        match self.config.sync {
            Sync::Separate => {
                let h = self.level(ctx.input(0).get(0));
                let v = self.level(ctx.input(1).get(0));
                if v && !self.vsync {
                    self.next_frame();
                }
                if h && !self.hsync {
                    self.next_line(now);
                }
                (self.hsync, self.vsync) = (h, v);
            }
            Sync::Composite => {
                let s = self.level(ctx.input(0).get(0));
                if s && !self.hsync {
                    self.pulse_start = now;
                    // Equalizing pulses come at half lines: only a pulse
                    // near the end of a line starts a new one.
                    if now - self.line_start >= line * 3 / 4 {
                        self.next_line(now);
                    }
                } else if !s && self.hsync {
                    let long = now - self.pulse_start > line / 4;
                    if long && !self.vsync_seen {
                        self.next_frame();
                    }
                    self.vsync_seen = long || (self.vsync_seen && self.line < 8);
                }
                self.hsync = s;
            }
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        Some(self)
    }
}

impl Device for Monitor {
    /// The last finished picture, or until there is one, the one being
    /// drawn. A CRT is 4:3 whatever its pixel count.
    fn picture(&mut self) -> Option<Picture<'_>> {
        Some(match self.frames {
            0 => self.back.picture(u64::MAX, 4.0 / 3.0),
            n => self.front.picture(n, 4.0 / 3.0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clock, Input};
    use dls_core::{Circuit, NullObserver, Simulator};

    /// A test-pattern generator: per line, `bars` color bars, as a part
    /// that wakes itself at each change.
    #[derive(Clone)]
    struct Pattern {
        timing: Timing,
        bars: u32,
        line: u32,
        step: u32,
    }

    impl Component for Pattern {
        dls_core::snapshot_by_clone!();

        fn type_name(&self) -> &'static str {
            "pattern"
        }
        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::output("hsync", 1), PinSpec::output("vsync", 1), PinSpec::output("r", 1)]
        }
        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            // Steps: 0 = sync on, 1 = sync off, then the bars.
            let t = self.timing;
            let low = Value::from_u64(1, 0);
            let high = Value::from_u64(1, 1);
            match self.step {
                0 => {
                    ctx.drive_after(0, low.clone(), 0);
                    let v = if self.line == 0 { low } else { high };
                    ctx.drive_after(1, v, 0);
                    ctx.wake_after(t.h_start);
                }
                s if s <= self.bars => {
                    ctx.drive_after(0, high, 0);
                    ctx.drive_after(2, Value::from_u64(1, (s % 2) as u64), 0);
                    ctx.wake_after(t.h_active / self.bars as Time);
                }
                _ => {
                    ctx.drive_after(2, low, 0);
                    ctx.wake_after(t.line - t.h_start - t.h_active);
                    self.line = (self.line + 1) % t.lines;
                    self.step = 0;
                    return;
                }
            }
            self.step += 1;
        }
    }

    fn small_vga() -> MonitorConfig {
        MonitorConfig {
            timing: Timing {
                line: 10 * US,
                h_start: 2 * US,
                h_active: 8 * US,
                lines: 20,
                v_start: 2,
                v_active: 16,
            },
            sync: Sync::Separate,
            sync_active_low: true,
            color: Color::Rgb,
            bits: 1,
            width: 16,
        }
    }

    #[test]
    fn draws_what_the_signals_say() {
        let config = small_vga();
        let mut c = Circuit::new("tv");
        let (h, v, r, g) = (
            c.add_net("h", 1).unwrap(),
            c.add_net("v", 1).unwrap(),
            c.add_net("r", 1).unwrap(),
            c.add_net("g", 1).unwrap(),
        );
        let pattern = Pattern { timing: config.timing, bars: 4, line: 0, step: 0 };
        c.add_part("gen", Box::new(pattern), &[("hsync", h), ("vsync", v), ("r", r)]).unwrap();
        c.add_part("g", Box::new(Input::new(Value::zero(1))), &[("out", g)]).unwrap();
        c.add_part(
            "tv",
            Box::new(Monitor::new(config).unwrap()),
            &[("hsync", h), ("vsync", v), ("r", r), ("g", g), ("b", g)],
        )
        .unwrap();
        let mut sim = Simulator::new(c);
        let tv = sim.part("tv").unwrap();
        // Until a picture is finished, the one being drawn shows.
        assert_eq!(sim.devices(), [tv]);
        let drawing = sim.device(tv).unwrap().picture().unwrap();
        assert_eq!((drawing.width, drawing.height, drawing.frames), (16, 16, u64::MAX));
        sim.run_for(3 * 20 * 10 * US, &mut NullObserver).unwrap();
        let picture = sim.device(tv).unwrap().picture().unwrap();
        assert!(picture.frames >= 2 && picture.aspect == 4.0 / 3.0, "{picture:?}");
        let shown = picture.pixels.to_vec();
        let monitor = sim.component(tv).unwrap().downcast_ref::<Monitor>().unwrap();
        assert_eq!(shown, monitor.frame().pixels);
        assert!(monitor.frames() >= 2, "{} frames", monitor.frames());
        let f = monitor.frame();
        // Four bars of four pixels: red, black, red, black.
        let red = 0xff0000;
        let row: Vec<u32> = f.pixels[5 * 16..6 * 16].to_vec();
        assert_eq!(row, [[red; 4], [0; 4], [red; 4], [0; 4]].concat());
        assert!(f.pixels.chunks(16).all(|r| r == row.as_slice()), "every line the same");
    }

    #[test]
    fn runs_on_without_sync() {
        // A 1-bit "video" clock with no sync at all still fills frames.
        let mut config = small_vga();
        config.sync = Sync::Composite;
        config.color = Color::Mono;
        let mut c = Circuit::new("tv");
        let (s, video) = (c.add_net("s", 1).unwrap(), c.add_net("video", 1).unwrap());
        c.add_part("sync", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", s)]).unwrap();
        c.add_part("osc", Box::new(Clock::with_period(4 * US)), &[("out", video)]).unwrap();
        c.add_part("tv", Box::new(Monitor::new(config).unwrap()), &[("sync", s), ("video", video)]).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(200 * 10 * US, &mut NullObserver).unwrap();
        let tv = sim.part("tv").unwrap();
        let monitor = sim.component(tv).unwrap().downcast_ref::<Monitor>().unwrap();
        assert!(monitor.frames() >= 3, "{} frames", monitor.frames());
        assert!(monitor.frame().pixels.contains(&0xffffff));
    }

    #[test]
    fn standards_are_consistent() {
        for name in ["vga", "ntsc", "pal", "secam"] {
            let config = MonitorConfig::standard(name).unwrap();
            Monitor::new(config).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let vga = MonitorConfig::standard("VGA").unwrap();
        // 31.47 kHz lines, 59.94 Hz frames.
        assert_eq!(vga.timing.line / NS, 31_777);
        assert!(MonitorConfig::standard("hdmi").is_none());
    }
}
