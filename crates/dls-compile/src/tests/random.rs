//! Circuits made up at random, their parts' delays too, and what is done to
//! a circuit as it runs, for two ways to run one to be compared. The tests
//! use this, and so does the crate of generated code that they build.

use std::collections::BTreeMap;
use std::fmt::Write;

use dls_core::{NS, PinDir, Time, US};
use dls_format::{CircuitFile, PartKind};
use dls_parts::library::{self, ChipInfo, DipPinKind};

use super::kernel::{Code, Kernel};

/// The clocks of a circuit made up here start after this, for it to settle
/// first.
pub const QUIET: Time = US;

/// Numbers that look random, the same ones for the same seed.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }

    /// A number below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }

    pub fn pick<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.below(of.len())]
    }
}

/// A circuit being made up. A part reads nets that are there already, so
/// there are no loops but those inside of chips.
struct Maker {
    random: Random,
    nets: Vec<(String, u32)>,
    parts: String,
    count: usize,
    /// Whether it has switches with contacts.
    contacts: bool,
}

impl Maker {
    /// A new net.
    fn net(&mut self, width: u32) -> String {
        let name = format!("n{}", self.nets.len());
        self.nets.push((name.clone(), width));
        name
    }

    /// One of the nets of `width`, or a new one joined from others.
    fn some(&mut self, width: u32) -> String {
        let fit: Vec<&str> = self.nets.iter().filter(|n| n.1 == width).map(|n| n.0.as_str()).collect();
        if !fit.is_empty() && (width == 1 || self.random.below(8) > 0) {
            // The latest ones as often as all others: for chains of parts.
            let from = if self.random.below(2) == 0 { fit.len() * 3 / 4 } else { 0 };
            return self.random.pick(&fit[from..]).to_string();
        }
        let mut pins: Vec<(String, String)> = (0..width).map(|i| (format!("in{i}"), self.some(1))).collect();
        let out = self.net(width);
        pins.push(("out".into(), out.clone()));
        self.part(&format!("Merge(fields: [{}])", vec!["1"; width as usize].join(", ")), &pins, false);
        out
    }

    /// A part's delay, or its own: often one that others have too, now and
    /// then none, one that is not the same for a rise and a fall, or one
    /// that lets short pulses through.
    fn delay(&mut self) -> String {
        let mut ns = || [1, 2, 3, 5, 8, 10, 10, 10, 20][self.random.below(9)];
        let (a, b) = (ns(), ns());
        match self.random.below(16) {
            0..6 => String::new(),
            6..13 => format!(", delay: \"{a}ns\""),
            13 => format!(", delay: \"{a}ns/{b}ns\""),
            14 => format!(", delay: \"{a}ns\", delay_mode: Transport"),
            _ => ", delay: \"0ns\"".into(),
        }
    }

    /// Adds a part, its delay made up if `delayed`.
    fn part(&mut self, kind: &str, pins: &[(String, String)], delayed: bool) {
        let delay = if delayed { self.delay() } else { String::new() };
        self.part_after(kind, pins, &delay);
    }

    /// Adds a part with `delay`, as the file has it.
    fn part_after(&mut self, kind: &str, pins: &[(String, String)], delay: &str) {
        let pins: Vec<String> = pins.iter().map(|(pin, net)| format!("\"{pin}\": \"{net}\"")).collect();
        let (n, pins) = (self.count, pins.join(", "));
        writeln!(self.parts, "    \"p{n}\": (kind: {kind}, pins: {{ {pins} }}{delay}),").unwrap();
        self.count += 1;
    }

    /// Adds a part whose inputs, given by name and width, read nets that are
    /// there, and whose outputs drive new ones.
    fn add(&mut self, kind: &str, inputs: &[(&str, u32)], outputs: &[(&str, u32)]) {
        let inputs: Vec<_> = inputs.iter().map(|&(pin, width)| (pin.to_string(), self.some(width))).collect();
        let outputs: Vec<_> =
            outputs.iter().map(|&(pin, width)| (pin.to_string(), self.net(width))).collect();
        self.part(kind, &[inputs, outputs].concat(), true);
    }

