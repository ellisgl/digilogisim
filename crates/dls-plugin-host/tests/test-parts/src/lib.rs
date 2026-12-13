//! Parts that try the plugin host (`dls-plugin-host`), whose tests build
//! this crate as a WASM module and load it.

use std::hint::black_box;

use dls_plugin_api::{ChipInfo, ChipParams, Component, EvalContext, Logic, NS, ParamInfo, PinSpec, Value};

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
];
