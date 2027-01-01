//! Each chip checked against its datasheet's function table.
//!
//! A table is a list of rows `"inputs => outputs"`. Inputs are applied in
//! order: `PIN=v` sets a pin to 0, 1 or z (bidirectional pins are driven
//! through a tri-state buffer, so `z` lets the chip drive them); `^PIN`
//! makes a rising edge (0 then 1), `vPIN` a falling edge, and `pPIN` a
//! whole pulse (0, 1, 0). Outputs are then checked: `PIN=0`, `1`, `z` or
//! `x`. Inputs not mentioned start at 0.

use std::collections::{BTreeMap, HashMap};

use dls_core::{Circuit, Logic, NetId, NullObserver, PartId, Simulator, US, Value};

use super::*;
use crate::{Input, TriState};

struct Dut {
    sim: Simulator,
    inputs: HashMap<String, PartId>,
    /// Enables of the drivers on bidirectional pins.
    enables: HashMap<String, PartId>,
    nets: HashMap<String, NetId>,
}

fn bit(text: &str) -> Value {
    Value::bit(Logic::from_char(text.chars().next().unwrap()).unwrap())
}

impl Dut {
    fn new(name: &str, family: &Family) -> Dut {
        let def = all().find(|d| d.name == name).unwrap_or_else(|| panic!("no chip {name}"));
        let chip = DipChip::new(def, family);
        let mut c = Circuit::new(name);
        let mut conns = Vec::new();
        for p in &chip.pins {
            let net = c.add_net(p.name, 1).unwrap();
            if matches!(p.kind, DipPinKind::Input | DipPinKind::Bidir) {
                let value = c.add_net(format!("{}.value", p.name), 1).unwrap();
                c.add_part(format!("in.{}", p.name), Box::new(Input::new(bit("0"))), &[("out", value)])
                    .unwrap();
                if p.kind == DipPinKind::Bidir {
                    let en = c.add_net(format!("{}.en", p.name), 1).unwrap();
                    c.add_part(format!("en.{}", p.name), Box::new(Input::new(bit("0"))), &[("out", en)])
                        .unwrap();
                    let buf = TriState::new(1);
                    c.add_part(
                        format!("buf.{}", p.name),
                        Box::new(buf),
                        &[("in", value), ("en", en), ("out", net)],
                    )
                    .unwrap();
                } else {
                    let buf = crate::Buffer::new(1);
                    c.add_part(format!("buf.{}", p.name), Box::new(buf), &[("in", value), ("out", net)])
                        .unwrap();
                }
            }
            conns.push((p.name.to_string(), net));
        }
        let names: Vec<String> = chip.pins.iter().map(|p| p.name.to_string()).collect();
        let conns: Vec<(&str, NetId)> = conns.iter().map(|(n, id)| (n.as_str(), *id)).collect();
        c.add_part("dut", Box::new(chip), &conns).unwrap();
        let mut sim = Simulator::new(c);
        let mut inputs = HashMap::new();
        let mut enables = HashMap::new();
        let mut nets = HashMap::new();
        for n in names {
            if let Some(id) = sim.part(&format!("in.{n}")) {
                inputs.insert(n.clone(), id);
            }
            if let Some(id) = sim.part(&format!("en.{n}")) {
                enables.insert(n.clone(), id);
            }
            nets.insert(n.clone(), sim.net(&n).unwrap());
        }
        sim.run_for(10 * US, &mut NullObserver).unwrap();
        Dut { sim, inputs, enables, nets }
    }

    fn set(&mut self, pin: &str, v: &str) {
        let part = *self.inputs.get(pin).unwrap_or_else(|| panic!("{pin} is not an input"));
        if let Some(&en) = self.enables.get(pin) {
            self.sim.set_input(en, bit(if v == "z" { "0" } else { "1" })).unwrap();
        }
        if v != "z" {
            self.sim.set_input(part, bit(v)).unwrap();
        } else if !self.enables.contains_key(pin) {
            panic!("{pin}: only bidirectional pins can be left floating here");
        }
        self.sim.run_for(10 * US, &mut NullObserver).unwrap();
    }

    fn get(&self, pin: &str) -> char {
        let net = *self.nets.get(pin).unwrap_or_else(|| panic!("no pin {pin}"));
        self.sim.value(net).get(0).to_char().to_ascii_lowercase()
    }

    fn row(&mut self, row: &str) {
        let (inputs, outputs) = row.split_once("=>").unwrap_or((row, ""));
        for token in inputs.split_whitespace() {
            if let Some((pin, v)) = token.rsplit_once('=') {
                self.set(pin, v);
            } else {
                let (edge, pin) = token.split_at(1);
                match edge {
                    "^" => {
                        self.set(pin, "0");
                        self.set(pin, "1");
                    }
                    "v" => {
                        self.set(pin, "1");
                        self.set(pin, "0");
                    }
                    "p" => {
                        self.set(pin, "0");
                        self.set(pin, "1");
                        self.set(pin, "0");
                    }
                    _ => panic!("bad token {token:?}"),
                }
            }
        }
        for token in outputs.split_whitespace() {
            let (pin, want) = token.rsplit_once('=').unwrap_or_else(|| panic!("bad check {token:?}"));
            let got = self.get(pin);
            assert_eq!(got.to_string(), want, "{pin} after `{row}`");
        }
    }
}

/// Runs a function table on chip `name` in its reference family.
fn table(name: &str, rows: &[&str]) {
    let family = &all().find(|d| d.name == name).unwrap().families()[0];
    let mut dut = Dut::new(name, family);
    for row in rows {
        dut.row(row);
    }
}

/// Every input combination of a 2-input gate, for each of its gates.
fn gate2(name: &str, gates: &[(&str, &str, &str)], f: fn(bool, bool) -> bool) {
    let mut rows = Vec::new();
    for &(a, b, y) in gates {
        for (va, vb) in [(false, false), (false, true), (true, false), (true, true)] {
            rows.push(format!("{a}={} {b}={} => {y}={}", va as u8, vb as u8, f(va, vb) as u8));
        }
    }
    table(name, &rows.iter().map(String::as_str).collect::<Vec<_>>());
}

const QUAD: [(&str, &str, &str); 4] =
    [("1A", "1B", "1Y"), ("2A", "2B", "2Y"), ("3A", "3B", "3Y"), ("4A", "4B", "4Y")];

#[test]
fn pinouts_are_well_formed() {
    for def in all() {
        let pins = def.pins();
        assert!(
            matches!(pins.len(), 8 | 14 | 16 | 18 | 20 | 22 | 24 | 28 | 40),
            "{}: {} pins",
            def.name,
            pins.len()
        );
        let mut seen = BTreeMap::new();
        for p in &pins {
            if !matches!(p.kind, DipPinKind::NoConnect) {
                assert!(seen.insert(p.name, p.number).is_none(), "{}: {} twice", def.name, p.name);
            }
        }
        let supplies: Vec<&DipPin> = pins.iter().filter(|p| p.kind == DipPinKind::Power).collect();
        assert_eq!(supplies.len(), 2, "{}: one supply and one ground", def.name);
        assert!(
            pins.iter()
                .any(|p| !matches!(p.kind, DipPinKind::Input | DipPinKind::Power | DipPinKind::NoConnect)),
            "{}: no outputs",
            def.name
        );
        // Standard placement: ground at the last pin of the left side, the
        // supply at the last pin overall, except for the few chips whose
        // datasheets say otherwise.
        let n = pins.len() as u8;
        let odd = ["7476", "7483", "7490", "7493", "4049", "4050"];
        if !odd.contains(&def.name) {
            let ground = pins.iter().find(|p| p.name == "GND" || p.name == "VSS").unwrap();
            let supply = pins.iter().find(|p| p.name == "VCC" || p.name == "VDD").unwrap();
            assert_eq!((ground.number, supply.number), (n / 2, n), "{}: supply pins", def.name);
        }
    }
}

#[test]
fn every_chip_survives_random_inputs() {
    // A cheap generator, so the test needs no extra crates.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for def in all() {
        let family = &def.families()[0];
        let mut dut = Dut::new(def.name, family);
        let inputs: Vec<String> = dut.inputs.keys().cloned().collect();
        for _ in 0..40 {
            let pin = &inputs[next() as usize % inputs.len()];
            let v = ["0", "1", "0", "1", "z"][next() as usize % 5];
            if v == "z" && !dut.enables.contains_key(pin) {
                continue;
            }
            dut.set(pin, v);
        }
    }
}