    fn gate(&mut self) {
        let kind = self.random.pick(&["And", "Or", "Xor", "Nand", "Nor", "Xnor", "Not", "Buffer"]);
        let width = if self.random.below(4) == 0 { 4 } else { 1 };
        let inputs = [("in0", width), ("in1", width), ("in2", width)];
        if matches!(kind, "Not" | "Buffer") {
            return self.add(&format!("{kind}(width: {width})"), &[("in", width)], &[("out", width)]);
        }
        let n = 2 + self.random.below(3) / 2;
        self.add(&format!("{kind}(inputs: {n}, width: {width})"), &inputs[..n], &[("out", width)]);
    }

    /// A part that a circuit file has a kind for, other than a gate.
    fn block(&mut self) {
        let (start, bit) = (self.random.below(16), self.random.below(2));
        let words: Vec<String> = (0..16).map(|_| format!("{:x}", self.random.below(16))).collect();
        let words = words.join(" ");
        let (q, both) = ([("q", 4)], [("q", 1), ("nq", 1)]);
        match self.random.below(17) {
            0 => self.add("Adder(width: 4)", &[("a", 4), ("b", 4), ("cin", 1)], &[("sum", 4), ("cout", 1)]),
            1 => self.add("Mux(width: 4)", &[("in0", 4), ("in1", 4), ("sel", 1)], &[("out", 4)]),
            2 => {
                let inputs = [("in0", 1), ("in1", 1), ("in2", 1), ("in3", 1), ("sel", 2)];
                self.add("Mux(select: 2)", &inputs, &[("out", 1)]);
            }
            3 => {
                let outputs = [("out0", 1), ("out1", 1), ("out2", 1), ("out3", 1)];
                self.add("Decoder(select: 2)", &[("in", 2), ("en", 1)], &outputs);
            }
            4 => self.add("Comparator(width: 4)", &[("a", 4), ("b", 4)], &[("lt", 1), ("eq", 1), ("gt", 1)]),
            5 => self.add("Split(fields: [1, 1, 2])", &[("in", 4)], &[("out0", 1), ("out1", 1), ("out2", 2)]),
            6 => self.add("Merge(fields: [2, 2])", &[("in0", 2), ("in1", 2)], &[("out", 4)]),
            7 | 8 => {
                // Enabled or cleared.
                let other = self.random.pick(&["en", "clr"]);
                let kind = format!("Register(width: 4, initial: \"{start}\")");
                self.add(&kind, &[("d", 4), ("clk", 1), (other, 1)], &q);
            }
            9 => {
                let kind = format!("Counter(width: 4, initial: \"{start}\")");
                self.add(&kind, &[("clk", 1), ("en", 1)], &[("q", 4), ("carry", 1)]);
            }
            10 => {
                // Not both: let go of together, they leave it unknown.
                let force = self.random.pick(&["set", "reset"]);
                let kind = format!("DFlipFlop(initial: \"{bit}\")");
                self.add(&kind, &[("d", 1), ("clk", 1), (force, 1)], &both);
            }
            11 => self.add(&format!("TFlipFlop(initial: \"{bit}\")"), &[("t", 1), ("clk", 1)], &both),
            12 => {
                let kind = format!("JkFlipFlop(initial: \"{bit}\")");
                self.add(&kind, &[("j", 1), ("k", 1), ("clk", 1), ("reset", 1)], &both);
            }
            13 => self.add("DLatch", &[("d", 1), ("en", 1)], &both),
            14 => {
                let kind = format!("Rom(addr_width: 4, data_width: 4, contents: \"{words}\")");
                self.add(&kind, &[("addr", 4)], &[("data", 4)]);
            }
            15 => {
                let kind = format!("Ram(addr_width: 4, data_width: 4, contents: \"{words}\")");
                self.add(&kind, &[("addr", 4), ("d", 4), ("we", 1), ("clk", 1)], &q);
            }
            _ => {
                let kind = format!("ShiftRegister(length: 4, initial: \"{start}\")");
                self.add(&kind, &[("in", 1), ("clk", 1), ("shift", 1)], &[("q", 4), ("out", 1)]);
            }
        }
    }

