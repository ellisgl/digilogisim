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
    let family = if name.starts_with("74") { &TTL_FAMILIES[0] } else { &CMOS_SUPPLIES[0] };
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
            matches!(pins.len(), 8 | 14 | 16 | 18 | 20 | 24 | 28 | 40),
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
        let odd = ["7476", "7493", "4049", "4050"];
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
        let family = if def.name.starts_with("74") { &TTL_FAMILIES[0] } else { &CMOS_SUPPLIES[0] };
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
            "~BI=1 ~RBI=0 => a=0 f=0",
        ],
    );
    // The 7447 sinks current: segment on is 0, off floats.
    table("7447", &["~LT=1 ~BI=1 ~RBI=1 A=1 => b=0 c=0 a=z"]);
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