#[test]
fn floating_inputs_read_high_on_ttl_and_unknown_on_cmos() {
    let mut c = Circuit::new("float");
    let y = c.add_net("y", 1).unwrap();
    let def = all().find(|d| d.name == "7404").unwrap();
    c.add_part("ls", Box::new(DipChip::new(def, &TTL_FAMILIES[0])), &[("1Y", y)]).unwrap();
    let y2 = c.add_net("y2", 1).unwrap();
    c.add_part("hc", Box::new(DipChip::new(def, &TTL_FAMILIES[5])), &[("1Y", y2)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(y).get(0), Logic::Zero, "LS: open input is high");
    assert_eq!(sim.value(y2).get(0), Logic::X, "HC: open input is unknown");
}

#[test]
fn families_set_the_delay() {
    let def = all().find(|d| d.name == "7400").unwrap();
    let ls = DipChip::new(def, &TTL_FAMILIES[0]).default_delay().rise;
    let f = DipChip::new(def, TTL_FAMILIES.iter().find(|f| f.name == "F").unwrap()).default_delay().rise;
    assert_eq!(ls, 10 * dls_core::NS);
    assert!(f < ls);
}

// ---- 7400 series gates --------------------------------------------------

#[test]
fn ttl_gates() {
    gate2("7400", &QUAD, |a, b| !(a && b));
    gate2("7402", &QUAD, |a, b| !(a || b));
    gate2("7408", &QUAD, |a, b| a && b);
    gate2("7432", &QUAD, |a, b| a || b);
    gate2("7486", &QUAD, |a, b| a != b);
}

#[test]
fn open_collector_outputs_only_pull_low() {
    table("7403", &["1A=1 1B=1 => 1Y=0", "1A=0 => 1Y=z"]);
    table("7409", &["1A=1 1B=1 => 1Y=z", "1A=0 => 1Y=0"]);
    table("74266", &["1A=0 1B=0 => 1Y=z", "1A=1 => 1Y=0", "1B=1 => 1Y=z", "4A=1 => 4Y=0"]);
    table("7405", &["1A=1 => 1Y=0", "1A=0 => 1Y=z"]);
    table("7406", &["6A=1 => 6Y=0", "6A=0 => 6Y=z"]);
    table("7407", &["6A=1 => 6Y=z", "6A=0 => 6Y=0"]);
}

#[test]
fn inverters_and_wide_gates() {
    let hex = ["1A=0 2A=1 3A=0 4A=1 5A=0 6A=1 => 1Y=1 2Y=0 3Y=1 4Y=0 5Y=1 6Y=0"];
    table("7404", &hex);
    table("7414", &hex);
    table("7410", &["1A=1 1B=1 1C=1 => 1Y=0", "1C=0 => 1Y=1", "2A=1 2B=1 2C=1 => 2Y=0", "3A=1 3B=1 => 3Y=1"]);
    table("7411", &["1A=1 1B=1 1C=1 => 1Y=1", "1B=0 => 1Y=0", "3A=1 3B=1 3C=1 => 3Y=1"]);
    table("7427", &["1A=0 1B=0 1C=0 => 1Y=1", "1C=1 => 1Y=0", "2A=0 2B=0 2C=0 => 2Y=1"]);
    table("7420", &["1A=1 1B=1 1C=1 1D=1 => 1Y=0", "1D=0 => 1Y=1", "2A=1 2B=1 2C=1 2D=1 => 2Y=0"]);
    table("7421", &["2A=1 2B=1 2C=1 2D=1 => 2Y=1", "2A=0 => 2Y=0"]);
    table("7430", &["A=1 B=1 C=1 D=1 E=1 F=1 G=1 H=1 => Y=0", "E=0 => Y=1"]);
}

#[test]
fn tri_state_buffers() {
    table("74125", &["~1OE=1 => 1Y=z", "~1OE=0 1A=1 => 1Y=1", "1A=0 => 1Y=0", "~4OE=0 4A=1 => 4Y=1"]);
    table("74126", &["1OE=0 => 1Y=z", "1OE=1 1A=1 => 1Y=1", "3OE=1 3A=1 => 3Y=1"]);
    table(
        "74244",
        &["~1G=1 ~2G=1 => 1Y1=z 2Y4=z", "~1G=0 1A1=1 1A4=0 => 1Y1=1 1Y4=0 2Y1=z", "~2G=0 2A3=1 => 2Y3=1"],
    );
    table("74240", &["~1G=0 1A1=1 1A2=0 => 1Y1=0 1Y2=1", "~2G=0 2A4=0 => 2Y4=1"]);
    table("74541", &["~OE1=0 ~OE2=0 A1=1 A8=0 => Y1=1 Y8=0", "~OE2=1 => Y1=z Y8=z"]);
}

#[test]
fn bus_transceiver() {
    table(
        "74245",
        &[
            "~OE=1 A1=z B1=z => A1=z B1=z",
            "~OE=0 DIR=1 A1=1 A8=0 => B1=1 B8=0",
            "A1=z B1=z DIR=0 B1=0 B2=1 => A1=0 A2=1",
            "~OE=1 B1=z B2=z => A1=z A2=z",
        ],
    );
}

// ---- Flip-flops ---------------------------------------------------------

#[test]
fn d_flip_flops_7474() {
    table(
        "7474",
        &[
            "~1PRE=1 ~1CLR=0 => 1Q=0 ~1Q=1",
            "~1CLR=1 ~1PRE=0 => 1Q=1 ~1Q=0",
            "~1PRE=0 ~1CLR=0 => 1Q=1 ~1Q=1",
            "~1PRE=1 ~1CLR=1 1D=0 ^1CLK => 1Q=0 ~1Q=1",
            "1D=1 => 1Q=0",
            "^1CLK => 1Q=1",
            "1D=0 1CLK=0 => 1Q=1",
            "~2PRE=1 ~2CLR=1 2D=1 ^2CLK => 2Q=1 ~2Q=0",
        ],
    );
}

#[test]
fn jk_flip_flops() {
    // Falling-edge J-K: hold, reset, set, toggle.
    let jk = |chip: &str, has_pre: bool| {
        let pre = if has_pre { "~1PRE=1 " } else { "" };
        let rows = [
            format!("{pre}~1CLR=0 => 1Q=0"),
            "~1CLR=1 1J=1 1K=0 1CLK=1 => 1Q=0".to_string(),
            "1CLK=0 => 1Q=1".to_string(),
            "1J=0 1K=0 v1CLK => 1Q=1".to_string(),
            "1J=0 1K=1 v1CLK => 1Q=0".to_string(),
            "1J=1 1K=1 v1CLK => 1Q=1 ~1Q=0".to_string(),
            "v1CLK => 1Q=0 ~1Q=1".to_string(),
            "^1CLK => 1Q=0".to_string(),
        ];
        table(chip, &rows.iter().map(String::as_str).collect::<Vec<_>>());
    };
    jk("7476", true);
    jk("74107", false);
    jk("74112", true);
    table("7476", &["~1CLR=1 ~1PRE=0 => 1Q=1", "~2CLR=0 ~2PRE=1 => 2Q=0 ~2Q=1"]);
}

#[test]
fn a_d_flip_flop_remembers_clocking_in_an_unknown_value() {
    table(
        "7474",
        &[
            "~1PRE=1 ~1CLR=1 1D=1 ^1CLK => 1Q=1",
            "1D=x ^1CLK => 1Q=x ~1Q=x",
            // The falling edge used to bring back the old value.
            "1CLK=0 => 1Q=x ~1Q=x",
            "1D=1 => 1Q=x",
            "^1CLK => 1Q=1 ~1Q=0",
        ],
    );
    // The 4013 used to read an unknown D as 0.
    table("4013", &["1D=x ^1CLK => 1Q=x ~1Q=x", "1CLK=0 => 1Q=x", "1D=0 ^1CLK => 1Q=0 ~1Q=1"]);
}

#[test]
fn an_unknown_preset_or_clear_may_be_asserting() {
    table(
        "7474",
        &[
            // Q=0: a preset that may be asserting leaves Q unknown, and it
            // stays unknown once the preset is released.
            "~1PRE=1 ~1CLR=0 => 1Q=0",
            "~1CLR=1 ~1PRE=x => 1Q=x ~1Q=x",
            "~1PRE=1 => 1Q=x",
            // Q=1: the preset would only set it again.
            "~1PRE=0 => 1Q=1",
            "~1PRE=x => 1Q=1 ~1Q=0",
            // Clear asserted: Q is low either way; Q-bar is high either way
            // (both asserted drives both outputs high).
            "~1PRE=1 ~1CLR=0 ~1PRE=x => 1Q=x ~1Q=1",
            // Q=0: a clear that may be asserting changes nothing.
            "~1PRE=1 ~1CLR=x => 1Q=0 ~1Q=1",
            // Q=1: it leaves Q unknown.
            "~1PRE=0 ~1CLR=1 ~1PRE=1 => 1Q=1",
            "~1CLR=x => 1Q=x ~1Q=x",
            "~1CLR=1 => 1Q=x",
            "~1CLR=0 => 1Q=0 ~1Q=1",
        ],
    );
    table("4013", &["1RESET=1 => 1Q=0", "1RESET=0 1SET=x => 1Q=x ~1Q=x", "1SET=0 => 1Q=x"]);
    table("74112", &["~1PRE=1 ~1CLR=0 => 1Q=0", "~1CLR=x => 1Q=0 ~1Q=1", "~1PRE=x => 1Q=x ~1Q=x"]);
}

#[test]
fn a_jk_flip_flop_keeps_an_unknown_state_unknown() {
    let rows = [
        "~1PRE=1 ~1CLR=0 => 1Q=0",
        "~1CLR=1 1J=1 1K=0 1CLK=1 1J=x v1CLK => 1Q=x",
        // Hold, toggle and the rising edge all keep it unknown.
        "1J=0 1K=0 v1CLK => 1Q=x",
        "1J=1 1K=1 v1CLK => 1Q=x ~1Q=x",
        "^1CLK => 1Q=x",
        // Set or reset makes it known again.
        "1J=1 1K=0 v1CLK => 1Q=1",
        // An unknown K with J high: set or toggle from 1 is 1 or 0.
        "1K=x v1CLK => 1Q=x",
        "1J=0 1K=1 v1CLK => 1Q=0",
        // An unknown J with K low from 0: hold or set.
        "1J=x 1K=0 v1CLK => 1Q=x",
        "1J=0 1K=1 v1CLK => 1Q=0",
        // An unknown K with J low from 0: hold or reset, 0 either way.
        "1J=0 1K=x v1CLK => 1Q=0 ~1Q=1",
    ];
    table("7476", &rows);
    table("74112", &rows);
    table("4027", &["1J=x 1K=0 ^1CLK => 1Q=x", "1J=0 1K=0 ^1CLK => 1Q=x", "1J=0 1K=1 ^1CLK => 1Q=0"]);
}

// ---- Registers and latches ----------------------------------------------

#[test]
fn registers() {
    table(
        "74173",
        &[
            "CLR=1 => 1Q=0 4Q=0",
            "CLR=0 1D=1 4D=1 ~G1=1 ^CLK => 1Q=0",
            "~G1=0 ~G2=0 ^CLK => 1Q=1 4Q=1 2Q=0",
            "~M=1 => 1Q=z",
            "~M=0 ~N=1 => 4Q=z",
            "~N=0 CLR=1 => 1Q=0",
        ],
    );
    table("74174", &["~CLR=0 => 1Q=0", "~CLR=1 1D=1 6D=1 ^CLK => 1Q=1 6Q=1 3Q=0", "~CLR=0 => 6Q=0"]);
    table("74175", &["~CLR=0 => 1Q=0 ~1Q=1", "~CLR=1 4D=1 ^CLK => 4Q=1 ~4Q=0 1Q=0"]);
    table("74273", &["~CLR=0 => 8Q=0", "~CLR=1 1D=1 8D=1 ^CLK => 1Q=1 8Q=1 2Q=0", "1D=0 => 1Q=1"]);
    table("74374", &["~OE=1 => 1Q=z", "~OE=0 1D=1 8D=1 ^CLK => 1Q=1 8Q=1", "~OE=1 => 8Q=z"]);
    table("74377", &["~E=1 1D=1 ^CLK => 1Q=0", "~E=0 ^CLK => 1Q=1", "1D=0 ~E=1 ^CLK => 1Q=1"]);
    table("74574", &["~OE=0 1D=1 8D=1 ^CLK => 1Q=1 8Q=1 2Q=0", "~OE=1 => 1Q=z"]);
    table(
        "74373",
        &["~OE=0 LE=1 1D=1 => 1Q=1", "1D=0 => 1Q=0", "1D=1 LE=0 => 1Q=1", "1D=0 => 1Q=1", "~OE=1 => 1Q=z"],
    );
    table("74573", &["~OE=0 LE=1 8D=1 => 8Q=1", "LE=0 8D=0 => 8Q=1"]);
}

// ---- Counters -----------------------------------------------------------

/// Pulses `clk` `n` times.
fn pulses(clk: &str, n: usize) -> String {
    vec![format!("p{clk}"); n].join(" ")
}

#[test]
fn synchronous_counters() {
    let count_to = |chip: &str, n: usize, q: [&str; 4], rco: u8| {
        let checks: String = q
            .iter()
            .enumerate()
            .map(|(i, name)| format!(" {name}={}", n >> i & 1))
            .collect::<Vec<_>>()
            .join("");
        let rows = [
            "~CLR=0 => QA=0 QD=0".to_string(),
            format!("~CLR=1 ~LOAD=1 ENP=1 ENT=1 {} =>{checks} RCO={rco}", pulses("CLK", n)),
        ];
        table(chip, &rows.iter().map(String::as_str).collect::<Vec<_>>());
    };
    let q = ["QA", "QB", "QC", "QD"];
    count_to("74161", 5, q, 0);
    count_to("74161", 15, q, 1);
    count_to("74163", 15, q, 1);
    count_to("74160", 9, q, 1);
    count_to("74162", 9, q, 1);
    // Rolls over: 16 pulses from 0 back to 0; 10 for the decade counters.
    table(
        "74161",
        &["~CLR=0", &format!("~CLR=1 ~LOAD=1 ENP=1 ENT=1 {} => QA=0 QD=0 RCO=0", pulses("CLK", 16))],
    );
    table("74160", &["~CLR=0", &format!("~CLR=1 ~LOAD=1 ENP=1 ENT=1 {} => QA=0 QD=0", pulses("CLK", 10))]);
    // Enables, synchronous load, and clear timing.
    table(
        "74161",
        &[
            "~CLR=0",
            "~CLR=1 ~LOAD=1 ENP=0 ENT=1 pCLK => QA=0",
            "ENP=1 ENT=0 pCLK => QA=0 RCO=0",
            "A=1 B=0 C=1 D=1 ~LOAD=0 => QA=0",
            "^CLK => QA=1 QB=0 QC=1 QD=1",
            "~CLR=0 => QA=0 QC=0",
        ],
    );
    table("74163", &["~CLR=0", "~CLR=1 ~LOAD=1 ENP=1 ENT=1 pCLK => QA=1", "~CLR=0 => QA=1", "^CLK => QA=0"]);
    // Only at the last count does the carry depend on ENT, known or not.
    table(
        "74160",
        &[
            "~CLR=0 ENT=x => RCO=0",
            "~CLR=1 A=1 B=0 C=0 D=1 ~LOAD=0 ^CLK => QA=1 QD=1 RCO=x",
            "ENT=1 => RCO=1",
            "ENT=0 => RCO=0",
        ],
    );
}

#[test]
fn up_down_counters() {
    for (chip, max) in [("74193", 15), ("74192", 9)] {
        let max_bits: String = ["QA", "QB", "QC", "QD"]
            .iter()
            .enumerate()
            .map(|(i, q)| format!(" {q}={}", max >> i & 1))
            .collect();
        table(
            chip,
            &[
                "CLR=1 => QA=0 QB=0",
                "CLR=0 ~LOAD=1 DOWN=1 UP=0 => ~BO=1 ~CO=1",
                "^UP => QA=1",
                "pUP pUP => QA=1 QB=1",
                "UP=1 => QA=0 QB=0 QC=1",
                "pDOWN pDOWN pDOWN pDOWN => QA=0 QB=0 QC=0",
                "DOWN=0 => ~BO=0",
                // Raising DOWN again is a count-down edge: 0 wraps to the top.
                &format!("DOWN=1 => ~BO=1{max_bits}"),
                "UP=0 => ~CO=0",
                "^UP => QA=0 QB=0 ~CO=1",
                "A=1 B=1 C=0 D=0 ~LOAD=0 => QA=1 QB=1 QC=0",
            ],
        );
    }
}

#[test]
fn ripple_counter_7493() {
    table(
        "7493",
        &[
            "R0(1)=1 R0(2)=1 => QA=0 QB=0",
            "R0(1)=0 CKA=1 CKB=1 => QA=0",
            "vCKA => QA=1",
            "^CKA vCKA => QA=0",
            "vCKB ^CKB vCKB ^CKB vCKB => QB=1 QC=1 QD=0",
        ],
    );
}

// ---- Shift registers ----------------------------------------------------

#[test]
fn shift_registers() {
    table(
        "74164",
        &[
            "~CLR=0 => QA=0 QH=0",
            "~CLR=1 A=1 B=1 ^CLK => QA=1 QB=0",
            "B=0 pCLK => QA=0 QB=1",
            &format!("A=0 {} => QH=1", pulses("CLK", 6)),
            "~CLR=0 => QH=0",
        ],
    );
    table(
        "74165",
        &[
            "A=1 H=0 SH/~LD=0 => QH=0 ~QH=1",
            "SH/~LD=1 SER=0 CLKINH=0 pCLK => QH=0",
            &format!("{} => QH=1", pulses("CLK", 6)),
            // CLK and CLK INH are ORed: raising INH while CLK is low
            // clocks once; after that, CLK pulses are ignored.
            "CLKINH=1 H=1 SH/~LD=0 SH/~LD=1 pCLK => QH=1",
        ],
    );
    table(
        "74194",
        &[
            "~CLR=0 => QA=0",
            "~CLR=1 S0=1 S1=1 A=1 B=0 C=1 D=0 ^CLK => QA=1 QB=0 QC=1 QD=0",
            "S0=1 S1=0 SR=0 pCLK => QA=0 QB=1 QC=0 QD=1",
            "S0=0 S1=1 SL=1 pCLK => QA=1 QB=0 QC=1 QD=1",
            "S0=0 S1=0 pCLK => QA=1 QB=0 QC=1 QD=1",
        ],
    );
    table(
        "74595",
        &[
            "~SRCLR=0 pRCLK ~OE=0 => QA=0",
            "~SRCLR=1 SER=1 pSRCLK => QA=0",
            "pRCLK => QA=1 QB=0",
            "SER=0 pSRCLK pRCLK => QA=0 QB=1",
            &format!("{} => QH'=1", pulses("SRCLK", 6)),
            "~OE=1 => QA=z QH=z",
        ],
    );
}

// ---- Decoders and selectors ---------------------------------------------

#[test]
fn decoders() {
    table(
        "74138",
        &[
            "G1=0 => ~Y0=1 ~Y7=1",
            "G1=1 ~G2A=0 ~G2B=0 A=0 B=0 C=0 => ~Y0=0 ~Y1=1",
            "A=1 B=0 C=1 => ~Y5=0 ~Y0=1",
            "A=1 B=1 C=1 => ~Y7=0",
            "~G2B=1 => ~Y7=1",
        ],
    );
    // The 74238 is the 74138 the other way up: the picked output is high.
    table(
        "74238",
        &[
            "G1=0 => Y0=0 Y7=0",
            "G1=1 ~G2A=0 ~G2B=0 A=0 B=0 C=0 => Y0=1 Y1=0",
            "A=1 B=0 C=1 => Y5=1 Y0=0",
            "A=1 B=1 C=1 => Y7=1",
            "~G2B=1 => Y7=0",
        ],
    );
    table(
        "74139",
        &["~1G=1 => ~1Y0=1", "~1G=0 1A=1 1B=1 => ~1Y3=0 ~1Y0=1", "~2G=0 2A=0 2B=1 => ~2Y2=0 ~2Y1=1"],
    );
    table(
        "74154",
        &["~G1=1 => ~Y0=1", "~G1=0 ~G2=0 => ~Y0=0", "A=1 B=1 C=1 D=1 => ~Y15=0 ~Y0=1", "A=0 => ~Y14=0"],
    );
    table("74151", &["~G=1 => Y=0 W=1", "~G=0 D5=1 A=1 B=0 C=1 => Y=1 W=0", "A=0 => Y=0"]);
    table("74153", &["~1G=1 => 1Y=0", "~1G=0 1C2=1 A=0 B=1 => 1Y=1", "A=1 => 1Y=0", "~2G=0 2C3=1 => 2Y=1"]);
    table("74157", &["~G=1 1A=1 => 1Y=0", "~G=0 S=0 => 1Y=1", "S=1 1B=0 => 1Y=0", "4B=1 => 4Y=1"]);
    table("74158", &["~G=1 => 1Y=1", "~G=0 S=0 1A=1 => 1Y=0"]);
}

#[test]
fn seven_segment_decoders() {
    // a b c d e f g for 0, 1, 6 (no tail), 9 (no tail).
    table(
        "7448",
        &[
            "~LT=1 ~BI=1 ~RBI=1 A=0 B=0 C=0 D=0 => a=1 b=1 c=1 d=1 e=1 f=1 g=0",
            "A=1 => a=0 b=1 c=1 d=0 e=0 f=0 g=0",
            "A=0 B=1 C=1 => a=0 b=0 c=1 d=1 e=1 f=1 g=1",
            "A=1 B=0 C=0 D=1 => a=1 b=1 c=1 d=0 e=0 f=1 g=1",
            "A=1 B=1 C=1 D=1 => a=0 b=0 c=0 d=0 e=0 f=0 g=0",
            "~LT=0 => a=1 g=1",
            "~LT=1 ~BI=0 A=0 B=0 C=0 D=0 => a=0",
            // A zero goes dark by ripple blanking, and ~BI says so to the
            // next digit; any other digit shows.
            "~BI=z ~RBI=0 => a=0 f=0 ~BI=0",
            "A=1 => a=0 b=1 c=1 ~BI=z",
            "A=0 ~RBI=1 => a=1 f=1 g=0 ~BI=z",
            // A lamp test lights it all the same, unless ~BI is pulled low.
            "~RBI=0 ~LT=0 => a=1 g=1 ~BI=z",
            "~BI=0 => a=0 g=0",
            // What is not known.
            "~BI=z ~LT=1 ~RBI=x => a=x g=x",
            "A=1 => a=0 b=1",
            // Tied high, it stays high, and a zero is dark all the same.
            "~BI=1 A=0 ~RBI=0 => a=0 f=0 ~BI=1",
        ],
    );
    // The 7447 sinks current: segment on is 0, off floats.
    table(
        "7447",
        &[
            "~LT=1 ~BI=1 ~RBI=1 A=1 B=0 C=0 D=0 => b=0 c=0 a=z",
            "~BI=z ~RBI=0 A=0 => a=z b=z c=z ~BI=0",
            "A=1 => b=0 c=0 a=z ~BI=z",
        ],
    );
}

#[test]
fn hex_decoder_9368() {
    // a to g for 0 to F, from the datasheet's truth table.
    let shapes = [
        "1111110", "0110000", "1101101", "1111001", "0110011", "1011011", "1011111", "1110000", "1111111",
        "1110011", "1110111", "0011111", "1001110", "0111101", "1001111", "1000111",
    ];
    let digit = |n: usize| format!("A0={} A1={} A2={} A3={}", n & 1, n >> 1 & 1, n >> 2 & 1, n >> 3 & 1);
    let show = |segments: &str| {
        "abcdefg".chars().zip(segments.chars()).map(|(s, v)| format!("{s}={v} ")).collect::<String>()
    };
    let mut rows = vec![];
    for (n, shape) in shapes.iter().enumerate() {
        rows.push(format!("~LE=0 ~RBI=1 {} => {} ~RBO=z", digit(n), show(shape)));
    }
    let (dark, one, zero) = (show("0000000"), show(shapes[1]), show(shapes[0]));
    rows.extend([
        // The latch holds.
        format!("{} => {one}", digit(1)),
        format!("~LE=1 {} => {one}", digit(8)),
        // Only a zero goes dark by ripple blanking, also one that is held.
        format!("~RBI=0 => {one} ~RBO=z"),
        format!("~LE=0 {} => {dark} ~RBO=0", digit(0)),
        format!("~LE=1 {} => {dark} ~RBO=0", digit(8)),
        format!("~RBI=1 => {zero} ~RBO=z"),
        // Pulled low from outside, ~RBO turns off whatever it is.
        format!("~RBO=0 ~LE=0 => {dark}"),
        format!("~RBO=z => {}", show(shapes[8])),
        // What is not known.
        format!("A0=x => {}", show("xxxxxxx")),
        format!("~RBO=0 => {dark}"),
    ]);
    table("9368", &rows.iter().map(String::as_str).collect::<Vec<_>>());
}

// ---- Arithmetic ----------------------------------------------------------

#[test]
fn adder_74283() {
    table(
        "74283",
        &[
            "A1=1 A2=0 A3=1 A4=0 B1=1 B2=1 B3=0 B4=0 C0=0 => S1=0 S2=0 S3=0 S4=1 C4=0",
            "A4=1 B4=1 C0=1 => S1=1 S4=1 C4=1",
        ],
    );
}

#[test]
fn comparator_7485() {
    table(
        "7485",
        &[
            "A3=1 B3=0 => A>Bo=1 A<Bo=0 A=Bo=0",
            "A3=0 B3=1 => A>Bo=0 A<Bo=1",
            "B3=0 A=Bi=1 => A=Bo=1 A>Bo=0 A<Bo=0",
            "A=Bi=0 A>Bi=1 A<Bi=0 => A>Bo=1 A=Bo=0 A<Bo=0",
            "A>Bi=0 A<Bi=1 => A<Bo=1",
            "A>Bi=1 A<Bi=1 => A>Bo=0 A<Bo=0 A=Bo=0",
            "A>Bi=0 A<Bi=0 => A>Bo=1 A<Bo=1 A=Bo=0",
        ],
    );
}

#[test]
fn alu_74181() {
    // Active-high data: Cn high is no carry in, Cn+4 low is a carry out.
    let ops = |a: u8, b: u8, s: u8, m: u8, cn: u8| {
        let mut t = String::new();
        for i in 0..4 {
            t += &format!("A{i}={} B{i}={} ", a >> i & 1, b >> i & 1);
        }
        for i in 0..4 {
            t += &format!("S{i}={} ", s >> i & 1);
        }
        t + &format!("M={m} Cn={cn}")
    };
    let f = |v: u8| (0..4).map(|i| format!(" F{i}={}", v >> i & 1)).collect::<String>();
    let row = |a, b, s, m, cn, out: u8, extra: &str| format!("{} =>{}{extra}", ops(a, b, s, m, cn), f(out));
    let rows = [
        row(5, 3, 9, 0, 1, 8, " Cn+4=1"),            // A plus B
        row(9, 8, 9, 0, 1, 1, " Cn+4=0"),            // 9 + 8 = 17: carry out
        row(5, 3, 9, 0, 0, 9, ""),                   // A plus B plus 1
        row(5, 3, 6, 0, 0, 2, ""),                   // A minus B (6 with carry)
        row(5, 3, 6, 0, 1, 1, ""),                   // A minus B minus 1
        row(5, 3, 15, 0, 1, 4, ""),                  // A minus 1
        row(5, 3, 12, 0, 1, 10, ""),                 // A plus A
        row(0b1100, 0b1010, 6, 1, 1, 0b0110, ""),    // A xor B
        row(0b1100, 0b1010, 11, 1, 1, 0b1000, ""),   // A and B
        row(0b1100, 0b1010, 14, 1, 1, 0b1110, ""),   // A or B
        row(0b1100, 0b1010, 0, 1, 1, 0b0011, ""),    // not A
        row(0b1100, 0b1010, 3, 1, 1, 0, ""),         // 0
        row(0b1100, 0b1010, 12, 1, 1, 15, " A=B=z"), // 1: A=B open-collector high
    ];
    let mut rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    // The logic functions have no carry in, known or not.
    rows.extend(["Cn=x => F0=1 F1=1 F2=1 F3=1", "M=0 => F0=x F1=x F2=x F3=x"]);
    table("74181", &rows);
}

#[test]
fn identity_comparator_74688() {
    table("74688", &["~G=1 => ~P=Q=1", "~G=0 => ~P=Q=0", "P3=1 => ~P=Q=1", "Q3=1 => ~P=Q=0"]);
}

// ---- Memory --------------------------------------------------------------

#[test]
fn ram_74189() {
    table(
        "74189",
        &[
            "~CS=1 ~WE=1 => ~Q1=z",
            "~CS=0 => ~Q1=1 ~Q4=1",
            "A0=1 A3=1 D1=1 D3=1 ~WE=0 => ~Q1=z",
            "~WE=1 => ~Q1=0 ~Q2=1 ~Q3=0 ~Q4=1",
            "A3=0 => ~Q1=1 ~Q3=1",
            "A3=1 ~CS=1 => ~Q1=z",
        ],
    );
}

// ---- Am2900 family --------------------------------------------------------

/// Every input of the Am2902 against the datasheet's truth table, as the
/// reference model has it (see `scripts/am2900_vectors.py`).
#[test]
fn look_ahead_am2902() {
    let mut dut = Dut::new("am2902", &AM2900_FAMILIES[0]);
    let lines: Vec<&str> =
        include_str!("../am2900/vectors/am2902.txt").lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 32);
    for (i, line) in lines.iter().enumerate() {
        dut.set("Cn", if i >> 4 == 1 { "1" } else { "0" });
        for n in 0..4 {
            dut.set(&format!("~G{n}"), if i >> n & 1 == 1 { "1" } else { "0" });
        }
        assert_eq!(line.split(' ').count(), 16);
        for (p, expected) in line.split(' ').enumerate() {
            for n in 0..4 {
                dut.set(&format!("~P{n}"), if p >> n & 1 == 1 { "1" } else { "0" });
            }
            let expected = u8::from_str_radix(expected, 16).unwrap();
            for (bit, pin) in ["Cn+x", "Cn+y", "Cn+z", "~G", "~P"].iter().enumerate() {
                let level = if expected >> bit & 1 == 1 { '1' } else { '0' };
                assert_eq!(dut.get(pin), level, "{pin}, line {i}, ~P = {p:x}");
            }
        }
    }
    // What is known without the unknown inputs: a carry generated in slice
    // 1 goes on whatever comes from below, if slice 2 passes it on.
    table("am2902", &["Cn=x ~G0=x ~P0=x ~G1=0 ~P1=1 ~G2=1 ~P2=0 => Cn+x=x Cn+y=1 Cn+z=1"]);
}

