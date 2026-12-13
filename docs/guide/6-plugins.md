# Tutorial 6: a chip written in Rust

Some parts are easier to write as code than to build from gates: a CPU, a video chip, a sound generator. A **plugin** is a Rust library that adds such parts to Digilogisim, as chips. A circuit then uses a plugin's chip like any other, by its name.

In this tutorial you write a plugin with one chip, `parity`, build it as a WASM module, and load it into `dls` and the editor. The chip's output, `p`, is 1 when an odd number of its input bits are 1. Together, the input and `p` always have an even number of 1s. Memory and serial links use parity like this to catch a bit that flipped.

You need [Rust](https://rustup.rs/), and the WebAssembly target for it:

```sh
rustup target add wasm32-unknown-unknown
```

## Make the crate

```sh
cargo new --lib parity-plugin
cd parity-plugin
```

Replace `Cargo.toml` with:

```toml
[package]
name = "parity-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["lib", "cdylib"]

[features]
wasm = []

[dependencies]
dls-plugin-api = { git = "https://github.com/ellisgl/digilogisim" }
```

`crate-type` builds the crate both as a Rust library and as a WASM module. The `wasm` feature turns on the code that a module needs, and nothing else.

Build the plugin against the same version of Digilogisim as the editor and `dls` that will load it. To build against a release, add its tag, such as `tag = "v0.6.0"`, after the `git` address.

## Write the chip

Replace `src/lib.rs` with:

```rust
//! A Digilogisim plugin with one chip: `parity`, the even parity of a bus.

use dls_plugin_api::{ChipInfo, ChipParams, Component, Delay, EvalContext, NS, ParamInfo, PinSpec, Value};

/// The even parity of `d`, on `p`: 1 when an odd number of `d`'s bits
/// are 1, so that `d` and `p` together have an even number.
#[derive(Clone)]
pub struct Parity {
    width: u32,
}

impl Component for Parity {
    dls_plugin_api::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "parity"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("d", self.width), PinSpec::output("p", 1)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(10 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let p = match ctx.input(0).to_u64() {
            Some(d) => Value::from_u64(1, d.count_ones() as u64 & 1),
            None => Value::x(1),
        };
        ctx.drive(1, p);
    }
}

fn parity(params: &ChipParams) -> Result<Box<dyn Component>, String> {
    match params.number("width")? {
        width @ 1..=64 => Ok(Box::new(Parity { width: width as u32 })),
        width => Err(format!("width: {width} is not 1 to 64")),
    }
}

const PARAMS: &[ParamInfo] =
    &[ParamInfo { name: "width", default: "8", description: "Bits in d, 1 to 64", choices: &[] }];

dls_plugin_api::plugin![ChipInfo::new("parity", "Plugins", "Even parity of a bus", PARAMS, parity)];
```

Here is what each piece does:

* `Parity` is the part. It implements `Component`, the trait that every part in Digilogisim implements, the built-in ones too.
* `pins` lists the part's pins, in order, with their widths: an input `d` and a 1-bit output `p`. Elsewhere, pins are numbered in this order: `ctx.input(0)` is `d`, and `ctx.drive(1, ...)` drives `p`.
* `evaluate` runs whenever an input changes. It reads `d` and drives `p`. A part sees the four values a wire can carry: 0, 1, `X` (unknown) and `Z` (not driven). `to_u64` gives `None` if any bit is `X` or `Z`, and then the parity is unknown too: `Value::x(1)`.
* `default_delay` sets how long the output takes to follow the input: 10ns, as for the built-in gates. Without it, a chip's output changes at once. A circuit file can give one part a delay of its own, as `delay: "5ns"`.
* `snapshot_by_clone!` lets the editor copy the part, which it needs to go back in time.
* `parity` builds the part from its parameters. It refuses a width it cannot handle, with a message the editor shows.
* `PARAMS` lists the parameters, with their defaults. The editor shows them in Properties.
* `plugin!` lists the plugin's chips: each with its name, its palette group, a description, its parameters, and the function that builds it.

## Build the module

```sh
cargo build --release --target wasm32-unknown-unknown --features wasm
```

The module is `target/wasm32-unknown-unknown/release/parity_plugin.wasm`, about 100 KB.

## Use it in a circuit

Save this as `parity.ron`, beside the `parity-plugin` folder:

```ron
// The parity chip of parity-plugin, on an 8-bit switch.
Circuit(
    format_version: 3,
    name: "parity",
    nets: { "d": 8, "p": 1 },
    parts: {
        "data": (kind: Input(width: 8), pins: { "out": "d" }),
        "check": (kind: Chip(name: "parity"), pins: { "d": "d", "p": "p" }),
        "odd": (kind: Led, pins: { "in": "p" }),
    },
    tests: [
        Table(
            name: "parity",
            inputs: ["data"],
            outputs: ["odd"],
            rows: ["0 | 0", "1 | 1", "3 | 0", "0b10110000 | 1", "0xff | 0"],
        ),
    ],
)
```

`dls --plugin` loads a module before it does anything else:

```console
$ dls --plugin parity-plugin/target/wasm32-unknown-unknown/release/parity_plugin.wasm test parity.ron
parity.ron:
  ok      parity (5 checks)
1 passed, 0 failed
```

Without the module, `dls` says what is missing:

```console
$ dls test parity.ron
parity.ron:
  FAILED  parity (1 failed, 0 checks)
          cannot build the circuit: part "check": there is no chip called "parity" (a plugin's chip needs its plugin, built into the program or loaded as a module)
0 passed, 1 failed
```

`--plugin` can be given more than once, to load several plugins. It works with every `dls` command.

## Load it in the editor

1. Choose **File > Plugins > Load plugin...** and pick `parity_plugin.wasm`.
2. The palette gets a **Plugins** group, with **parity** in it. Place it like any other part. Its **width** parameter is in Properties.
3. Open `parity.ron`. It simulates, and its test passes.

**File > Plugins** lists the plugins loaded. The editor remembers them, and loads them again when it next starts. To stop that, click **Don't load at start** in the same menu. The editor in the browser loads plugins the same way, but forgets them when the page closes.

A module runs in a sandbox: it can't read files or reach the network, whoever wrote it.

## Test it in Rust

A plugin crate can run a circuit's tests in its own `cargo test`. Add this to `Cargo.toml`:

```toml
[dev-dependencies]
dls-format = { git = "https://github.com/ellisgl/digilogisim" }
```

And this as `tests/circuit.rs`:

```rust
#[test]
fn parity_ron_passes_its_tests() {
    dls_plugin_api::install(&parity_plugin::PLUGIN).unwrap();
    let file = dls_format::CircuitFile::load("../parity.ron").unwrap();
    for report in file.run_tests() {
        assert!(report.passed(), "{report}");
    }
}
```

`install` adds the plugin's chips to the program, as loading the module does.

## Going further

* **Speed.** A plugin can also be built into a program, rather than loaded. A built-in chip runs as fast as the built-in parts, and `dls compile` builds it into compiled programs. It can also give two-state code for compiled programs (`has_bits` and `eval_bits`), and have that code written out in place (`codegen`). [`examples/plugins/lfsr-noise`](../../examples/plugins/lfsr-noise) does all of this, and its `examples` folder has the editor and `dls` with the plugin built in, each a few lines long.
* **State.** A chip with memory, such as a register, keeps it in its struct. It says it is sequential (`is_sequential`), and sets itself up in `init`. The lfsr chip is one.
* **Screens and keyboards.** A chip can show a picture in a window of its own, as the monitor does, and take what is typed, as the keyboard does. It gives a `Device` (`Component::device`) with a `picture` or a `key` method, or both.
* **Switch contacts.** A chip can have pins that pass signals both ways (`PinSpec::pass`), as a switch has.
* **A chip that never returns.** A chip in a module that loops forever is stopped after about a second. The status bar says so, the plugin's chips give `X`, and Reset starts the plugin again.
* **Not yet.** A plugin's chip can't make sound, or be a serial port, a joystick, a mouse or a MIDI device: the editor plays only its own parts of those kinds.

The documentation of `dls-plugin-api` describes every method of `Component`. To read it, run `cargo doc --open -p dls-plugin-api` in the Digilogisim source.
