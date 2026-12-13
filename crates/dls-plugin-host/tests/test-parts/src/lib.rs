//! Parts that try the plugin host (`dls-plugin-host`), whose tests build
//! this crate as a WASM module and load it.

use std::hint::black_box;

use dls_plugin_api::{ChipInfo, ChipParams, Component, EvalContext, Logic, ParamInfo, PinSpec, Value};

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

const HOW: ParamInfo = ParamInfo {
    name: "how",
    default: "loop",
    description: "How it never returns",
    choices: &["loop", "deep"],
};

dls_plugin_api::plugin![ChipInfo::new("stuck", "Test", "Never returns once go is 1", &[HOW], stuck)];