/// Runs a chip through its vectors: on each line what its inputs are, from
/// bit 0 up, and its outputs then, before the clock `CP`, if it has one,
/// rises, with `-` for outputs that are let go.
fn check_vectors(name: &str, inputs: &str, outputs: &str, text: &str) {
    let mut dut = Dut::new(name, &AM2900_FAMILIES[0]);
    let clocked = dut.inputs.contains_key("CP");
    assert_eq!(inputs.split(' ').count() + clocked as usize, dut.inputs.len(), "{name}: every input");
    let mut lines = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let (given, expected) = line.split_once(' ').unwrap();
        let given = u32::from_str_radix(given, 16).unwrap();
        if clocked {
            dut.set("CP", "0");
        }
        for (bit, pin) in inputs.split(' ').enumerate() {
            dut.set(pin, if given >> bit & 1 == 1 { "1" } else { "0" });
        }
        for (group, expected) in outputs.split('|').zip(expected.split(' ')) {
            let value = u32::from_str_radix(expected, 16).ok();
            assert_eq!(value.is_none(), expected == "-");
            for (bit, pin) in group.split(' ').enumerate() {
                let level = value.map_or('z', |v| if v >> bit & 1 == 1 { '1' } else { '0' });
                assert_eq!(dut.get(pin), level, "{name} {pin}, line {lines}: {line}");
            }
        }
        if clocked {
            dut.set("CP", "1");
        }
        lines += 1;
    }
    assert!(lines >= 200, "{name}: {lines} lines");
}

