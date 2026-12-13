//! Parts that try the plugin host (`dls-plugin-host`), whose tests build
//! this crate as a WASM module and load it.

use std::hint::black_box;

use dls_plugin_api::{
    ChipInfo, ChipParams, Component, Device, EvalContext, Logic, NS, ParamInfo, Picture, PinSpec, Value,
};

/// Passes `go` on to `q`, until `go` is 1: then it never returns.
#[derive(Clone)]
pub struct Stuck {
    /// Calls itself without end, rather than looping.
    deep: bool,
}

/// Calls itself until the stack runs out.
#[allow(unconditional_recursion)]
fn fall(depth: u64) -> u64 {
    black_box(fall(black_box(depth) + 1)) + 1
}

impl Component for Stuck {
    dls_plugin_api::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "stuck"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("go", 1), PinSpec::output("q", 1)]
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let go = ctx.input(0).get(0);
        if go == Logic::One {
            if self.deep {
                black_box(fall(0));
            }
            loop {
                black_box(());
            }
        }
        ctx.drive(1, Value::bit(go));
    }
}

fn stuck(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    Ok(Box::new(Stuck { deep: p.get("how") == "deep" }))
}

/// A relay contact: `a` and `b` are joined while `on` is 1, each
/// carrying what the rest of the other's net drives, strong and weak,
/// after 2 ns; open otherwise.
#[derive(Clone)]
pub struct Relay {
    pub width: u32,
}

impl Component for Relay {
    dls_plugin_api::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "relay"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("on", 1), PinSpec::pass("a", self.width), PinSpec::pass("b", self.width)]
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let z = Value::z(self.width);
        let open = (z.clone(), z);
        let (from_a, from_b) = if ctx.input(0).get(0) == Logic::One {
            (ctx.others(1), ctx.others(2))
        } else {
            (open.clone(), open)
        };
        ctx.drive_pass(2, from_a.0, from_a.1, 2 * NS);
        ctx.drive_pass(1, from_b.0, from_b.1, 2 * NS);
    }
}

fn relay(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    match p.number("width")? {
        width @ 1..=128 => Ok(Box::new(Relay { width: width as u32 })),
        width => Err(format!("width: {width} is not 1 to 128")),
    }
}

/// A row of lamps and a key: the bits of `d` show as a picture one pixel
/// high, bit 0 at the left, and the last key typed is on `q`.
#[derive(Clone)]
pub struct Console {
    pixels: Vec<u32>,
    /// How many times the picture has changed.
    frames: u64,
    key: u8,
}

impl Console {
    pub fn new(width: u32) -> Console {
        Console { pixels: vec![Console::UNKNOWN; width as usize], frames: 0, key: 0 }
    }

    pub const LIT: u32 = 0xff2010;
    pub const DARK: u32 = 0x301008;
    pub const UNKNOWN: u32 = 0x808080;
}

impl Component for Console {
    dls_plugin_api::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "console"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("d", self.pixels.len() as u32), PinSpec::output("q", 8)]
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let d = ctx.input(0);
        let pixels: Vec<u32> = (0..d.width())
            .map(|bit| match d.get(bit) {
                Logic::One => Console::LIT,
                Logic::Zero => Console::DARK,
                _ => Console::UNKNOWN,
            })
            .collect();
        if pixels != self.pixels {
            self.pixels = pixels;
            self.frames += 1;
        }
        ctx.drive(1, Value::from_u64(8, self.key.into()));
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        Some(self)
    }
}

impl Device for Console {
    fn picture(&mut self) -> Option<Picture<'_>> {
        let width = self.pixels.len();
        Some(Picture { width, height: 1, pixels: &self.pixels, frames: self.frames, aspect: width as f32 })
    }

    fn takes_keys(&self) -> bool {
        true
    }

    fn key(&mut self, code: u8) {
        self.key = code;
    }
}

fn console(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    match p.number("width")? {
        width @ 1..=128 => Ok(Box::new(Console::new(width as u32))),
        width => Err(format!("width: {width} is not 1 to 128")),
    }
}

const WIDTH: ParamInfo = ParamInfo { name: "width", default: "1", description: "Bits", choices: &[] };

const HOW: ParamInfo = ParamInfo {
    name: "how",
    default: "loop",
    description: "How it never returns",
    choices: &["loop", "deep"],
};

dls_plugin_api::plugin![
    ChipInfo::new("stuck", "Test", "Never returns once go is 1", &[HOW], stuck),
    ChipInfo::new("relay", "Test", "A contact closed while on is 1", &[WIDTH], relay),
    ChipInfo::new("console", "Test", "Lamps for the bits of d, and the last key typed", &[WIDTH], console),
];