    /// Several parts that drive one net in turns, with a pull-up or
    /// pull-down for when none does.
    fn shared(&mut self) {
        let width = if self.random.below(2) == 0 { 4 } else { 1 };
        let mut select = vec![("in".to_string(), self.some(2))];
        select.extend((0..4).map(|i| (format!("out{i}"), self.net(1))));
        self.part("Decoder(select: 2)", &select, true);
        let bus = self.net(width);
        for (_, enable) in &select[1..3 + self.random.below(3)] {
            let pins = [("in", self.some(width)), ("en", enable.clone()), ("out", bus.clone())];
            let pins = pins.map(|(pin, net)| (pin.to_string(), net));
            self.part(&format!("TriState(width: {width})"), &pins, true);
        }
        // A contact would have a pull-down fight the pull-ups it joins it to.
        let pull = if self.contacts { "PullUp" } else { self.random.pick(&["PullUp", "PullDown"]) };
        self.part(&format!("{pull}(width: {width})"), &[("out".into(), bus)], false);
    }

    /// A net that is pulled up, for contacts to join to others: one that
    /// they leave open is known then.
    fn open(&mut self, width: u32) -> String {
        let net = self.net(width);
        self.part(&format!("PullUp(width: {width})"), &[("out".into(), net.clone())], false);
        net
    }

    /// A net that is always low.
    fn low(&mut self, width: u32) -> String {
        let net = self.net(width);
        let kind = format!("Constant(width: {width}, value: \"0\")");
        self.part(&kind, &[("out".into(), net.clone())], false);
        net
    }

    /// Open-drain lines, each pulled low now and then.
    fn lines(&mut self, width: u32, count: usize) -> Vec<String> {
        // What pulls them is there before: none is let go of by itself, in a
        // loop that takes no time to go round.
        let enables: Vec<String> = (0..count).map(|_| self.some(1)).collect();
        let line = |enable| {
            let net = self.open(width);
            let pins = [("in", self.low(width)), ("en", enable), ("out", net.clone())];
            let pins = pins.map(|(pin, net)| (pin.to_string(), net));
            self.part(&format!("TriState(width: {width})"), &pins, true);
            net
        };
        enables.into_iter().map(line).collect()
    }

    /// A chip of analog switches: each picks one of its signals, sends one
    /// to one of several nets, or joins open-drain lines.
    fn analog(&mut self) {
        let name = self.random.pick(&["4051", "4052", "4053", "4066"]);
        let chip = library::chips().into_iter().find(|chip| chip.name == name).expect("a chip");
        let part = chip.build(&BTreeMap::new()).expect("it takes its defaults");
        let picks = self.random.below(3);
        let mut pins = Vec::new();
        for spec in part.pins() {
            // The pin that others are joined to, or either of two.
            let common = spec.name.ends_with("COM") || name == "4066" && spec.name.ends_with('1');
            let net = match picks {
                _ if spec.dir == PinDir::In => self.some(1),
                0 if common => self.open(1),
                1 if !common => self.open(1),
                2 => self.lines(1, 1).remove(0),
                _ => self.some(1),
            };
            pins.push((spec.name.to_string(), net));
        }
        self.part(&format!("Chip(name: \"{name}\")"), &pins, true);
    }

    /// A switch with contacts, or a relay: each of its poles picks one of two
    /// signals, sends one to either of two nets, or joins open-drain lines,
    /// each pulled low from its own side. Its nets are there for other
    /// switches, so that some are in a row.
    fn contacts(&mut self) {
        let width = if self.random.below(3) == 0 { 4 } else { 1 };
        let poles = 1 + self.random.below(3);
        // A relay's coil is between two nets that are there before, or it
        // would break its own current, over and over.
        let coil = (self.random.below(2) == 0).then(|| [self.some(1), self.some(1)]);
        let mut pins = Vec::new();
        for pole in 1..=poles {
            let [c, a, b] = match self.random.below(3) {
                0 => [self.open(width), self.some(width), self.some(width)],
                1 => [self.some(width), self.open(width), self.open(width)],
                _ => {
                    let lines = self.lines(width, 3);
                    lines.try_into().expect("three lines")
                }
            };
            let name = |pin: &str| if poles == 1 { pin.to_string() } else { format!("{pin}{pole}") };
            pins.extend([(name("c"), c), (name("a"), a), (name("b"), b)]);
        }
        self.moved(poles, width, coil, pins);
    }

    /// Two to four contacts between the same three lines, side by side or
    /// round in a ring, or both, as they are thrown.
    fn ring(&mut self) {
        let width = if self.random.below(3) == 0 { 4 } else { 1 };
        let coils: Vec<_> = (0..2 + self.random.below(3))
            .map(|_| (self.random.below(2) == 0).then(|| [self.some(1), self.some(1)]))
            .collect();
        let lines = self.lines(width, 3);
        for coil in coils {
            let turn = self.random.below(3);
            let pins = [0, 1, 2].map(|pin| lines[(pin + turn) % 3].clone());
            self.moved(1, width, coil, ["c", "a", "b"].map(String::from).into_iter().zip(pins).collect());
        }
    }