#[test]
fn registers_and_decoders_of_the_am2900_family_agree_with_the_models() {
    let y = "Y0 Y1 Y2 Y3 Y4 Y5 Y6 Y7";
    check_vectors(
        "am2918",
        "D0 D1 D2 D3 ~OE",
        "Q0 Q1 Q2 Q3|Y0 Y1 Y2 Y3",
        include_str!("../am2900/vectors/am2918.txt"),
    );
    check_vectors(
        "am2920",
        "D0 D1 D2 D3 D4 D5 D6 D7 ~E ~CLR ~OE",
        y,
        include_str!("../am2900/vectors/am2920.txt"),
    );
    check_vectors(
        "am2921",
        "A B C ~E1 ~E2 E3 E4 POL ~OE1 ~OE2",
        y,
        include_str!("../am2900/vectors/am2921.txt"),
    );
    check_vectors(
        "am2922",
        "D0 D1 D2 D3 D4 D5 D6 D7 A B C POL ~RE ~CLR ~ME ~OE",
        "Y",
        include_str!("../am2900/vectors/am2922.txt"),
    );
}

/// Unknown inputs of the Am2900 family's registers and decoders.
#[test]
fn the_am2900_family_with_unknown_inputs() {
    table(
        "am2920",
        &[
            "~CLR=1 D0=1 D1=0 ^CP => Y0=1 Y1=0",
            // A clear that may be: a bit of 0 is one of eight here, so all
            // are unknown.
            "~CLR=x => Y0=x",
            "~CLR=0 => Y0=0",
            "~CLR=x => Y0=0",
            "~CLR=1 ~OE=x => Y0=x",
            "~OE=1 => Y0=z",
        ],
    );
    table(
        "am2921",
        &["E3=1 E4=1 A=x => Y0=x Y1=x Y2=0 Y7=0", "~E1=1 => Y0=0 Y1=0", "POL=1 => Y0=1", "POL=x => Y0=x"],
    );
    table("am2922", &["~CLR=1 POL=1 ^CP => Y=0", "D0=x => Y=x", "~ME=1 => Y=0", "~ME=0 D0=0 D1=x => Y=0"]);
}

// ---- 4000 series ----------------------------------------------------------

#[test]
fn cmos_gates() {
    gate2("4001", &QUAD, |a, b| !(a || b));
    gate2("4011", &QUAD, |a, b| !(a && b));
    gate2("4070", &QUAD, |a, b| a != b);
    gate2("4071", &QUAD, |a, b| a || b);
    gate2("4077", &QUAD, |a, b| a == b);
    gate2("4081", &QUAD, |a, b| a && b);
    gate2("4093", &QUAD, |a, b| !(a && b));
    table("4069", &["1A=0 6A=1 => 1Y=1 6Y=0"]);
    table("4049", &["1A=0 6A=1 => 1Y=1 6Y=0"]);
    table("4050", &["1A=0 6A=1 => 1Y=0 6Y=1"]);
    table("4012", &["1A=1 1B=1 1C=1 1D=1 => 1Y=0", "1A=0 => 1Y=1"]);
    table("4082", &["2A=1 2B=1 2C=1 2D=1 => 2Y=1", "2D=0 => 2Y=0"]);
}

#[test]
fn cmos_flip_flops() {
    table(
        "4013",
        &[
            "1RESET=1 => 1Q=0 ~1Q=1",
            "1RESET=0 1SET=1 => 1Q=1",
            "1RESET=1 => 1Q=1 ~1Q=1",
            "1RESET=0 1SET=0 1D=0 ^1CLK => 1Q=0",
            "1D=1 v1CLK => 1Q=0",
            "^1CLK => 1Q=1",
        ],
    );
    table(
        "4027",
        &[
            "1RESET=1 => 1Q=0",
            "1RESET=0 1J=1 1K=0 ^1CLK => 1Q=1",
            "1J=1 1K=1 ^1CLK => 1Q=0",
            "^1CLK => 1Q=1",
            "1J=0 1K=1 v1CLK => 1Q=1",
            "^1CLK => 1Q=0",
            "2SET=1 => 2Q=1",
        ],
    );
    table("4042", &["POL=1 CLK=1 D1=1 => Q1=1 ~Q1=0", "CLK=0 D1=0 => Q1=1", "POL=0 => Q1=0"]);
}

#[test]
fn cmos_counters() {
    table(
        "4017",
        &[
            "RESET=1 => Q0=1 Q1=0 CO=1",
            "RESET=0 CLKINH=0 pCLK => Q0=0 Q1=1",
            &format!("{} => Q5=1 CO=0", pulses("CLK", 4)),
            &format!("{} => Q0=1 CO=1", pulses("CLK", 5)),
            "CLKINH=1 pCLK => Q0=1",
        ],
    );
    table("4020", &["RESET=1 => Q1=0", "RESET=0 ~CLK=1", "v~CLK => Q1=1", "^~CLK v~CLK => Q1=0 Q4=0"]);
    table(
        "4040",
        &[
            "RESET=1",
            &format!("RESET=0 ~CLK=0 {} => Q1=0 Q2=1 Q3=1 Q4=0", pulses("~CLK", 6)),
            "RESET=1 => Q2=0",
        ],
    );
    table("4024", &["RESET=1", &format!("RESET=0 {} => Q1=1 Q2=1 Q3=1", pulses("~CLK", 7))]);
    table(
        "4518",
        &[
            "ARESET=1 => AQ1=0",
            "ARESET=0 AEN=1 pACLK => AQ1=1",
            &format!("{} => AQ1=0 AQ4=0", pulses("ACLK", 9)),
            "ACLK=0 vAEN => AQ1=1",
        ],
    );
    table("4520", &["ARESET=1", &format!("ARESET=0 AEN=1 {} => AQ1=1 AQ4=1", pulses("ACLK", 15))]);
    for (chip, max) in [("4516", 15u8), ("4510", 9)] {
        let q: String = (1..=4).map(|i| format!(" Q{i}={}", max >> (i - 1) & 1)).collect();
        table(
            chip,
            &[
                "RESET=1 => Q1=0",
                "RESET=0 ~CI=0 UP/~DN=1 pCLK => Q1=1 ~CO=1",
                "UP/~DN=0 pCLK => Q1=0 ~CO=0",
                &format!("pCLK =>{q} ~CO=1"),
                "P1=0 P2=1 P3=1 P4=0 PE=1 => Q1=0 Q2=1 Q3=1 Q4=0",
            ],
        );
    }
}

#[test]
fn cmos_shift_registers() {
    table(
        "4015",
        &[
            "ARESET=1 => A1=0",
            "ARESET=0 ADATA=1 ^ACLK => A1=1 A2=0",
            "ADATA=0 pACLK pACLK pACLK => A4=1 A1=0",
        ],
    );
    table(
        "4021",
        &["P8=1 P7=0 P6=1 P/~S=1 => Q8=1 Q7=0 Q6=1", "P/~S=0 SER=0 pCLK => Q8=0 Q7=1", "pCLK => Q8=1"],
    );
    table(
        "4094",
        &[
            "OE=0 => Q1=z",
            "OE=1 STROBE=0 DATA=1 pCLK => Q1=0",
            "STROBE=1 => Q1=1",
            &format!("DATA=0 {} => Q8=1 QS=1", pulses("CLK", 7)),
            "^CLK => QS=0 Q'S=1",
            "vCLK => Q'S=0",
        ],
    );
}

