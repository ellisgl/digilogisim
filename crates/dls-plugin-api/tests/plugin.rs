//! A crate that uses the API as a plugin would.

use std::path::Path;

use dls_plugin_api::{ChipInfo, ChipParams, Component, EvalContext, PinSpec, Value};

/// Drives 1, always.
struct High;

impl Component for High {
    fn type_name(&self) -> &'static str {
        "high"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("y", 1)]
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive(0, Value::from_u64(1, 1));
    }
}

fn high(_: &ChipParams) -> Result<Box<dyn Component>, String> {
    Ok(Box::new(High))
}

dls_plugin_api::plugin![ChipInfo::new("api_test_high", "Tests", "Drives 1", &[], high)];

/// The macro names the crate it is used in, and the library finds the
/// chips once the plugin is installed.
#[test]
fn a_plugin_is_the_crate_that_declares_it() {
    assert_eq!(PLUGIN.package, "dls-plugin-api");
    assert_eq!(PLUGIN.krate, "plugin");
    assert_eq!(PLUGIN.version, env!("CARGO_PKG_VERSION"));
    assert!(Path::new(PLUGIN.path).join("Cargo.toml").is_file());
    assert!(dls_plugin_api::chip("api_test_high").is_none());
    dls_plugin_api::install(&PLUGIN).unwrap();
    let chip = dls_plugin_api::chip("api_test_high").unwrap();
    assert_eq!(chip.build(&Default::default()).unwrap().type_name(), "high");
    assert!(dls_plugin_api::installed().iter().any(|p| std::ptr::eq(*p, &PLUGIN)));
}