    /// Double-throw contacts with these pins, moved by a relay's coil
    /// between two nets, or by hand.
    fn moved(
        &mut self,
        poles: usize,
        width: u32,
        coil: Option<[String; 2]>,
        mut pins: Vec<(String, String)>,
    ) {
        if let Some(coil) = coil {
            pins.extend(["coil1", "coil2"].map(String::from).into_iter().zip(coil));
            let mut ns = || [2, 5, 10, 20, 50][self.random.below(5)];
            let (pull_in, let_go) = (ns(), ns());
            let kind = format!("Relay(poles: {poles}, width: {width})");
            return self.part_after(&kind, &pins, &format!(", delay: \"{pull_in}ns/{let_go}ns\""));
        }
        let (to_b, momentary) = (self.random.below(2) == 0, self.random.below(2) == 0);
        let kind = format!("Throw(poles: {poles}, width: {width}, to_b: {to_b}, momentary: {momentary})");
        // Contacts take no time, whatever delay they are given.
        self.part(&kind, &pins, true);
    }

    /// One of `chips`. What may let go of a net has it pulled up.
    fn chip(&mut self, chips: &[&'static ChipInfo]) {
        let chip = self.random.pick(chips);
        let part = chip.build(&BTreeMap::new()).expect("it takes its defaults");
        let (inputs, outputs): (Vec<_>, Vec<_>) =
            part.pins().into_iter().partition(|spec| spec.dir == PinDir::In);
        let mut pins: Vec<(String, String)> =
            inputs.iter().map(|spec| (spec.name.to_string(), self.some(spec.width))).collect();
        for spec in &outputs {
            let net = self.net(spec.width);
            pins.push((spec.name.to_string(), net.clone()));
            let of_package = chip.dip.and_then(|dip| dip.pins().into_iter().find(|p| p.name == spec.name));
            if of_package.is_none_or(|pin| pin.kind != DipPinKind::Output) {
                self.part(&format!("PullUp(width: {})", spec.width), &[("out".into(), net)], false);
            }
        }
        self.part(&format!("Chip(name: \"{}\")", chip.name), &pins, true);
    }
}

/// The chips of the library that `wanted` picks, for [`circuit`] to use, but
/// for those with switch contacts, whose pins cannot be wired to any net
/// (see [`Maker::analog`]).
pub fn chips(wanted: impl Fn(&ChipInfo) -> bool) -> Vec<&'static ChipInfo> {
    let runs = |chip: &ChipInfo| {
        let part = chip.build(&BTreeMap::new());
        part.is_ok_and(|part| part.pins().iter().all(|pin| pin.dir != PinDir::Pass && pin.width <= 64))
    };
    library::chips().into_iter().filter(|chip| wanted(chip) && runs(chip)).collect()
}