#[test]
fn cmos_decoders_and_adder() {
    table("4028", &["A=1 B=0 C=0 D=0 => Q1=1 Q0=0", "A=1 B=0 C=0 D=1 => Q9=1 Q1=0", "B=1 => Q9=0 Q0=0"]);
    table(
        "4511",
        &[
            "~LT=1 ~BL=1 LE=0 A=1 => a=0 b=1 c=1",
            "LE=1 A=0 => a=0 b=1",
            "LE=0 => a=1 g=0",
            "~BL=0 => a=0",
            "~LT=0 => a=1 g=1",
        ],
    );
    table("4514", &["STROBE=1 A=1 B=1 C=1 D=1 => S15=1 S0=0", "STROBE=0 A=0 => S15=1", "INHIBIT=1 => S15=0"]);
    table("4008", &["A1=1 A4=1 B4=1 CIN=1 => S1=0 S2=1 S4=0 COUT=1"]);
}

#[test]
fn edge_triggered_chips_wake_on_their_own_inputs() {
    for (name, wakes) in super::WAKES {
        let def = all().find(|d| d.name == *name).unwrap_or_else(|| panic!("{name} is a chip"));
        let pins = def.pins();
        for w in wakes.split(' ') {
            assert!(
                pins.iter().any(|p| p.name == w && p.kind == DipPinKind::Input),
                "{name}: {w} is an input"
            );
        }
    }
}

/// A chip's two-state code names every simulated pin once, by what it does,
/// and has at least the chips it is meant for.
#[test]
fn two_state_code_names_each_pin_once() {
    let mut with_code = 0;
    for def in all() {
        let Some(code) = bits::code(def.name) else { continue };
        with_code += 1;
        let named = |list: &[u8]| {
            let mut pins = list.to_vec();
            pins.sort_unstable();
            pins
        };
        let of = |f: fn(DipPinKind) -> bool| -> Vec<u8> {
            def.pins().iter().filter(|p| f(p.kind)).map(|p| p.number).collect()
        };
        let input = |k| matches!(k, DipPinKind::Input | DipPinKind::Bidir);
        let output = |k| {
            matches!(
                k,
                DipPinKind::Output | DipPinKind::TriState | DipPinKind::OpenCollector | DipPinKind::Bidir
            )
        };
        assert_eq!(named(code.inputs), of(input), "{}'s inputs", def.name);
        assert_eq!(named(code.outputs), of(output), "{}'s outputs", def.name);
    }
    assert!(with_code >= 31);
}

/// The sections of a chip work apart: each does the same with the others'
/// inputs left out, and together they are the whole chip.
#[test]
fn a_chips_sections_work_apart() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for code in all().filter_map(|def| bits::code(def.name)) {
        let all_of = |pins: &[u8]| (1u64 << pins.len()) - 1;
        let (inputs, outputs) = (all_of(code.inputs), all_of(code.outputs));
        let (mut read, mut driven) = (0, 0);
        for &(i, o) in code.sections {
            assert_eq!(driven & o & outputs, 0, "{}: an output of two sections", code.chip);
            read |= i & inputs;
            driven |= o & outputs;
        }
        assert_eq!((read, driven), (inputs, outputs), "{}", code.chip);
        let mut whole = 0;
        let mut apart = vec![0; code.sections.len()];
        for _ in 0..1000 {
            let (x, rose) = (random() & inputs, random() & random() & code.clocks);
            let (v, en) = (code.eval)(x, rose, &mut whole);
            for (&(i, o), state) in code.sections.iter().zip(&mut apart) {
                let (v1, en1) = (code.eval)(x & i, rose & i, state);
                assert_eq!((v1 & o, en1 & o), (v & o, en & o), "{} for {x:#x}", code.chip);
            }
        }
    }
}

/// Every chip's two-state code drives what its simulation code does, for
/// random inputs, wherever the simulation drives a known level or lets go.
#[test]
fn two_state_code_matches_the_simulation() {
    use dls_core::BitIo;
    use dls_core::sim::host::PartHost;
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for def in all() {
        let family = &TTL_FAMILIES[0];
        let mut four = DipChip::new(def, family);
        let mut two = DipChip::new(def, family);
        let pins = four.pins();
        let mut host = PartHost::new(&pins);
        let n = pins.len();
        let (mut values, floating) = (vec![0u64; n], vec![0u64; n]);
        let mut out = vec![(0u64, 0u64); n];
        // The engine's part: the chip is told which of its rising clocks
        // have risen (see `Component::rising_clocks`).
        let clocks = two.rising_clocks();
        let mut seen = 0u64;
        for step in 0..400 {
            for (i, p) in pins.iter().enumerate() {
                if p.is_input() {
                    values[i] = random() & 1;
                    // Change few pins at a time, so edges come one by one.
                    if step > 0 && random() % 4 != 0 {
                        values[i] = host.input(i).to_u64().unwrap_or(0);
                    }
                    host.set_input(i, Value::from_u64(1, values[i]));
                }
            }
            let drives: Vec<(u32, Value)> = host.evaluate(&mut four, 0, step == 0).to_vec();
            let level = (0..n).filter(|i| clocks >> i & 1 == 1).fold(0, |m, i| m | values[i] << i);
            let mut io = BitIo::new(0, false, &values, &floating, &mut out).with_rose(level & !seen);
            seen = level;
            if step == 0 {
                two.init_bits(&mut io);
            } else {
                two.eval_bits(&mut io);
            }
            for (pin, v) in drives {
                let (bit, enabled) = out[pin as usize];
                match v.get(0) {
                    Logic::Z => {
                        assert_eq!(enabled & 1, 0, "{} pin {} step {step}", def.name, pins[pin as usize].name)
                    }
                    Logic::X => {}
                    level => assert_eq!(
                        (bit & 1, enabled & 1),
                        ((level == Logic::One) as u64, 1),
                        "{} pin {} step {step}",
                        def.name,
                        pins[pin as usize].name
                    ),
                }
            }
        }
    }
}

/// A fall on a chip's rising-edge clock changes nothing it drives.
#[test]
fn a_falling_clock_changes_nothing() {
    use dls_core::BitIo;
    for def in all() {
        let mut chip = DipChip::new(def, &TTL_FAMILIES[0]);
        let clocks = chip.rising_clocks();
        if clocks == 0 {
            continue;
        }
        let n = chip.pins().len();
        for seed in 0..64u64 {
            let mut values: Vec<u64> =
                (0..n).map(|i| (seed.wrapping_mul(0x9e37_79b9) >> (i % 32) | clocks >> i) & 1).collect();
            let floating = vec![0u64; n];
            let mut out = vec![(0u64, 0u64); n];
            chip.init_bits(&mut BitIo::new(0, false, &values, &floating, &mut out));
            let before = out.clone();
            for (i, value) in values.iter_mut().enumerate() {
                *value &= !(clocks >> i);
            }
            chip.eval_bits(&mut BitIo::new(0, false, &values, &floating, &mut out));
            assert_eq!(out, before, "{}", def.name);
        }
    }
}

/// A rising-edge clock's fall does not wake a chip in the interactive
/// simulator, and the chip still sees the next rise; another input that
/// changes at the same time wakes it as usual.
#[test]
fn a_clock_fall_alone_is_skipped() {
    let mut dut = Dut::new("7474", &TTL_FAMILIES[0]);
    dut.row("~1PRE=1 ~1CLR=1 1D=0 ^1CLK => 1Q=0");
    let skipped = |dut: &Dut| dut.sim.stats().falls_skipped;
    let before = skipped(&dut);
    dut.row("1CLK=0 => 1Q=0");
    assert_eq!(skipped(&dut), before + 1, "a fall alone is skipped");
    // The next rise is still seen.
    dut.row("1D=1 ^1CLK => 1Q=1");
    // A fall together with the preset: the chip is computed.
    dut.row("1D=0 ^1CLK => 1Q=0");
    let (clk, pre) = (dut.inputs["1CLK"], dut.inputs["~1PRE"]);
    dut.sim.set_input(clk, bit("0")).unwrap();
    dut.sim.set_input(pre, bit("0")).unwrap();
    dut.sim.run_for(10 * US, &mut NullObserver).unwrap();
    assert_eq!(dut.get("1Q"), '1');
    // That evaluation saw the clock low, too.
    dut.row("~1PRE=1 1D=0 => 1Q=1");
    dut.row("^1CLK => 1Q=0");
}

/// Random numbers, the same ones each time.
fn random(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    move |below| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 8) % below
    }
}

/// A chip that takes its pins as words says which inputs matter until it is
/// evaluated again. Whatever the others change to, known or not, it drives
/// and holds what it did. The same when its clock rises while it says that
/// this does nothing.
#[test]
fn inputs_a_chip_does_not_care_for_change_nothing() {
    let mut r = random(1);
    let (mut spared, mut idle) = (0, 0);
    for def in all() {
        let Some(code) = bits::code(def.name) else { continue };
        let data = low(code.inputs.len()) & !code.clocks;
        for family in [&TTL_FAMILIES[0], TTL_FAMILIES.iter().find(|f| !f.ttl_inputs).unwrap()] {
            let mut chip = DipChip::new(def, family);
            // Does the chip do nothing for inputs that change to `io`?
            let unmoved = |chip: &DipChip, was: &WordIo, mut io: WordIo| {
                let mut after = chip.clone();
                if family.ttl_inputs {
                    let open = io.mask & !io.val;
                    (io.val, io.mask) = (io.val | open, io.mask ^ open);
                }
                after.evaluate_levels(code, (io.val, io.mask), &mut io);
                let held = |c: &DipChip| (c.known, c.known.then_some(c.registers));
                assert_eq!((io.out, io.off), (was.out, was.off), "{} for {io:x?} after {was:x?}", def.name);
                assert_eq!(held(&after), held(chip), "{} for {io:x?} after {was:x?}", def.name);
            };
            for _ in 0..600 {
                let mut io = WordIo { val: r(1 << 32) & data, ..WordIo::default() };
                // Often with some inputs unknown, or open.
                if r(3) == 0 {
                    io.mask = r(1 << 32) & r(1 << 32) & r(1 << 32) & data;
                }
                io.rose = r(1 << 32) & code.clocks;
                chip.evaluate_word(&mut io);
                io.rose = 0;
                let free = data & !io.care;
                let (val, mask) = (r(1 << 32) & free, r(1 << 32) & r(1 << 32) & free);
                unmoved(&chip, &io, WordIo { val: io.val ^ val, mask: io.mask ^ mask, ..io });
                spared += (free != 0) as u32;
                for &(of, are) in code.idle {
                    let mut io = WordIo { val: r(1 << 32) & data & !of | are, ..WordIo::default() };
                    io.mask = r(1 << 32) & r(1 << 32) & data & !of;
                    chip.evaluate_word(&mut io);
                    unmoved(&chip, &io, WordIo { rose: code.clocks, ..io });
                    idle += 1;
                }
            }
        }
    }
    assert!(spared > 10_000 && idle > 10_000, "{spared} and {idle}");
}

/// A random circuit of chips that have two-state code, joined by rows of
/// eight wires. Each reads the switched inputs and the chips before it, and
/// now and then any other. Most tri-state outputs go to two buses, where
/// they fight at times, and which a part of another kind may drive too,
/// through a bus tap or a splitter. Returns the circuit with its switched
/// inputs.
fn random_chips(seed: u64) -> (Circuit, Vec<PartId>) {
    let mut r = random(seed);
    let mut c = Circuit::new("chips");
    let mut count = 0;
    let mut wires = |c: &mut Circuit, n: usize| -> Vec<NetId> {
        count += n;
        (count - n..count).map(|i| c.add_net(format!("w{i}"), 1).unwrap()).collect()
    };
    let clocks = wires(&mut c, 2);
    for (i, &wire) in clocks.iter().enumerate() {
        let clock = crate::Clock::new([200, 340][i] * NS, 0.5, 0).unwrap();
        c.add_part(format!("clock{i}"), Box::new(clock), &[("out", wire)]).unwrap();
    }
    let switched = wires(&mut c, 14);
    let mut inputs = Vec::new();
    for (i, &wire) in switched.iter().enumerate() {
        let input = Input::new(bit(["0", "1"][r(2) as usize]));
        inputs.push(c.add_part(format!("in{i}"), Box::new(input), &[("out", wire)]).unwrap());
    }
    let controls = &switched[8..];
    let buses = [wires(&mut c, 8), wires(&mut c, 8)];
    for (b, bus) in buses.iter().enumerate() {
        let pull = [crate::Pull::up(1), crate::Pull::up(1), crate::Pull::down(1)][r(3) as usize].clone();
        for (i, &wire) in bus.iter().enumerate().take(r(2) as usize * 8) {
            c.add_part(format!("pull{b}{i}"), Box::new(pull.clone()), &[("out", wire)]).unwrap();
        }
    }
    let mut rows = vec![switched[..8].to_vec(), buses[0].clone(), buses[1].clone()];

    // The outputs of every chip first, so that any other can read them.
    let defs: Vec<_> = all().filter(|d| bits::code(d.name).is_some()).collect();
    let mut chips = Vec::new();
    for _ in 0..16 {
        let def = defs[r(defs.len() as u64) as usize];
        let code = bits::code(def.name).unwrap();
        let family = &TTL_FAMILIES[r(TTL_FAMILIES.len() as u64) as usize];
        let before = rows.len();
        let mut pins: BTreeMap<u8, NetId> = BTreeMap::new();
        for run in code.outputs.chunks(8) {
            let kind = def.pins()[run[0] as usize - 1].kind;
            let shared = matches!(kind, DipPinKind::TriState | DipPinKind::Bidir) && r(4) > 0;
            let mut row = if shared { buses[r(2) as usize].clone() } else { wires(&mut c, run.len()) };
            if !shared {
                rows.push(row.iter().copied().cycle().take(8).collect());
            }
            if r(6) == 0 {
                row.reverse();
            }
            pins.extend(run.iter().copied().zip(row));
        }
        chips.push((DipChip::new(def, family), code, pins, before));
    }
    let wiring = r(3);
    if wiring > 0 {
        let row = &rows[r(rows.len() as u64) as usize];
        let [read, wide] = ["read", "wide"].map(|name| c.add_net(name, 8).unwrap());
        let mut add =
            |name: &str, part: Box<dyn Component>, (all, net): (&str, NetId), each: &str, to: &[NetId]| {
                let names: Vec<String> = (0..8).map(|i| format!("{each}{i}")).collect();
                let mut pins: Vec<(&str, NetId)> =
                    names.iter().map(|n| &**n).zip(to.iter().copied()).collect();
                pins.push((all, net));
                c.add_part(name, part, &pins).unwrap();
            };
        add("merge", Box::new(crate::Merge::new(vec![1; 8]).unwrap()), ("out", read), "in", row);
        if wiring == 1 {
            add("tap", Box::new(crate::BusTap::new(8)), ("bus", wide), "f", &buses[1]);
        } else {
            add("split", Box::new(crate::Split::new(vec![1; 8]).unwrap()), ("in", wide), "out", &buses[1]);
        }
        let pins = [("in", read), ("en", controls[0]), ("out", wide)];
        c.add_part("tristate", Box::new(TriState::new(8)), &pins).unwrap();
    }
    if r(3) == 0 {
        // A switch with real contacts, on wires that chips drive.
        let pins = [("c", buses[0][3]), ("a", rows[rows.len() - 1][0]), ("b", buses[1][5])];
        inputs.push(c.add_part("throw", Box::new(crate::Throw::new(1, 1, false)), &pins).unwrap());
    }
    for (n, (chip, code, mut pins, before)) in chips.into_iter().enumerate() {
        let mut bit = 0;
        while bit < code.inputs.len() {
            let clock = (bit..code.inputs.len()).find(|&b| code.clocks >> b & 1 == 1);
            let left = clock.unwrap_or(code.inputs.len()) - bit;
            let known = if r(8) == 0 { rows.len() } else { before };
            let row = &rows[r(known as u64) as usize];
            let control = controls[r(controls.len() as u64) as usize];
            let on: Vec<NetId> = match (left, r(12)) {
                (0, 5..) => vec![clocks[r(2) as usize]],
                (0, 3..) => vec![control],
                (0, _) => vec![row[r(8) as usize]],
                (4.., 2..) => row[..left.min([4, 8][r(2) as usize])].to_vec(),
                (_, 0) => vec![],
                (_, 1) => vec![control; left.min(4)],
                (_, 2..10) => vec![control],
                _ => vec![row[r(8) as usize]],
            };
            // None of them: a pin left open.
            for (&pin, &wire) in code.inputs[bit..].iter().zip(&on) {
                pins.entry(pin).or_insert(wire);
            }
            bit += on.len().max(1);
        }
        let name_of = |pin: u8| chip.pins.iter().find(|p| p.number == pin).unwrap().name;
        let on: Vec<(&str, NetId)> = pins.iter().map(|(&pin, &wire)| (name_of(pin), wire)).collect();
        let part = c.add_part(format!("chip{n}"), Box::new(chip.clone()), &on).unwrap();
        if r(8) == 0 {
            let (rise, fall) = ([0, 7 * NS][r(2) as usize], 7 * NS);
            c.set_delay(part, Delay { rise, fall, ..Delay::default() });
        }
    }
    (c, inputs)
}

/// Every change of every net that is watched.
#[derive(Default)]
struct Changes(BTreeMap<NetId, Vec<(Time, Value)>>);

impl dls_core::Observer for Changes {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        self.0.entry(net).or_default().push((time, value.clone()));
    }
}