/// The text of a circuit made up from `seed`, of about `size` parts, half of
/// them `chips` if there are any, and some switches with `contacts`.
pub fn circuit(seed: u64, size: usize, chips: &[&'static ChipInfo], contacts: bool) -> String {
    let mut m =
        Maker { random: Random::new(seed), nets: Vec::new(), parts: String::new(), count: 0, contacts };
    // One or two clocks, three inputs, and counters, for much to happen.
    for _ in 0..1 + m.random.below(2) {
        let period = [20, 34, 50, 100, 166, 250, 400][m.random.below(7)];
        let (phase, out) = (QUIET / NS + m.random.below(period) as u64, m.net(1));
        let kind = format!("Clock(period: \"{period}ns\", phase: \"{phase}ns\")");
        m.part(&kind, &[("out".into(), out)], false);
    }
    for width in [1, 1, 4] {
        let kind = format!("Input(width: {width}, initial: \"{}\")", m.random.below(2));
        let out = m.net(width);
        m.part(&kind, &[("out".into(), out)], false);
    }
    for _ in 0..3 {
        let clock = m.random.pick(&["n0", "n0", "n1"]).to_string();
        let start = m.random.below(16);
        let (q, carry) = (m.net(4), m.net(1));
        let pins = [("clk", clock), ("q", q.clone()), ("carry", carry)];
        let pins = pins.map(|(pin, net)| (pin.to_string(), net));
        m.part(&format!("Counter(width: 4, initial: \"{start}\")"), &pins, true);
        let mut bits = vec![("in".to_string(), q)];
        bits.extend((0..4).map(|i| (format!("out{i}"), m.net(1))));
        m.part("Split(fields: [1, 1, 1, 1])", &bits, false);
    }
    while m.count < size {
        if contacts && m.random.below(4) == 0 {
            match m.random.below(4) {
                0 => m.analog(),
                1 => m.ring(),
                _ => m.contacts(),
            }
        }
        match m.random.below(20) {
            0..10 if !chips.is_empty() => m.chip(chips),
            n if n % 10 < 5 => m.gate(),
            n if n % 10 < 9 => m.block(),
            _ => m.shared(),
        }
    }
    let nets: Vec<String> = m.nets.iter().map(|(name, width)| format!("\"{name}\": {width}")).collect();
    let (nets, parts) = (nets.join(", "), m.parts);
    format!("Circuit(format_version: 5, name: \"random{seed}\", nets: {{ {nets} }}, parts: {{\n{parts}}})\n")
}

/// The inputs of the circuit in `file`, and their widths.
pub fn inputs(file: &CircuitFile) -> Vec<(String, u32)> {
    let netlist = file.netlist().unwrap();
    let width = |kind: &PartKind| match kind {
        PartKind::Input { width, .. } => Some(*width),
        PartKind::Button { .. } | PartKind::Throw { .. } => Some(1),
        _ => None,
    };
    netlist.parts.iter().filter_map(|p| Some((p.name.clone(), width(p.kind.as_ref()?)?))).collect()
}

/// Runs `k`, the circuit in `file`, until about `until`, in so many turns,
/// and after each does something to it from outside: sets an input, changes
/// a word of a memory, or presses a key. Gives what becomes of it, a line
/// for each turn: a number for the values of all nets, and how many parts
/// were computed; and then every net, or why it stopped.
pub fn play<C: Code>(k: &mut Kernel<C>, file: &CircuitFile, turns: u64, until: Time) -> String {
    let mut random = Random::new(until);
    let inputs = inputs(file);
    let parts: Vec<String> = file.netlist().unwrap().parts.into_iter().map(|p| p.name).collect();
    let memories: Vec<&String> = parts.iter().filter(|name| k.memory_mut(name).is_some()).collect();
    let mut takes_keys =
        |name: &String| k.component_mut(name).and_then(|c| c.device()).is_some_and(|d| d.takes_keys());
    let keyboards: Vec<&String> = parts.iter().filter(|name| takes_keys(name)).collect();
    let mut said = String::new();
    for turn in 0..turns {
        let at = until / turns * turn + random.next() % (until / turns);
        if let Err(e) = k.run_until(at) {
            return said + &format!("{e}\n");
        }
        let nets = 0..k.net_names().len() as u32;
        let all = nets.fold(0u64, |all, n| (all ^ k.value(n)).wrapping_mul(0x0100_0000_01b3).rotate_left(23));
        writeln!(said, "at {at}: {all:016x}, {} computed", k.evaluations()).unwrap();
        let (which, value) = (random.next() as usize, random.next());
        let mut done = Ok(());
        match value % 3 {
            0 if !inputs.is_empty() => {
                let (name, width) = &inputs[which % inputs.len()];
                done = k.set_input(name, value >> 8 & ((1 << width) - 1));
            }
            1 if !memories.is_empty() => {
                let name = memories[which % memories.len()];
                let words = k.memory_mut(name).expect("a memory");
                words[(value >> 8) as usize % words.len()] ^= 1;
                done = k.wake_part(name);
            }
            2 if !keyboards.is_empty() => {
                let name = keyboards[which % keyboards.len()];
                k.component_mut(name)
                    .and_then(|c| c.device())
                    .expect("a keyboard")
                    .key(b'a' + value as u8 % 26);
                done = k.wake_part(name);
            }
            _ => {}
        }
        if let Err(e) = done {
            return said + &format!("{e}\n");
        }
    }
    for (n, name) in k.net_names().iter().enumerate() {
        writeln!(said, "{name} {:#x}", k.value(n as u32)).unwrap();
    }
    said
}