/// Chips that take their pins as words (`SimConfig::word_pins`) do exactly
/// what they do pin by pin: every net of random circuits changes at the
/// same times to the same levels, unknown and undriven ones included, with
/// the same contention; also when no net is watched, when some are from
/// some time on, and after going back to a snapshot.
#[test]
fn chips_do_the_same_by_words_as_pin_by_pin() {
    let (mut changes, mut fights, mut events) = (0, 0, [0, 0]);
    for seed in 1..=80 {
        let mut r = random(seed + 1000);
        let inputs = random_chips(seed).1;
        // By words with every net watched and with none, and pin by pin.
        let mut sims = [true, true, false].map(|word_pins| {
            let config = dls_core::SimConfig { word_pins, oscillation_limit: None, ..Default::default() };
            Simulator::with_config(random_chips(seed).0, config)
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for &net in &nets {
            sims[0].watch(net);
            sims[2].watch(net);
        }
        let mut seen = [Changes::default(), Changes::default(), Changes::default()];
        let run = |sim: &mut Simulator, seen: &mut Changes, step: &(PartId, Value, Time)| {
            sim.set_input(step.0, step.1.clone()).unwrap();
            sim.run_for(step.2, seen).unwrap();
        };
        let mut late = Vec::new();
        let mut back = None;
        for n in 0..120 {
            let level = bit(["0", "1", "0", "1", "0", "1", "0", "1", "x", "z"][r(10) as usize]);
            let longest = [3, 30, 200, 700][r(4) as usize] * NS;
            let step = (inputs[r(inputs.len() as u64) as usize], level, 1 + r(longest));
            for (sim, seen) in sims.iter_mut().zip(&mut seen) {
                run(sim, seen, &step);
            }
            // The second one goes back now and then, and comes here again.
            match (&mut back, r(8)) {
                (_, 0) => back = Some((sims[1].snapshot().unwrap(), Vec::new())),
                (Some((snapshot, steps)), choice) => {
                    steps.push(step);
                    if choice == 1 && n < 80 {
                        sims[1].restore(snapshot);
                        for step in steps {
                            run(&mut sims[1], &mut seen[1], step);
                        }
                    }
                }
                _ => {}
            }
            let [watched, unwatched, by_pins] = &mut sims;
            for &net in &nets {
                let (name, now) = (by_pins.net_name(net), by_pins.now());
                assert_eq!(watched.value(net), by_pins.value(net), "circuit {seed}, {name} at {now}");
                assert_eq!(unwatched.value(net), by_pins.value(net), "circuit {seed}, {name} at {now}");
            }
            assert_eq!(watched.is_settled(), by_pins.is_settled(), "circuit {seed}");
            if n == 80 || n == 119 {
                let by_pins = std::mem::take(&mut seen[2].0);
                assert_eq!(seen[0].0, by_pins, "circuit {seed}");
                for net in &late {
                    assert_eq!(seen[1].0.get(net), by_pins.get(net), "circuit {seed}");
                }
                changes += by_pins.values().map(Vec::len).sum::<usize>();
                seen = Default::default();
                late.extend(nets.iter().filter(|_| r(3) == 0));
                for &net in &late {
                    unwatched.watch(net);
                }
            }
        }
        let by_pins = sims[2].diagnostics();
        assert_eq!(sims[0].diagnostics(), by_pins, "circuit {seed}");
        assert_eq!(sims[1].diagnostics(), by_pins, "circuit {seed}");
        fights += by_pins.len();
        events[0] += sims[0].stats().events;
        events[1] += sims[2].stats().events;
    }
    assert!(changes > 40_000 && fights > 80, "{changes} and {fights}");
    assert!(events[0] < events[1], "{events:?}");
}

/// What a clock of unknown level does to the chips that work on its edges.
#[test]
fn an_unknown_clock_may_be_an_edge() {
    // It matters only if the edge would change something.
    let d = |chip: &str, set: &str| {
        let rows = [
            format!("{set} 1D=1 ^1CLK 1CLK=0 => 1Q=1"),
            "1CLK=x => 1Q=1 ~1Q=0".into(),
            "1CLK=1 => 1Q=1".into(),
            "1D=0 1CLK=x => 1Q=1".into(),
            "1CLK=1 => 1Q=x ~1Q=x".into(),
            "^1CLK => 1Q=0 ~1Q=1".into(),
        ];
        table(chip, &rows.iter().map(String::as_str).collect::<Vec<_>>());
    };
    d("7474", "~1PRE=1 ~1CLR=1");
    d("4013", "");
    // It works on the falling edge: a rise is no matter.
    table(
        "7476",
        &[
            "~1PRE=1 ~1CLR=0 1J=1 1K=1 => 1Q=0",
            "~1CLR=1 1CLK=x 1CLK=1 => 1Q=0",
            "1CLK=x => 1Q=x",
            "1J=0 1K=1 1CLK=1 1CLK=0 => 1Q=0",
            "1CLK=1 1CLK=x 1CLK=0 => 1Q=0",
        ],
    );
    let load = "D=1 C=0 B=1 A=0 ~LOAD=0";
    table(
        "74161",
        &[
            &format!("~CLR=1 {load} ^CLK => QD=1 QC=0 QB=1 QA=0"),
            // The same number again.
            "CLK=0 CLK=x CLK=1 => QD=1 QC=0 QB=1 QA=0",
            // Counting, disabled and enabled.
            "~LOAD=1 CLK=0 CLK=x CLK=0 => QB=1",
            "ENP=1 ENT=1 CLK=x => QD=x QA=x RCO=x",
            "CLK=0 ^CLK => QA=x",
            "~CLR=0 => QA=0 RCO=0",
            "~CLR=1 ^CLK => QA=1",
        ],
    );
    // Only the bits that would differ are unknown, and are shifted on.
    table(
        "74164",
        &[
            "~CLR=0 A=1 B=1 => QA=0",
            "~CLR=1 ^CLK CLK=0 => QA=1 QB=0",
            "CLK=x => QA=1 QB=x QC=0",
            "CLK=0 ^CLK => QB=1 QC=x",
        ],
    );
    table(
        "74595",
        &[
            "~SRCLR=1 SER=1 ^SRCLK RCLK=x => QA=x QB=0",
            "RCLK=0 ^RCLK => QA=1",
            "SER=0 SRCLK=0 SRCLK=x ^RCLK => QA=x QB=x QC=0",
        ],
    );
    table("7493", &["R0(1)=1 R0(2)=1 => QA=0", "R0(1)=0 CKA=1 CKA=x => QA=x QB=0", "R0(1)=1 => QA=0"]);
    table("4040", &["RESET=1 => Q1=0", "RESET=0 ~CLK=1 ~CLK=x => Q1=x Q12=x", "RESET=1 => Q1=0"]);
    // Whether the clock is enabled is unknown.
    table(
        "4017",
        &["RESET=1 => Q0=1", "RESET=0 CLKINH=x ^CLK => Q0=x Q1=x CO=x", "RESET=1 CLKINH=0 => Q0=1"],
    );
}

/// What a chip says it knows while a clock is unknown is so, whichever
/// level the clock really is at; and it does not say so of everything.
#[test]
fn what_is_known_after_an_unknown_clock_is_right() {
    let is_clock = |chip: &str, pin: &str| {
        pin.contains("CLK")
            || pin == "CP"
            || pin.starts_with("CK")
            || matches!((chip, pin), ("74192" | "74193", "UP" | "DOWN") | ("4518" | "4520", "AEN" | "BEN"))
    };
    let mut chips = 0;
    for def in all() {
        let family = &def.families()[0];
        // With the clock unknown at times, and with it low, or high, then.
        let mut duts = ["x", "0", "1"].map(|unknown| (Dut::new(def.name, family), unknown));
        let mut pins: Vec<String> = duts[0].0.inputs.keys().cloned().collect();
        pins.sort();
        let clocks: Vec<String> = pins.iter().filter(|p| is_clock(def.name, p)).cloned().collect();
        // The 4042's clock is no edge: its latches are open while it is high.
        if clocks.is_empty() || def.name == "4042" {
            continue;
        }
        chips += 1;
        let mut outputs: Vec<String> = duts[0].0.nets.keys().filter(|p| !pins.contains(p)).cloned().collect();
        outputs.sort();
        let mut r = random(7);
        let mut found = [0, 0];
        for step in 0..3000 {
            // The clocks half of the time, and the rest in turn.
            let from = if r(2) == 0 { &clocks } else { &pins };
            let pin = &from[r(from.len() as u64) as usize];
            let level = match r(8) {
                0 if clocks.contains(pin) => "x",
                n if n % 2 == 0 => "0",
                _ => "1",
            };
            for (dut, unknown) in &mut duts {
                dut.set(pin, if level == "x" { unknown } else { level });
            }
            for output in &outputs {
                let [maybe, low, high] = [0, 1, 2].map(|i| duts[i].0.get(output));
                found[(maybe == 'x') as usize] += 1;
                if maybe != 'x' {
                    let is = format!("{} {output} after step {step}, {pin}={level}", def.name);
                    assert_eq!((maybe, maybe), (low, high), "{is}");
                }
            }
        }
        assert!(found[0] > 500 && found[1] > 100, "{}: {found:?} known and unknown", def.name);
    }
    assert!(chips > 30, "{chips}");
}

/// A wire that only one chip drives, clocking another: it rises from 0 to
/// 1, and for a TTL input, which reads high while nothing drives it, from 0
/// to being let go. From 0 to an unknown level, and from one to 1, it may
/// have risen. No other change is a rise.
#[test]
fn a_chip_that_lets_go_of_a_clock() {
    let ttl = &TTL_FAMILIES[0];
    let cmos = TTL_FAMILIES.iter().find(|f| !f.ttl_inputs).unwrap();
    for (family, word_pins) in [(ttl, true), (ttl, false), (cmos, true), (cmos, false)] {
        let mut c = Circuit::new("clocked");
        let input = |c: &mut Circuit, name: &str, level: &str| {
            let net = c.add_net(name, 1).unwrap();
            (c.add_part(name, Box::new(Input::new(bit(level))), &[("out", net)]).unwrap(), net)
        };
        let inputs = [("a", "0"), ("off", "0"), ("clear", "0"), ("preset", "1")];
        let [a, off, clear, preset] = inputs.map(|(name, level)| input(&mut c, name, level));
        let [clock, other, q, d] = ["clock", "other", "q", "d"].map(|name| c.add_net(name, 1).unwrap());
        let mut chip = |name: &str, pins: &[(&str, NetId)]| {
            let def = all().find(|d| d.name == name).unwrap();
            c.add_part(name, Box::new(DipChip::new(def, family)), pins).unwrap();
        };
        let mut pins = vec![("~OE1", off.1), ("~OE2", off.1), ("Y1", clock), ("Y2", other)];
        pins.extend(["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8"].map(|pin| (pin, a.1)));
        chip("74541", &pins);
        // It toggles at each rise.
        let pins =
            [("1CLK", clock), ("1D", d), ("1Q", q), ("~1Q", d), ("~1CLR", clear.1), ("~1PRE", preset.1)];
        chip("7474", &pins);
        let config = dls_core::SimConfig { word_pins, ..Default::default() };
        let mut sim = Simulator::with_config(c, config);
        let mut set = |levels: &[(PartId, &str)]| {
            for &(input, level) in levels {
                sim.set_input(input, bit(level)).unwrap();
            }
            sim.run_for(US, &mut NullObserver).unwrap();
            (sim.value(clock).to_string(), sim.value(q).to_string())
        };
        let ttl = family.ttl_inputs;
        // Each step from a clock that is known and Q at 0: it goes to
        // `from`, and then to `to`; what Q is then.
        for (from, to, after) in [
            ("0", "1", "1"),
            ("0", "z", if ttl { "1" } else { "X" }),
            ("0", "x", "X"),
            ("1", "0", "0"),
            ("1", "z", "0"),
            ("1", "x", "0"),
            ("z", "1", if ttl { "0" } else { "X" }),
            ("z", "0", "0"),
            ("x", "1", "X"),
            ("x", "0", "0"),
        ] {
            let at = |level| if level == "z" { (off.0, "1") } else { (a.0, level) };
            set(&[(clear.0, "0"), (off.0, "0"), (a.0, "1")]);
            set(&[at(from)]);
            set(&[(clear.0, "1")]);
            let found = set(&[(off.0, "0"), at(to)]);
            assert_eq!(
                found,
                (to.to_uppercase(), after.into()),
                "{} {from}, by words: {word_pins}",
                family.name
            );
        }
    }
}

/// Nets put together from scattered wires, whose sources each change only
/// their own bits of them: from the start, with a wire that nothing drives
/// among them, and when they are watched only later on.
#[test]
fn nets_of_many_pieces_follow_their_wires() {
    let mut c = Circuit::new("assembled");
    let wire = |c: &mut Circuit, name: String| c.add_net(name, 1).unwrap();
    let a: Vec<NetId> = (1..=8).map(|i| wire(&mut c, format!("a{i}"))).collect();
    let y: Vec<NetId> = (1..=8).map(|i| wire(&mut c, format!("y{i}"))).collect();
    let open = wire(&mut c, "open".into());
    let inputs: Vec<PartId> = (0..8)
        .map(|i| c.add_part(format!("in{i}"), Box::new(Input::new(bit("0"))), &[("out", a[i])]).unwrap())
        .collect();
    let def = all().find(|d| d.name == "74541").unwrap();
    let names: Vec<[String; 2]> = (1..=8).map(|i| [format!("A{i}"), format!("Y{i}")]).collect();
    let mut pins: Vec<(&str, NetId)> = vec![("~OE1", a[7]), ("~OE2", a[7])];
    for (i, [input, output]) in names.iter().enumerate() {
        pins.extend([(&**input, a[i]), (&**output, y[i])]);
    }
    c.add_part("chip", Box::new(DipChip::new(def, &TTL_FAMILIES[0])), &pins).unwrap();
    // The same wires in three orders.
    let orders = [
        [y[2], a[0], y[0], open, y[5], a[3], y[1], y[6]],
        [a[3], y[6], open, y[1], a[0], y[0], y[5], y[2]],
        [y[0], y[5], a[3], y[2], y[6], a[0], open, y[1]],
    ];
    let wide: Vec<NetId> = (0..3).map(|i| c.add_net(format!("wide{i}"), 8).unwrap()).collect();
    for (i, wires) in orders.iter().enumerate() {
        let names: Vec<String> = (0..8).map(|i| format!("in{i}")).collect();
        let mut pins: Vec<(&str, NetId)> = names.iter().map(|n| &**n).zip(wires.iter().copied()).collect();
        pins.push(("out", wide[i]));
        c.add_part(format!("merge{i}"), Box::new(crate::Merge::new(vec![1; 8]).unwrap()), &pins).unwrap();
    }
    // A part reads the first, so it is followed from the start; the last is
    // watched after a while, and then the one between them.
    let read = c.add_net("read", 8).unwrap();
    c.add_part("buffer", Box::new(crate::Buffer::new(8)), &[("in", wide[0]), ("out", read)]).unwrap();
    let mut sim = Simulator::new(c);
    let mut r = random(7);
    for step in 0..120 {
        match step {
            40 => sim.watch(wide[2]),
            80 => sim.watch(wide[1]),
            _ => {}
        }
        sim.run_for(US, &mut NullObserver).unwrap();
        for (net, wires) in wide.iter().zip(&orders) {
            for (i, &wire) in wires.iter().enumerate() {
                let (found, expected) = (sim.value(*net).get(i as u32), sim.value(wire).get(0));
                assert_eq!(found, expected, "bit {i} of {}, step {step}", sim.net_name(*net));
            }
        }
        // The last input, which lets the chip's outputs go, less often.
        let input = inputs[r(if step % 8 == 0 { 8 } else { 7 }) as usize];
        sim.set_input(input, bit(["0", "1"][r(2) as usize])).unwrap();
    }
}

/// A chip's outputs are kept as one net, whose changes are those of all its
/// wires: together they may be more than a net's limit, and one of them
/// that oscillates is still found, and named.
#[test]
fn the_oscillation_limit_is_for_each_wire_of_a_chip() {
    // Inverters in a row, and three in a ring once `run` is high.
    let circuit = |ring: bool| {
        let mut c = Circuit::new("inverters");
        let def = all().find(|d| d.name == "7404").unwrap();
        let chip = DipChip::new(def, &TTL_FAMILIES[0]);
        let nets: Vec<NetId> = (0..7).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        let input = c.add_part("run", Box::new(Input::new(bit("0"))), &[("out", nets[0])]).unwrap();
        let names: Vec<String> = (1..7).flat_map(|i| [format!("{i}A"), format!("{i}Y")]).collect();
        let mut pins: Vec<(&str, NetId)> =
            (0..6).flat_map(|i| [(&*names[2 * i], nets[i]), (&*names[2 * i + 1], nets[i + 1])]).collect();
        if ring {
            // 4A comes from 6Y by way of a gate that `run` opens.
            let gate = c.add_net("gate", 1).unwrap();
            let and = crate::Gate::new(crate::GateOp::And, 2, 1);
            c.add_part("and", Box::new(and), &[("in0", nets[0]), ("in1", nets[6]), ("out", gate)]).unwrap();
            pins[6].1 = gate;
        }
        c.add_part("chip", Box::new(chip), &pins).unwrap();
        (c, input)
    };
    for word_pins in [true, false] {
        let config = dls_core::SimConfig { word_pins, oscillation_limit: Some(3), ..Default::default() };
        // Six changes, one after the other, on six wires.
        let (c, input) = circuit(false);
        let mut sim = Simulator::with_config(c, config.clone());
        sim.run_for(US, &mut NullObserver).unwrap();
        sim.set_input(input, bit("1")).unwrap();
        sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(sim.value(sim.net("n6").unwrap()), &bit("1"));

        let (c, input) = circuit(true);
        let mut sim = Simulator::with_config(c, config);
        sim.run_for(US, &mut NullObserver).unwrap();
        sim.set_input(input, bit("1")).unwrap();
        match sim.run_for(US, &mut NullObserver).unwrap_err() {
            dls_core::SimError::Oscillation { net, .. } => {
                assert!(["n4", "n5", "n6", "gate"].contains(&&*net), "{net} is not in the ring");
            }
            other => panic!("{other}"),
        }
    }
}

/// The levels of `pins`, the last one first, as a number.
fn number(dut: &Dut, pins: &[&str]) -> Option<u64> {
    pins.iter().rev().try_fold(0, |n, pin| match dut.get(pin) {
        '0' => Some(n << 1),
        '1' => Some(n << 1 | 1),
        _ => None,
    })
}

fn dut(name: &str) -> Dut {
    Dut::new(name, &all().find(|d| d.name == name).unwrap().families()[0])
}

#[test]
fn ripple_counters_7490_74390_74393() {
    table(
        "7490",
        &[
            "R0(1)=1 R0(2)=1 => QA=0 QB=0 QC=0 QD=0",
            "R9(1)=1 R9(2)=1 => QA=1 QB=0 QC=0 QD=1", // 9 goes before 0
            "R0(1)=0 R9(1)=0 vCKA => QA=0 QD=1",
            "vCKA => QA=1",
            "vCKB => QB=0 QC=0 QD=0",
            "vCKB => QB=1 QC=0 QD=0",
            "vCKB vCKB => QB=1 QC=1 QD=0",
            "vCKB => QB=0 QC=0 QD=1",
        ],
    );
    let mut dut = dut("7490");
    dut.row("R0(1)=1 R0(2)=1 vCKA R0(1)=0 vCKA => QA=1");
    dut.row("R0(1)=x => QA=x QB=0 QC=0 QD=0");
    dut.row("vCKB => QB=x QC=x QD=x");
    dut.row("R0(1)=0 => QA=x QB=x");
    dut.row("R9(1)=1 R9(2)=1 => QA=1 QB=0 QC=0 QD=1");

    let mut dut = self::dut("74390");
    dut.row("1CLR=1 2CLR=1 => 1QA=0 1QB=0 2QA=0 2QD=0");
    dut.row("1CLR=0 2CLR=0 v1CKA v2CKA v2CKA v2CKA => 1QA=1 2QA=1 1QB=0 2QB=0");
    for n in 1..=12 {
        dut.row(&format!("v{}CKB", 1 + n % 2));
        assert_eq!(number(&dut, &["1QB", "1QC", "1QD"]), Some(n / 2 % 5), "{n}");
        assert_eq!(number(&dut, &["2QB", "2QC", "2QD"]), Some(n.div_ceil(2) % 5), "{n}");
    }
    dut.row("2CLR=1 => 2QA=0 2QB=0 2QC=0 2QD=0 1QA=1");

    let mut dut = self::dut("74393");
    dut.row("1CLR=1 2CLR=1 1CLR=0 2CLR=0");
    for n in 1..=20 {
        dut.row("v1A");
        assert_eq!(number(&dut, &["1QA", "1QB", "1QC", "1QD"]), Some(n % 16));
        assert_eq!(number(&dut, &["2QA", "2QB", "2QC", "2QD"]), Some(0));
    }
    dut.row("v2A 1CLR=1 => 1QC=0 2QA=1");
}

#[test]
fn up_down_counters_with_a_direction() {
    for (name, states) in [("74190", 10), ("74191", 16)] {
        let mut dut = dut(name);
        const Q: [&str; 4] = ["QA", "QB", "QC", "QD"];
        dut.row("~CTEN=1 CLK=1 D/~U=0 ~LOAD=0 A=1 B=1 C=1 D=0 ~LOAD=1 ~CTEN=0");
        let mut count = 7;
        for (direction, steps) in [(0, 20), (1, 25)] {
            dut.set("D/~U", &direction.to_string());
            for _ in 0..steps {
                let end = if direction == 1 { 0 } else { states - 1 };
                // Low clock, then the edge that counts.
                dut.row("CLK=0");
                let at_end = count == end;
                assert_eq!(dut.get("MAX/MIN"), if at_end { '1' } else { '0' }, "{name} at {count}");
                assert_eq!(dut.get("~RCO"), if at_end { '0' } else { '1' }, "{name} at {count}");
                dut.row("CLK=1 => ~RCO=1");
                count = (count + if direction == 1 { states - 1 } else { 1 }) % states;
                assert_eq!(number(&dut, &Q), Some(count), "{name}");
            }
        }
        // Held, and loaded without a clock.
        dut.row("~CTEN=1 ^CLK");
        assert_eq!(number(&dut, &Q), Some(count));
        dut.row("A=0 B=1 C=0 D=0 ~LOAD=0 => QA=0 QB=1 QC=0 QD=0");
        dut.row("~LOAD=1 ~CTEN=0 D/~U=x => MAX/MIN=0");
        dut.row("^CLK => QA=x MAX/MIN=x");
    }
}

#[test]
fn adder_7483() {
    let mut dut = dut("7483");
    for (a, b, c) in [(0, 0, 0), (0, 0, 1), (5, 10, 1), (9, 8, 0), (15, 15, 1), (3, 6, 0), (12, 1, 1)] {
        for bit in 0..4 {
            dut.set(&format!("A{}", bit + 1), &(a >> bit & 1).to_string());
            dut.set(&format!("B{}", bit + 1), &(b >> bit & 1).to_string());
        }
        dut.set("C0", &c.to_string());
        assert_eq!(number(&dut, &["S1", "S2", "S3", "S4", "C4"]), Some(a + b + c), "{a} + {b} + {c}");
    }
    // 1100 + 0001 with a carry that is not known: 1101 or 1110.
    dut.row("C0=x => S1=x S2=x S3=1 S4=1 C4=0");
}

#[test]
fn priority_encoder_74148() {
    let mut dut = dut("74148");
    dut.row("~0=0 ~1=0 ~EI=1 => ~A0=1 ~A1=1 ~A2=1 ~GS=1 ~EO=1");
    for n in (0..8).rev() {
        // All below it are low too.
        dut.row("~EI=0 => ~GS=0 ~EO=1");
        assert_eq!(number(&dut, &["~A0", "~A1", "~A2"]), Some(7 - n), "{n}");
        dut.set(&format!("~{n}"), "1");
    }
    dut.row("=> ~A0=1 ~A1=1 ~A2=1 ~GS=1 ~EO=0");
    // An input that a higher one makes no matter, and one that is not known.
    dut.row("~6=0 ~3=x => ~A0=1 ~A1=0 ~A2=0 ~GS=0 ~EO=1");
    dut.row("~6=1 => ~A0=x ~A1=x ~A2=1 ~GS=x ~EO=x");
}

#[test]
fn selectors_latches_and_buffers() {
    table(
        "74257",
        &[
            "~G=1 1A=1 => 1Y=z 4Y=z",
            "~G=0 ~A/B=0 => 1Y=1 2Y=0",
            "3B=1 ~A/B=1 => 1Y=0 3Y=1",
            "~A/B=x => 1Y=x 2Y=0 3Y=x",
            "1B=1 => 1Y=1",
            "~G=x => 1Y=x",
        ],
    );
    table("74132", &["1A=0 1B=1 => 1Y=1", "1A=1 => 1Y=0", "4A=1 4B=1 => 4Y=0", "3A=x 3B=0 => 3Y=1"]);
    table(
        "74367",
        &[
            "~1G=0 ~2G=1 1A1=1 1A4=1 2A1=1 => 1Y1=1 1Y2=0 1Y4=1 2Y1=z 2Y2=z",
            "~1G=1 ~2G=0 2A2=1 => 1Y1=z 1Y4=z 2Y1=1 2Y2=1",
            "~2G=x => 2Y1=x",
        ],
    );
    table(
        "74259",
        &[
            "~CLR=0 ~G=1 => Q0=0 Q7=0",
            "~CLR=1 D=1 S0=1 S1=0 S2=1 ~G=0 => Q5=1 Q4=0",
            "~G=1 D=0 => Q5=1",
            "S0=0 S1=1 D=1 ~G=0 => Q5=1 Q6=1",
            "D=0 => Q6=0 Q5=1",
            "~G=1 D=1 => Q6=0",
            // A decoder: the others go low.
            "~CLR=0 ~G=0 => Q6=1 Q5=0",
            "S0=1 => Q6=0 Q7=1",
            "~G=1 => Q7=0",
            // Written to one of two.
            "~CLR=1 S0=x ~G=0 => Q6=x Q7=x Q5=0",
            "S0=0 => Q6=1 Q7=x",
        ],
    );
}

#[test]
fn universal_shift_register_74299() {
    const PINS: [&str; 8] = ["A/QA", "B/QB", "C/QC", "D/QD", "E/QE", "F/QF", "G/QG", "H/QH"];
    let mut dut = dut("74299");
    let let_go = PINS.map(|p| format!("{p}=z")).join(" ");
    dut.row(&format!("~CLR=1 S0=1 S1=1 {let_go} => A/QA=z H/QH=z"));
    let load = |dut: &mut Dut, byte: u64| {
        dut.row("S0=1 S1=1 CLK=0");
        for (bit, pin) in PINS.iter().enumerate() {
            dut.set(pin, &(byte >> bit & 1).to_string());
        }
        dut.row(&format!("^CLK {let_go}"));
    };
    load(&mut dut, 0xa6);
    dut.row("=> QA'=0 QH'=1 A/QA=z");
    dut.row("S0=0 S1=0 ^CLK");
    assert_eq!(number(&dut, &PINS), Some(0xa6), "held and shown");
    dut.row("~G1=1 => A/QA=z QH'=1");
    dut.row("~G1=0 ~G2=1 => H/QH=z");
    dut.row("~G2=0 S0=1 SR=1 ^CLK => QA'=1 QH'=0");
    assert_eq!(number(&dut, &PINS), Some(0x4d), "right: towards H");
    dut.row("S0=0 S1=1 SL=1 ^CLK");
    assert_eq!(number(&dut, &PINS), Some(0xa6), "left: towards A");
    dut.row("SL=x ^CLK => H/QH=x G/QG=1");
    dut.row("^CLK => H/QH=x G/QG=x F/QF=1");
    dut.row("~CLR=0 => QA'=0 QH'=0 H/QH=0 G/QG=0");
}

#[test]
fn register_file_74670() {
    let mut dut = dut("74670");
    dut.row("~GW=1 ~GR=1 => Q1=z Q4=z");
    let write = |dut: &mut Dut, at: u64, nibble: u64| {
        let d = |bit: u64| nibble >> bit & 1;
        let data = format!("D1={} D2={} D3={} D4={}", d(0), d(1), d(2), d(3));
        dut.row(&format!("WA={} WB={} {data} ~GW=0 ~GW=1", at & 1, at >> 1));
    };
    let read = |dut: &mut Dut, at: u64| {
        dut.row(&format!("RA={} RB={} ~GR=0", at & 1, at >> 1));
        number(dut, &["Q1", "Q2", "Q3", "Q4"])
    };
    for (at, nibble) in [(0, 0x9), (1, 0x6), (2, 0xc), (3, 0x5)] {
        write(&mut dut, at, nibble);
    }
    for (at, nibble) in [(3, 0x5), (0, 0x9), (2, 0xc), (1, 0x6)] {
        assert_eq!(read(&mut dut, at), Some(nibble), "{at}");
    }
    // Read as another is written, and as it is written itself.
    dut.row("WA=0 WB=1 D1=1 D2=1 D3=1 D4=1 ~GW=0 => Q1=0 Q2=1 Q3=1 Q4=0");
    dut.row("RA=0 RB=1 => Q1=1 Q4=1");
    dut.row("D1=0 => Q1=0");
    dut.row("~GW=1 RA=x => Q1=x Q2=x Q3=1 Q4=x"); // 1110 or 0101
}

#[test]
fn oscillator_counter_4060() {
    let mut dut = dut("4060");
    dut.row("RESET=1 CLKI=1 => CLKO=0 ~CLKO=1 Q4=0");
    dut.row("CLKI=0 RESET=0 => CLKO=0 ~CLKO=1");
    dut.row("CLKI=1 => CLKO=1 ~CLKO=0");
    const Q: [(&str, u32); 10] = [
        ("Q4", 4),
        ("Q5", 5),
        ("Q6", 6),
        ("Q7", 7),
        ("Q8", 8),
        ("Q9", 9),
        ("Q10", 10),
        ("Q12", 12),
        ("Q13", 13),
        ("Q14", 14),
    ];
    for n in 1..=700 {
        dut.row("CLKI=0 CLKI=1");
        for (pin, stage) in Q {
            assert_eq!(dut.get(pin), if n >> (stage - 1) & 1 == 1 { '1' } else { '0' }, "{pin} at {n}");
        }
    }
}
