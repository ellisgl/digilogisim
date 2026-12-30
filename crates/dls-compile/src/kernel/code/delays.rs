//! A circuit written out as Rust with [`Timing::Delays`]: what a part
//! drives reaches its nets after the part's own delay. It does what
//! [`Interpreted`] does, turn for turn.
//!
//! An output pin is a *unit*, whose bits change together. The units whose
//! parts have the same delay are the bits of a *lane*, or of several where
//! one word has no room for them. So all the changes of a lane that come at
//! one time are a word too, and these words are what waits: in a queue
//! (`at`, `lane` and `units`) with the next one last, and short, as few
//! times are waited for at once. A pulse shorter than the delay is swallowed
//! by clearing its unit's bit in the words of the lane. The clocks' edges are
//! units too, of lanes of their own.
//!
//! Each *turn* makes the changes that come at a time, computes every part
//! that these have woken, from the nets as they are then, and queues what
//! the parts have to change. Nothing woken is left for the next turn, so
//! what is waiting (`Wake`) is known to the compiler when a turn starts:
//! nothing. In most turns one part changes, and nothing else does. For that
//! each has a function, found in a table (`TURNS`), which need only ask of
//! the parts that read it whether they are woken.
//!
//! A part can say which of its inputs matter until it is next computed
//! ([`PinBits::care`](dls_core::PinBits::care)). What part 1 said last is
//! `k1`, and a word `h` has, for some bits of a net, a bit for each part to
//! which they now matter: a change of the bits wakes only those.
//!
//! The functions it writes, by what they are for:
//!
//! - `p1`: compute part 1, and give the units of it that are to change;
//! - `e1`: run a part's own two-state code;
//! - `c1`: make the changes of field 1, the output pins that a part has in
//!   one word (`to1`: what it is to drive, `is1`: what it drives);
//! - `a1`: a turn in which field 1 changes, and nothing else does; `t1`:
//!   one in which clock 1 does;
//! - `d1`: set driver 1; `x1`: work out net 1, which several parts drive,
//!   once they have; `n1`: set net 1, and wake what reads it;
//! - `run`: the loop; `turn`: a turn of any kind; `finish`: the end of one,
//!   from the parts woken.

use std::collections::BTreeSet;

use dls_core::DelayMode;
use dls_parts::dip::bits;

use super::*;

/// The most parts that a turn of its own asks whether they are woken: with
/// more, it goes through the words that say so instead.
const READERS: usize = 32;

/// Output pins of a part that are kept in one word, and are units of one
/// lane.
struct Field {
    part: usize,
    /// Each pin, its first bit in the word, and its unit.
    pins: Vec<(usize, u32, u32)>,
    /// None for a part whose changes the host keeps: one with a delay that
    /// is not the same for every change.
    lane: Option<usize>,
    /// Whether the part never lets go of any of them.
    sure: bool,
}

/// What a part drives, as the code that works it out leaves it: values and
/// enabled bits.
enum Outputs {
    /// Of its only field.
    Word(String, String),
    /// Of each output pin.
    Pins(Vec<(usize, String, String)>),
}

/// What the code is written from, and what is worked out about the delays.
struct Delays<'a> {
    w: Writer<'a>,
    fields: Vec<Field>,
    /// The fields of each part.
    of: Vec<Vec<usize>>,
    /// The delay of each lane.
    lanes: Vec<Time>,
    /// The clocks. The edge of each is a unit too, of lanes after those.
    clocks: Vec<usize>,
    /// The nets that several parts drive bits of, by their bit of `x`, with
    /// those bits.
    shared: Vec<(usize, u64)>,
}

impl Host {
    /// The generated code for [`Timing::Delays`], but for its fingerprint.
    pub(in crate::kernel) fn delays_text(&self) -> String {
        let mut o = String::new();
        Delays::new(self).write(&mut o).expect("writing to a string");
        o
    }
}

/// True if a part's changes all come after the same time, and are taken
/// back if they are too short.
fn plain(delay: Delay) -> bool {
    delay.rise == delay.fall && delay.mode == DelayMode::Inertial
}

impl<'a> Delays<'a> {
    fn new(h: &'a Host) -> Delays<'a> {
        let mut w = Writer::new(h, None);
        let computed = |p: &Part| !matches!(p.body, Body::Constant(_) | Body::Input(_) | Body::Clock { .. });
        let mut bits = 0..;
        let bits = h.parts.iter().map(|p| if computed(p) { bits.next().unwrap() } else { NONE });
        w.turns = Some(Turns::new(h, bits.collect()));

        // The fields, by the delay of their pins, for each lane to have
        // parts next to each other.
        let mut fields: Vec<(Option<Time>, Field)> = Vec::new();
        for (part, p) in h.parts.iter().enumerate() {
            if matches!(p.body, Body::Constant(_)) || p.hosted() {
                continue;
            }
            let delay = |pin: usize| {
                let bits = to_word::<true>(mask(p.widths[pin]), p.shifts[pin], &h.slots);
                let pins = &h.driver_pins[p.drivers[pin] as usize];
                pins.iter().find(|(of, _)| *of == bits).expect("its driver has the pin").1
            };
            let outputs: Vec<usize> = (0..p.drivers.len()).filter(|&pin| p.drivers[pin] != NONE).collect();
            let odd = outputs.iter().any(|&pin| !plain(delay(pin)));
            // A chip's code gives each pin a bit of its own.
            let place = |pin: usize| match &p.body {
                Body::Dip { outputs, .. } => {
                    let (_, _, bits) = outputs.iter().find(|o| o.0 == p.drivers[pin]).expect("an output");
                    let at = |&&(_, at): &&(u32, u32)| at == p.shifts[pin];
                    Some(bits.iter().find(at).expect("a pin of it").0)
                }
                _ => None,
            };
            let mut lane: Option<(Option<Time>, Field, u32)> = None;
            for pin in outputs {
                let time = (!odd).then(|| delay(pin).rise);
                let width = p.widths[pin];
                let fits = |(of, _, used): &(Option<Time>, Field, u32)| *of == time && used + width <= 64;
                if !lane.as_ref().is_some_and(fits) {
                    fields.extend(lane.take().map(|(time, field, _)| (time, field)));
                    let sure = w.sure(p);
                    lane = Some((time, Field { part, pins: Vec::new(), lane: None, sure }, 0));
                }
                let (_, field, used) = lane.as_mut().expect("it is there now");
                let at = place(pin).unwrap_or(*used);
                field.pins.push((pin, at, 0));
                *used += width;
            }
            fields.extend(lane.map(|(time, field, _)| (time, field)));
        }

        // Each lane's units, a field's next to each other.
        let times: BTreeSet<Time> = fields.iter().filter_map(|f| f.0).collect();
        let mut lanes: Vec<Time> = Vec::new();
        for time in times {
            let mut used = 64;
            for (_, field) in fields.iter_mut().filter(|f| f.0 == Some(time)) {
                let p = &h.parts[field.part];
                let single = field.pins.iter().all(|&(pin, ..)| p.widths[pin] == 1);
                // Pins of one bit are units in the order of their bits, for
                // all of them to move together.
                let low = field.pins.iter().map(|pin| pin.1).min().unwrap_or(0);
                let unit = |k: usize, at: u32| if single { at - low } else { k as u32 };
                let last = field.pins.iter().enumerate().map(|(k, pin)| unit(k, pin.1)).max().unwrap_or(0);
                if used + last >= 64 {
                    lanes.push(time);
                    used = 0;
                }
                for (k, pin) in field.pins.iter_mut().enumerate() {
                    pin.2 = used + unit(k, pin.1);
                }
                field.lane = Some(lanes.len() - 1);
                used += last + 1;
            }
        }
        let fields: Vec<Field> = fields.into_iter().map(|f| f.1).collect();
        let mut of = vec![Vec::new(); h.parts.len()];
        for (k, field) in fields.iter().enumerate() {
            of[field.part].push(k);
        }
        let clocks = (0..h.parts.len()).filter(|&i| matches!(h.parts[i].body, Body::Clock { .. })).collect();
        let mut shared: BTreeMap<usize, u64> = BTreeMap::new();
        for d in 0..h.driver_net.len() {
            if w.constant[d].is_none() && w.others[d].iter().any(|&e| w.constant[e as usize].is_none()) {
                *shared.entry(h.driver_net[d] as usize).or_default() |= h.driver_mask[d];
            }
        }
        Delays { w, fields, of, lanes, clocks, shared: shared.into_iter().collect() }
    }

    fn part(&self, i: usize) -> &'a Part {
        &self.w.h.parts[i]
    }

    /// True for a part whose changes the host keeps, though it does not
    /// compute it.
    fn odd(&self, i: usize) -> bool {
        self.of[i].iter().any(|&k| self.fields[k].lane.is_none())
    }

    /// The bits of field `k`'s word that are its pins'.
    fn bits(&self, k: usize) -> u64 {
        let f = &self.fields[k];
        f.pins.iter().fold(0, |m, &(pin, at, _)| m | mask(self.part(f.part).widths[pin]) << at)
    }

    /// The bits of its lane that are field `k`'s units.
    fn units(&self, k: usize) -> u64 {
        self.fields[k].pins.iter().fold(0, |m, pin| m | 1 << pin.2)
    }

    /// Whether every pin of field `k` is one bit.
    fn single(&self, k: usize) -> bool {
        let f = &self.fields[k];
        f.pins.iter().all(|&(pin, ..)| self.part(f.part).widths[pin] == 1)
    }

    /// The units of field `k` with a bit in the word `x`, which has none but
    /// the field's.
    fn units_of(&self, k: usize, x: &str) -> String {
        let f = &self.fields[k];
        let p = self.part(f.part);
        let one = |pin: &&(usize, u32, u32)| p.widths[pin.0] == 1;
        let moves: Vec<(u32, u32)> = f.pins.iter().filter(one).map(|&(_, at, unit)| (at, unit)).collect();
        let mut terms = Vec::new();
        if !moves.is_empty() {
            terms.push(moved(x, self.bits(k), &moves));
        }
        for &(pin, at, unit) in f.pins.iter().filter(|pin| !one(pin)) {
            let any = match mask(p.widths[pin]) << at {
                bits if bits == self.bits(k) => format!("{x} != 0"),
                bits => format!("{x} & {bits:#x} != 0"),
            };
            terms.push(format!("(({any}) as u64) << {unit}"));
        }
        or(&terms, 0)
    }

    /// The bits of field `k`'s word that belong to its units among `units`,
    /// a word of its lane.
    fn bits_of(&self, k: usize, units: &str) -> String {
        let f = &self.fields[k];
        let p = self.part(f.part);
        let one = |pin: &&(usize, u32, u32)| p.widths[pin.0] == 1;
        let moves: Vec<(u32, u32)> = f.pins.iter().filter(one).map(|&(_, at, unit)| (unit, at)).collect();
        let mut terms = Vec::new();
        if !moves.is_empty() {
            terms.push(moved(units, !0, &moves));
        }
        for &(pin, at, unit) in f.pins.iter().filter(|pin| !one(pin)) {
            let bits = mask(p.widths[pin]) << at;
            terms.push(format!("(({units} >> {unit} & 1).wrapping_neg() & {bits:#x})"));
        }
        or(&terms, 0)
    }

    /// Where the bits of pin `pin` of part `p`, the first at `at` of a word,
    /// are in its net's word: (from, to).
    fn places(&self, p: &Part, pin: usize, at: u32) -> Vec<(u32, u32)> {
        let place = p.shifts[pin];
        if place & IN_RUNS != 0 {
            let runs = &self.w.h.slots[(place & !IN_RUNS) as usize].runs;
            return runs
                .iter()
                .flat_map(|r| (0..r.width).map(move |k| (at + r.from + k, r.to + k)))
                .collect();
        }
        (0..p.widths[pin]).map(|k| (at + k, place + k)).collect()
    }

    /// The drivers of field `k`, each with the field's bits it drives and
    /// where these are in its net's word.
    fn drivers(&self, k: usize) -> Vec<DipDrive> {
        let f = &self.fields[k];
        let p = self.part(f.part);
        let mut drivers: Vec<DipDrive> = Vec::new();
        for &(pin, at, _) in &f.pins {
            let (d, bits) = (p.drivers[pin], mask(p.widths[pin]) << at);
            let places = self.places(p, pin, at);
            match drivers.iter_mut().find(|driver| driver.0 == d) {
                Some(driver) => {
                    driver.1 |= bits;
                    driver.2.extend(places);
                }
                None => drivers.push((d, bits, places)),
            }
        }
        drivers
    }

    /// The code for what driver `d` drives of the bits of `word`, `places`
    /// giving where they go.
    fn driven(&self, k: usize, word: &str, places: &[(u32, u32)]) -> String {
        moved(word, self.bits(k), places)
    }

    /// The words that `Wake` has of each kind: parts to compute, clocks that
    /// have risen, and nets to work out once every driver has changed; and
    /// the lanes with no delay.
    fn wake_words(&self) -> [(char, usize); 3] {
        let parts = self.turns().bits.iter().filter(|&&bit| bit != NONE).count();
        [
            ('g', parts.div_ceil(WORD)),
            ('r', self.w.rises.len().div_ceil(WORD)),
            ('x', self.shared.len().div_ceil(WORD)),
        ]
    }

    /// How the parts are woken.
    fn turns(&self) -> &Turns {
        self.w.turns.as_ref().expect("the writer is told")
    }

    fn count(&self, name: char) -> usize {
        self.wake_words().iter().find(|w| w.0 == name).map_or(0, |w| w.1)
    }

    /// The lanes with no delay that a clock's changes are in.
    fn at_once(&self) -> BTreeSet<usize> {
        self.clocks.iter().filter_map(|&i| self.fields[self.of[i][0]].lane).collect()
    }

    fn write(&self, o: &mut String) -> std::fmt::Result {
        let h = self.w.h;
        // One slot for each unit at most, once the empty ones are gone, and
        // one for each clock; two that never come, and room for a new one.
        let units: u32 = (0..self.fields.len()).map(|k| self.units(k).count_ones()).sum();
        let queue = (units as usize + self.clocks.len() + 3).next_power_of_two().max(16);
        let mut wake: String = self
            .wake_words()
            .iter()
            .flat_map(|&(c, n)| (0..n).map(move |i| format!("    {c}{i}: u64,\n")))
            .collect();
        self.at_once().iter().for_each(|lane| writeln!(wake, "    z{lane}: u64,").unwrap());
        write!(
            o,
            r#"// Generated by dls-compile: a circuit's state, and the loop that runs it,
// every part's changes coming after its own delay.
// Do not edit; generate it again when the circuit changes.
#![allow(clippy::all, dead_code, non_snake_case, unreachable_code, unreachable_patterns, unused_imports, unused_mut, unused_parens, unused_variables)]

use dls_compile::kernel::{{Drive, Host, Nets, SETTLE_LIMIT, Started, Timing}};
use dls_core::{{BitCode, BitIo, Component, PinBits, Time}};
use dls_parts::bits as parts;
use dls_parts::dip::bits;

const NETS: usize = {nets};
const DRIVERS: usize = {drivers};
/// Room in the queue for every change there can be at once.
const QUEUE: usize = {queue};
/// A lane that nothing is in.
const NEVER: u32 = {never};

/// What a turn has woken: parts to compute, clocks that have risen, and nets
/// to work out; and what clocks change at once.
#[derive(Clone, Copy, Default)]
struct Wake {{
{wake}}}

/// The circuit's state, once it is started.
#[derive(Default)]
pub struct Code {{
    state: Option<Box<State>>,
}}

impl Code {{
    fn state(&self) -> &State {{
        self.state.as_ref().expect("the kernel starts it first")
    }}

    fn state_mut(&mut self) -> &mut State {{
        self.state.as_mut().expect("the kernel starts it first")
    }}
}}

"#,
            nets = h.masks.len(),
            drivers = h.driver_net.len(),
            never = self.lanes.len() + self.clocks.len().div_ceil(WORD),
        )?;
        self.write_state(o)?;
        self.write_marks(o)?;
        self.write_set_input(o)?;
        self.write_queue(o)?;
        self.write_run(o)?;
        self.write_turn(o)?;
        self.write_finish(o)?;
        for i in 0..h.parts.len() {
            self.write_part(o, i)?;
        }
        for k in 0..self.fields.len() {
            self.write_field(o, k)?;
        }
        for c in 0..self.clocks.len() {
            self.write_clock(o, c)?;
        }
        for d in 0..h.driver_net.len() {
            self.write_driver(o, d)?;
        }
        for x in 0..self.shared.len() {
            self.write_shared(o, x)?;
        }
        for n in 0..h.masks.len() {
            self.w.write_net(o, n)?;
        }
        writeln!(o, "}}")?;
        self.write_turns(o)?;
        for i in 0..h.parts.len() {
            self.w.write_pins(o, i)?;
        }
        Ok(())
    }

    /// The table of what does the turn in which a unit changes, and nothing
    /// before it in its lane does.
    fn write_turns(&self, o: &mut String) -> std::fmt::Result {
        let lanes = self.lanes.len() + self.clocks.len().div_ceil(WORD);
        let mut turns = vec!["never".to_string(); lanes * WORD];
        for (k, f) in self.fields.iter().enumerate() {
            let Some(lane) = f.lane else { continue };
            f.pins.iter().for_each(|pin| turns[lane * WORD + pin.2 as usize] = format!("a{k}"));
        }
        for c in 0..self.clocks.len() {
            turns[self.lanes.len() * WORD + c] = format!("t{c}");
        }
        writeln!(o, "\n/// What does the turn of each unit, by lane, or of each clock's edge.")?;
        writeln!(o, "static TURNS: [fn(&mut State, &mut Host, Time, u64); {}] = [", turns.len())?;
        for lane in turns.chunks(8) {
            let line: Vec<String> = lane.iter().map(|turn| format!("State::{turn},")).collect();
            writeln!(o, "    {}", line.join(" "))?;
        }
        writeln!(o, "];")
    }

    /// The lane of clock `c`'s edge, and its unit there.
    fn edge(&self, c: usize) -> (usize, u64) {
        (self.lanes.len() + c / WORD, 1 << (c % WORD))
    }

    /// The state, how it starts, and what the kernel asks of it.
    fn write_state(&self, o: &mut String) -> std::fmt::Result {
        let h = self.w.h;
        let (mut fields, mut inits) = (String::new(), String::new());
        let mut field = |doc: &str, name: String, of: &str, init: &str| {
            writeln!(fields, "    /// {doc}\n    {name}: {of},").unwrap();
            writeln!(inits, "            {name}: {init},").unwrap();
        };
        let (mut parts_ref, mut parts_mut, mut memories) = (String::new(), String::new(), String::new());
        for (i, p) in h.parts.iter().enumerate() {
            let name = comment(&p.name);
            match &p.body {
                Body::Dip { code, .. } if p.sequential => {
                    let doc = format!("{} {name}: its registers", code.chip);
                    field(&doc, format!("s{i}"), "u64", &format!("host.registers({i})"));
                }
                Body::Clock { phase, .. } if self.w.falls_unseen(p) => {
                    field(
                        &format!("Clock {name}: its next rise"),
                        format!("at{i}"),
                        "Time",
                        &phase.to_string(),
                    );
                }
                Body::Rom { mem } | Body::Ram { mem } => {
                    let len = h.memory_lens[*mem as usize];
                    let take = format!("host.take_memory({mem})");
                    field(&name, format!("m{mem}"), &format!("Box<[u64; {len}]>"), &take);
                    writeln!(memories, "            {mem} => &mut self.m{mem}[..],")?;
                }
                Body::Bits { inline: None, codegen: Some(Codegen { path, .. }), .. } => {
                    let of = format!("[(u64, u64); {}]", p.nets.len());
                    field(
                        &format!("What {name} last drove."),
                        format!("o{i}"),
                        &of,
                        &format!("host.outputs({i})"),
                    );
                    field(&name, format!("b{i}"), path, &format!("host.take({i})"));
                    field("Whether it is to wake.", format!("u{i}"), "bool", "false");
                    writeln!(parts_ref, "            {i} => Some(&self.b{i}),")?;
                    writeln!(parts_mut, "            {i} => Some(&mut self.b{i}),")?;
                }
                _ => {}
            }
        }
        for (k, f) in self.fields.iter().enumerate() {
            let name = comment(&self.part(f.part).name);
            let of = |list: &str| {
                let drivers = self.drivers(k).into_iter().map(|(d, _, places)| {
                    let back: Vec<(u32, u32)> = places.into_iter().map(|(from, to)| (to, from)).collect();
                    moved(&format!("start.{list}[{d}]"), !0, &back)
                });
                or(&drivers.collect::<Vec<_>>(), 0)
            };
            let (value, enable) = (of("driver_value"), of("driver_enable"));
            field(&format!("What {name} drives once its changes have come"), format!("to{k}"), "u64", &value);
            if !f.sure {
                field("and which bits.", format!("to_en{k}"), "u64", &enable);
            }
            if f.lane.is_some() {
                field("What it drives now", format!("is{k}"), "u64", &value);
                if !f.sure {
                    field("and which bits.", format!("is_en{k}"), "u64", &enable);
                }
            }
        }
        for (i, p) in h.parts.iter().enumerate().filter(|(_, p)| p.cares) {
            let doc = format!("The inputs that matter to {}", comment(&p.name));
            field(&doc, format!("k{i}"), "u64", &format!("start.care[{i}]"));
        }
        for (at, (n, bits, _)) in self.turns().heard.iter().enumerate() {
            let mut parts = Vec::new();
            for (i, hears) in self.turns().hears.iter().enumerate() {
                for (_, bit, of) in hears.iter().filter(|own| own.0 == at) {
                    parts.push(format!(
                        "((start.care[{i}] & {of:#x} != 0) as u64) << {}",
                        bit.trailing_zeros()
                    ));
                }
            }
            let doc = format!("The parts to which bits {bits:#x} of {} matter", comment(&h.word_names[*n]));
            field(&doc, format!("h{at}"), "u64", &or(&parts, 0));
        }
        for i in 0..self.w.idles.len().div_ceil(WORD) {
            field("Edges that change nothing, to tell parts of.", format!("i{i}"), "u64", "0");
        }
        let mut edges = String::new();
        for (c, &i) in self.clocks.iter().enumerate() {
            if let Body::Clock { phase, .. } = h.parts[i].body {
                let (lane, unit) = self.edge(c);
                writeln!(edges, "        state.push({phase}, {lane}, {unit:#x});")?;
            }
        }
        write!(
            o,
            r#"struct State {{
    /// The changes to come, the next one last, after two that never do: the
    /// time of each, its lane, and which units of that change.
    at: [Time; QUEUE],
    lane: [u32; QUEUE],
    units: [u64; QUEUE],
    len: usize,
    /// The time of the last turn, and how many there have been at it before.
    now: Time,
    turns: u32,
    /// Parts computed since the host was told.
    computed: u64,
    /// The parts woken from outside.
    woken: Wake,
    /// Each net's value, and its bits that nothing drives.
    v: [u64; NETS],
    f: [u64; NETS],
    /// The value and enabled bits of each driver that shares a net.
    dv: [u64; DRIVERS],
    de: [u64; DRIVERS],
    /// Drives to and from the host.
    drives: Vec<Drive>,
{fields}}}

impl dls_compile::kernel::Code for Code {{
    const FINGERPRINT: Option<u64> = Some(FINGERPRINT);

    fn timing(&self) -> Timing {{
        Timing::Delays
    }}

    fn values(&self) -> &[u64] {{
        &self.state().v
    }}

    fn start(&mut self, host: &mut Host) -> Result<(), u32> {{
        let start = host.start()?;
        let mut state = Box::new(State::new(host, &start));
{edges}        self.state = Some(state);
        Ok(())
    }}

    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {{
        self.state_mut().run(host, until)
    }}

    fn wake(&mut self, _: &Host, p: u32) {{
        State::wake(&mut self.state_mut().woken, p);
    }}

    fn set_input(&mut self, host: &mut Host, p: u32, value: u64) {{
        host.count(1);
        self.state_mut().set_input(host, p, value);
    }}

    fn component(&self, p: u32) -> Option<&dyn Component> {{
        self.state().component(p)
    }}

    fn component_mut(&mut self, p: u32) -> Option<&mut dyn Component> {{
        self.state_mut().component_mut(p)
    }}

    fn memory_mut(&mut self, mem: u32) -> Option<&mut [u64]> {{
        self.state_mut().memory_mut(mem)
    }}
}}

impl State {{
    fn new(host: &mut Host, start: &Started) -> State {{
        State {{
            at: [Time::MAX; QUEUE],
            lane: [NEVER; QUEUE],
            units: [0; QUEUE],
            len: 2,
            now: 0,
            turns: 0,
            computed: 0,
            woken: Wake::default(),
            v: std::array::from_fn(|n| start.values[n]),
            f: std::array::from_fn(|n| start.floating[n]),
            dv: std::array::from_fn(|d| start.driver_value[d]),
            de: std::array::from_fn(|d| start.driver_enable[d]),
            drives: Vec::new(),
{inits}        }}
    }}

    fn component(&self, p: u32) -> Option<&dyn Component> {{
        match p {{
{parts_ref}            _ => None,
        }}
    }}

    fn component_mut(&mut self, p: u32) -> Option<&mut dyn Component> {{
        match p {{
{parts_mut}            _ => None,
        }}
    }}

    fn memory_mut(&mut self, mem: u32) -> Option<&mut [u64]> {{
        Some(match mem {{
{memories}            _ => return None,
        }})
    }}

"#
        )
    }

    /// `wake`: has a part computed, whatever has changed.
    fn write_marks(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    #[cold]\n    #[inline(never)]\n    fn wake(w: &mut Wake, p: u32) {{")?;
        writeln!(o, "        match p {{")?;
        for (i, &at) in self.turns().bits.iter().enumerate().filter(|(_, bit)| **bit != NONE) {
            let (word, bit) = bit('g', at);
            writeln!(o, "            {i} => {word} |= {bit:#x},")?;
        }
        writeln!(o, "            _ => {{}}\n        }}\n    }}\n")
    }

    fn write_set_input(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    fn set_input(&mut self, host: &Host, p: u32, value: u64) {{")?;
        writeln!(o, "        let (lane, units): (u32, u64) = match p {{")?;
        for (i, p) in self.w.h.parts.iter().enumerate() {
            if let (Body::Input(_), Some(lane)) = (&p.body, self.of[i].first().map(|&k| self.fields[k].lane))
            {
                let lane = lane.expect("an input has no delay");
                writeln!(o, "            {i} => ({lane}, self.p{i}(value & {:#x})),", mask(p.widths[0]))?;
            }
        }
        writeln!(o, "            _ => return,\n        }};")?;
        writeln!(o, "        if units != 0 {{\n            self.push(host.now(), lane, units);\n        }}")?;
        writeln!(o, "    }}\n")
    }

    /// The queue.
    fn write_queue(&self, o: &mut String) -> std::fmt::Result {
        o.push_str(
            r#"    /// Has `units` of `lane` change at `at`: before what comes earlier, as
    /// the next change is the last.
    #[inline]
    fn push(&mut self, at: Time, lane: u32, units: u64) {
        if self.len == QUEUE {
            self.drop_empty();
        }
        let mut i = self.len;
        while self.at[(i - 1) % QUEUE] < at {
            self.put(i, i - 1);
            i -= 1;
        }
        self.at[i % QUEUE] = at;
        self.lane[i % QUEUE] = lane;
        self.units[i % QUEUE] = units;
        self.len += 1;
    }

    /// Puts what is at place `from` of the queue at place `to`.
    #[inline]
    fn put(&mut self, to: usize, from: usize) {
        self.at[to % QUEUE] = self.at[from % QUEUE];
        self.lane[to % QUEUE] = self.lane[from % QUEUE];
        self.units[to % QUEUE] = self.units[from % QUEUE];
    }

    /// Drops the changes that have all been taken back.
    #[cold]
    #[inline(never)]
    fn drop_empty(&mut self) {
        let mut kept = 0;
        for i in 0..self.len {
            if self.units[i] != 0 || self.at[i] == Time::MAX {
                self.put(kept, i);
                kept += 1;
            }
        }
        self.len = kept;
    }

    /// Takes back the changes of `units` of `lane` that have not come yet.
    #[cold]
    #[inline(never)]
    fn take_back(&mut self, lane: u32, units: u64) {
        for i in 0..self.len {
            if self.lane[i] == lane {
                self.units[i] &= !units;
            }
        }
    }

"#,
        );
        writeln!(o, "    /// The part whose change is the next of a loop that does not settle.")?;
        writeln!(o, "    #[cold]\n    fn unsettled(&self) -> u32 {{")?;
        writeln!(o, "        let i = self.len - 1;")?;
        writeln!(o, "        match self.lane[i] << 6 | self.units[i].trailing_zeros() {{")?;
        for (k, f) in self.fields.iter().enumerate() {
            if let Some(numbers) = self.numbers(k) {
                writeln!(o, "            {numbers} => {},", f.part)?;
            }
        }
        writeln!(o, "            _ => u32::MAX,\n        }}\n    }}\n")?;
        writeln!(o, "    fn never(&mut self, _: &mut Host, _: Time, _: u64) {{}}\n")
    }

    /// The numbers that field `k`'s units have among those of all lanes, as
    /// a pattern: each by itself, for the compiler to make a table of them.
    fn numbers(&self, k: usize) -> Option<String> {
        let first = self.fields[k].lane? * WORD;
        let numbers: Vec<String> =
            self.fields[k].pins.iter().map(|pin| (first + pin.2 as usize).to_string()).collect();
        Some(numbers.join(" | "))
    }

    /// `run`: the loop.
    fn write_run(&self, o: &mut String) -> std::fmt::Result {
        let woken: Vec<String> = (0..self.count('g')).map(|i| format!("self.woken.g{i}")).collect();
        writeln!(o, "    #[inline(never)]")?;
        writeln!(o, "    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {{")?;
        writeln!(o, "        let end = until.unwrap_or(host.now());")?;
        if !woken.is_empty() {
            writeln!(
                o,
                "        if {} != 0 {{",
                if woken.len() == 1 { woken[0].clone() } else { format!("({})", woken.join(" | ")) }
            )?;
            writeln!(o, "            let (now, mut woken) = (host.now(), std::mem::take(&mut self.woken));")?;
            writeln!(o, "            self.finish(host, now, &mut woken);\n        }}")?;
        }
        write!(
            o,
            r#"        let result = loop {{
            let last = self.len - 1;
            let (first, event) = (self.at[last % QUEUE], host.next_event());
            let at = first.min(event);
            if at > end {{
                break Ok(());
            }}
            if at != self.now {{
                self.now = at;
                self.turns = 0;
                host.set_now(at);
            }} else {{
                self.turns += 1;
                if self.turns > SETTLE_LIMIT {{
                    break Err(self.unsettled());
                }}
            }}
            // Several things at once, or something of the host's.
            if event == at || self.at[(last - 1) % QUEUE] == at {{
                self.turn(host, at);
                continue;
            }}
            self.len = last;
            let units = self.units[last % QUEUE];
            if units != 0 {{
                let unit = self.lane[last % QUEUE] * 64 + units.trailing_zeros();
                TURNS[unit as usize](self, host, at, units);
            }}
        }};
"#
        )?;
        writeln!(
            o,
            "        if let (Some(until), Ok(())) = (until, &result) {{\n            host.set_now(until);"
        )?;
        for &i in &self.clocks {
            let p = self.part(i);
            if let (Body::Clock { low, .. }, true) = (&p.body, self.w.falls_unseen(p)) {
                let k = self.of[i][0];
                writeln!(o, "            if self.to{k} == 1 && self.at{i} - {low} <= until {{")?;
                writeln!(o, "                // Its fall, passed over until now.")?;
                writeln!(o, "                self.to{k} = 0;\n                self.is{k} = 0;")?;
                writeln!(o, "                self.v[{}] = 0;", p.nets[0])?;
                writeln!(o, "                self.computed += 1;\n            }}")?;
            }
        }
        writeln!(
            o,
            "        }}\n        host.count(std::mem::take(&mut self.computed));\n        result\n    }}\n"
        )
    }

    /// `turn`, `several` and `apply`: the changes of a turn of any kind.
    fn write_turn(&self, o: &mut String) -> std::fmt::Result {
        let h = self.w.h;
        write!(
            o,
            r#"    /// A turn at `now` with all that comes then.
    #[inline(never)]
    fn turn(&mut self, host: &mut Host, now: Time) {{
        let mut w = Wake::default();
        while self.at[(self.len - 1) % QUEUE] == now {{
            self.len -= 1;
            let (lane, units) = (self.lane[self.len % QUEUE], self.units[self.len % QUEUE]);
            self.apply(&mut w, now, lane, units);
        }}
        if host.next_event() == now {{
            let mut drives = std::mem::take(&mut self.drives);
            host.arrive(&mut drives);
            for &drive in &drives {{
                self.drive(&mut w, drive);
            }}
            drives.clear();
            self.drives = drives;
            while host.next_timer() == now {{
                let Some(p) = host.due() else {{ break }};
                match p {{
"#
        )?;
        for (i, p) in h.parts.iter().enumerate() {
            if matches!(p.body, Body::Bits { inline: None, codegen: Some(_), .. }) {
                writeln!(o, "                    {i} => self.u{i} = true,")?;
            }
        }
        write!(
            o,
            r#"                    _ => {{}}
                }}
                Self::wake(&mut w, p);
            }}
        }}
        self.finish(host, now, &mut w);
    }}

    /// A turn at `now` with `units` of `lane`, of more than one part.
    #[inline(never)]
    fn several(&mut self, host: &mut Host, now: Time, lane: u32, units: u64) {{
        let mut w = Wake::default();
        self.apply(&mut w, now, lane, units);
        self.finish(host, now, &mut w);
    }}

    /// Makes the changes of `units` of `lane`.
    #[inline(never)]
    fn apply(&mut self, w: &mut Wake, now: Time, lane: u32, mut units: u64) {{
        while units != 0 {{
            match lane << 6 | units.trailing_zeros() {{
"#
        )?;
        for k in 0..self.fields.len() {
            if let Some(numbers) = self.numbers(k) {
                let mine = self.units(k);
                writeln!(o, "                {numbers} => {{")?;
                writeln!(
                    o,
                    "                    self.c{k}(w, units);\n                    units &= !{mine:#x};"
                )?;
                writeln!(o, "                }}")?;
            }
        }
        for (c, &i) in self.clocks.iter().enumerate() {
            let k = self.of[i][0];
            let lane = self.fields[k].lane.expect("a clock has no delay");
            writeln!(o, "                {} => {{", self.lanes.len() * WORD + c)?;
            self.write_edge(o, "                    ", c)?;
            writeln!(o, "                    w.z{lane} |= {:#x};", self.units(k))?;
            writeln!(o, "                    units &= !{:#x};", self.edge(c).1)?;
            writeln!(o, "                }}")?;
        }
        writeln!(o, "                _ => units = 0,\n            }}\n        }}\n    }}\n")?;
        // What comes from the host.
        writeln!(o, "    fn drive(&mut self, w: &mut Wake, (d, v, en): Drive) {{\n        match d {{")?;
        for (i, p) in h.parts.iter().enumerate().filter(|(i, p)| p.hosted() || self.odd(*i)) {
            let passes = p.body.passes();
            let drivers: BTreeSet<u32> = p.drivers.iter().copied().filter(|&d| d != NONE).collect();
            debug_assert!(!passes || self.of[i].is_empty(), "the host computes these");
            for d in drivers {
                for d in d..=d + passes as u32 {
                    writeln!(o, "            {d} => {{ {} }}", self.w.drive(d, "v", "en"))?;
                }
            }
        }
        writeln!(o, "            _ => {{}}\n        }}\n    }}\n")
    }

    /// Has clock `c` change its level, and its next edge come. What it then
    /// drives comes with no delay, and after everything else that comes now.
    fn write_edge(&self, o: &mut String, pad: &str, c: usize) -> std::fmt::Result {
        let (i, (lane, unit)) = (self.clocks[c], self.edge(c));
        let (p, k) = (self.part(i), self.of[i][0]);
        let Body::Clock { high, low, .. } = p.body else { unreachable!("{} is a clock", p.name) };
        if self.w.falls_unseen(p) {
            writeln!(o, "{pad}// Nothing sees it fall: from one rise to the next.")?;
            writeln!(o, "{pad}self.computed += 1 + self.to{k};\n{pad}self.to{k} = 1;")?;
            writeln!(o, "{pad}self.at{i} = now + {};", high + low)?;
            return writeln!(o, "{pad}self.push(self.at{i}, {lane}, {unit:#x});");
        }
        writeln!(o, "{pad}self.computed += 1;\n{pad}self.to{k} ^= 1;")?;
        let next = format!("now + if self.to{k} == 1 {{ {high} }} else {{ {low} }}");
        writeln!(o, "{pad}self.push({next}, {lane}, {unit:#x});")
    }

    /// `finish`: the end of a turn, from what it has woken.
    fn write_finish(&self, o: &mut String) -> std::fmt::Result {
        let h = self.w.h;
        writeln!(o, "    /// Computes the parts woken, and has what they are to drive come.")?;
        writeln!(o, "    #[inline(never)]")?;
        writeln!(o, "    fn finish(&mut self, host: &mut Host, now: Time, w: &mut Wake) {{")?;
        for word in 0..self.count('x') {
            writeln!(o, "        let mut x = w.x{word};\n        while x != 0 {{")?;
            writeln!(o, "            match x.trailing_zeros() {{")?;
            for (x, (n, _)) in self.shared.iter().enumerate().skip(word * WORD).take(WORD) {
                writeln!(o, "                {} => self.x{n}(w),", x % WORD)?;
            }
            writeln!(o, "                _ => {{}}\n            }}\n            x &= x - 1;\n        }}")?;
        }
        let clocked = self.at_once();
        let mut woken: Vec<String> = (0..self.count('g')).map(|word| format!("w.g{word}")).collect();
        woken.extend(clocked.iter().map(|lane| format!("w.z{lane}")));
        writeln!(o, "        // Often nothing: what a clocked part is to take in changes.")?;
        writeln!(o, "        if ({}) == 0 {{\n            return;\n        }}", or(&woken, 0))?;
        writeln!(o, "        let mut n = 0;")?;
        for lane in 0..self.lanes.len() {
            let start = if clocked.contains(&lane) { format!("w.z{lane}") } else { "0u64".into() };
            writeln!(o, "        let mut m{lane} = {start};")?;
        }
        let turns = &self.turns().bits;
        for word in 0..self.count('g') {
            writeln!(o, "        let mut g = w.g{word};\n        while g != 0 {{")?;
            writeln!(o, "            n += 1;\n            match g.trailing_zeros() {{")?;
            let here = |i: &usize| turns[*i] != NONE && turns[*i] as usize / WORD == word;
            for i in (0..h.parts.len()).filter(here) {
                writeln!(o, "                {} => {{ {} }}", turns[i] as usize % WORD, self.compute(i))?;
            }
            writeln!(o, "                _ => {{}}\n            }}\n            g &= g - 1;\n        }}")?;
        }
        writeln!(o, "        self.computed += n;")?;
        self.write_pushes(o, 0..self.lanes.len())?;
        writeln!(o, "    }}\n")
    }

    /// Has the changes gathered in the words `m` of `lanes` come, each after
    /// its lane's delay.
    fn write_pushes(&self, o: &mut String, lanes: impl Iterator<Item = usize>) -> std::fmt::Result {
        for lane in lanes {
            writeln!(o, "        if m{lane} != 0 {{")?;
            let at = match self.lanes[lane] {
                0 => "now".to_string(),
                delay => format!("now + {delay}"),
            };
            writeln!(o, "            self.push({at}, {lane}, m{lane});\n        }}")?;
        }
        Ok(())
    }

    /// The call that computes part `i`, and adds what is to change to the
    /// words of its lanes.
    fn compute(&self, i: usize) -> String {
        let p = self.part(i);
        let hosted = p.hosted() || self.odd(i);
        let mut arguments = Vec::new();
        if hosted || matches!(p.body, Body::Bits { inline: None, .. }) {
            arguments.push("host".to_string());
        }
        if self.is_clocked(p) {
            // A chip's code has its clocks at bits of its own.
            let rose = match &p.body {
                Body::Dip { inputs, .. } => {
                    let bit = |pin: u32| inputs.iter().find(|x| x.0 == pin as usize).expect("an input").1;
                    self.w.rose(i, &bit).0
                }
                _ => self.w.rose(i, &|pin| pin).0,
            };
            arguments.push(rose);
        }
        let call = format!("self.p{i}({})", arguments.join(", "));
        let lanes: Vec<usize> = self.of[i].iter().filter_map(|&k| self.fields[k].lane).collect();
        match lanes.as_slice() {
            [] => format!("{call};"),
            [lane] => format!("m{lane} |= {call};"),
            _ => {
                let names: Vec<String> = (0..lanes.len()).map(|k| format!("u{k}")).collect();
                let add: Vec<String> =
                    lanes.iter().zip(&names).map(|(l, u)| format!("m{l} |= {u};")).collect();
                format!("let ({}) = {call}; {}", names.join(", "), add.join(" "))
            }
        }
    }

    /// Whether part `p` is told of its clocks' rises.
    fn is_clocked(&self, p: &Part) -> bool {
        p.clocks != 0 || matches!(p.body, Body::Bits { inline: None, .. }) || p.hosted()
    }

    /// `p`: computes part `i`, and gives the units of its lanes that change.
    fn write_part(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let p = self.part(i);
        let name = comment(&p.name);
        if let Body::Bits { inline: None, codegen: Some(Codegen { path, bit_code }), .. } = &p.body {
            self.w.write_call(o, i, path, *bit_code)?;
        }
        let kind = match &p.body {
            Body::Constant(_) => return Ok(()),
            Body::Clock { .. } => return Ok(()),
            Body::Input(_) => "Input".to_string(),
            Body::Gate { op, .. } => format!("{op:?}"),
            Body::Not => "Not".into(),
            Body::Buffer => "Buffer".into(),
            Body::TriState => "TriState".into(),
            Body::Split(_) => "Split".into(),
            Body::Merge(_) => "Merge".into(),
            Body::Rom { .. } => "ROM".into(),
            Body::Ram { .. } => "RAM".into(),
            Body::Dip { code, .. } => code.chip.into(),
            Body::Bits { inline: Some(inline), .. } => format!("{inline:?}"),
            Body::Bits { codegen: Some(codegen), .. } => codegen.path.to_string(),
            Body::Bits { .. } | Body::Hosted { .. } => String::new(),
            Body::Tap(_) => "Tap".into(),
            Body::Contacts(_) => "Contacts".into(),
            Body::Taken => unreachable!("code is written before any part is taken"),
        };
        let hosted = p.hosted();
        let odd = self.odd(i);
        let mut arguments = String::new();
        if hosted || odd || matches!(p.body, Body::Bits { inline: None, .. }) {
            arguments += ", host: &mut Host";
        }
        if matches!(p.body, Body::Input(_)) {
            arguments += ", v: u64";
        } else if self.is_clocked(p) {
            arguments += ", rose: u64";
        }
        let gives = match self.of[i].len() {
            _ if hosted || odd => String::new(),
            1 => " -> u64".to_string(),
            n => format!(" -> ({})", vec!["u64"; n].join(", ")),
        };
        writeln!(o, "    /// {} {name}", kind)?;
        writeln!(o, "    fn p{i}(&mut self{arguments}){gives} {{")?;
        if hosted {
            self.w.write_noted(o, i)?;
            writeln!(
                o,
                "        let nets = Nets {{ values: &self.v, floating: &self.f, driver_value: &self.dv, driver_enable: &self.de }};"
            )?;
            writeln!(o, "        host.compute({i}, false, rose, nets, &mut self.drives);")?;
            if p.cares {
                writeln!(o, "        let care = host.cares();")?;
                self.w.write_care(o, i)?;
            }
            writeln!(o, "        host.send(&mut self.drives);")?;
            return writeln!(o, "    }}\n");
        }
        let outputs = self.write_values(o, i)?;
        for (at, &k) in self.of[i].iter().enumerate() {
            let (v, en) = self.field_values(k, &outputs);
            writeln!(o, "        let to{at} = {v};")?;
            if !self.fields[k].sure {
                writeln!(o, "        let to_en{at} = {en};")?;
            }
            if odd {
                self.write_send(o, k, at)?;
            } else {
                self.write_heading(o, k, at)?;
            }
        }
        match self.of[i].len() {
            _ if odd => {
                writeln!(
                    o,
                    "        if !self.drives.is_empty() {{\n            host.send(&mut self.drives);\n        }}"
                )?;
            }
            1 => writeln!(o, "        units0")?,
            n => {
                let names: Vec<String> = (0..n).map(|at| format!("units{at}")).collect();
                writeln!(o, "        ({})", names.join(", "))?;
            }
        }
        writeln!(o, "    }}\n")
    }

    /// Writes what works out what part `i` is to drive, and gives the code
    /// for that.
    fn write_values(&self, o: &mut String, i: usize) -> Result<Outputs, std::fmt::Error> {
        let (w, p) = (&self.w, self.part(i));
        let val = |pin: usize| w.value(p, pin);
        let all = |pin: usize| mask(p.widths[pin]);
        let one = |pin: usize, v: String| Outputs::Pins(vec![(pin, v, "!0".to_string())]);
        let on = |o: &mut String| match enable(p) {
            Some(pin) => writeln!(o, "        let on = {};", w.high_or_floating(p, pin)),
            None => Ok(()),
        };
        Ok(match &p.body {
            Body::Input(_) => one(0, "v".into()),
            Body::Gate { op, inputs } => {
                let sep = match op {
                    GateOp::And | GateOp::Nand => " & ",
                    GateOp::Or | GateOp::Nor => " | ",
                    GateOp::Xor | GateOp::Xnor => " ^ ",
                };
                let v = (0..*inputs).map(val).collect::<Vec<_>>().join(sep);
                if matches!(op, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
                    one(*inputs, format!("!({v}) & {:#x}", all(*inputs)))
                } else {
                    one(*inputs, v)
                }
            }
            Body::Not => one(1, format!("{} ^ {:#x}", val(0), all(1))),
            Body::Buffer => one(1, val(0)),
            Body::TriState => {
                writeln!(o, "        let en = if {} {{ {:#x} }} else {{ 0 }};", w.high(p, 1), all(2))?;
                Outputs::Pins(vec![(2, format!("{} & en", val(0)), "en".into())])
            }
            Body::Split(fields) => {
                writeln!(o, "        let v = {};", val(0))?;
                let mut lo = 0;
                let field = |(pin, &width): (usize, &u32)| {
                    lo += width;
                    let at = lo - width;
                    let v =
                        if at < 64 { format!("(v >> {at} & {:#x})", all(pin + 1)) } else { "0u64".into() };
                    (pin + 1, v, "!0".to_string())
                };
                Outputs::Pins(fields.iter().enumerate().map(field).collect())
            }
            Body::Merge(fields) => {
                let (mut lo, mut terms) = (0, Vec::new());
                for (k, &width) in fields.iter().enumerate() {
                    if lo < 64 {
                        terms.push(format!("({} << {lo})", val(k)));
                    }
                    lo += width;
                }
                one(fields.len(), format!("({}) & {:#x}", or(&terms, 0), all(fields.len())))
            }
            Body::Rom { mem } | Body::Ram { mem } => {
                on(o)?;
                let last = w.h.memory_lens[*mem as usize] - 1;
                writeln!(o, "        let address = {} as usize & {last:#x};", val(0))?;
                let ram = matches!(p.body, Body::Ram { .. });
                if ram {
                    writeln!(o, "        if rose != 0 && {} {{", w.high(p, 2))?;
                    writeln!(o, "            self.m{mem}[address] = {};\n        }}", val(1))?;
                }
                let pin = if ram { 5 } else { 2 };
                let all = all(pin);
                writeln!(o, "        let (v, en): (u64, u64) = if on {{")?;
                writeln!(o, "            (self.m{mem}[address] & {all:#x}, {all:#x})")?;
                writeln!(o, "        }} else {{\n            (0, 0)\n        }};")?;
                Outputs::Pins(vec![(pin, "v".into(), "en".into())])
            }
            Body::Dip { code, inputs, open_collector, ttl, .. } => {
                writeln!(o, "        let x = {};", w.chip_inputs(p, inputs, *ttl, false))?;
                let registers = if p.sequential { format!("&mut self.s{i}") } else { "&mut 0".into() };
                let rose = if self.is_clocked(p) { "rose" } else { "0" };
                if p.cares {
                    let at = bits::CODE.iter().position(|c| c.chip == code.chip).expect("the code is there");
                    writeln!(o, "        let mut care = 0;")?;
                    writeln!(
                        o,
                        "        let (v, en) = (bits::CODE[{at}].step)(x, {rose}, {registers}, &mut care);"
                    )?;
                    w.write_care(o, i)?;
                } else {
                    writeln!(o, "        let (v, en) = bits::{}(x, {rose}, {registers});", code.function)?;
                }
                if *open_collector != 0 {
                    writeln!(o, "        // Open-collector outputs let go when high.")?;
                    writeln!(o, "        let en = en & !(v & {open_collector:#x});")?;
                }
                let bits = self.bits(self.of[i][0]);
                writeln!(o, "        let en = en & {bits:#x};\n        let v = v & en;")?;
                Outputs::Word("v".into(), "en".into())
            }
            Body::Bits { inline: Some(inline), .. } => {
                on(o)?;
                if p.clocks != 0 {
                    writeln!(o, "        let rose = rose != 0;")?;
                }
                let k = self.of[i][0];
                let held = match inline {
                    Inline::Register { .. } => format!("self.to{k}"),
                    Inline::Counter { .. } => format!("(self.to{k} & {:#x})", all(0)),
                    // With both outputs as high, or as low, it holds 0.
                    Inline::FlipFlop { .. } | Inline::Latch { .. } => format!("(self.to{k} == 1)"),
                    Inline::Decoder => String::new(),
                    _ => {
                        let values = w.write_values(o, i, *inline)?;
                        return Ok(Outputs::Pins(
                            values.into_iter().map(|(pin, v)| (pin, v, "!0".to_string())).collect(),
                        ));
                    }
                };
                w.write_next(o, i, *inline, &held)?;
                // Below its outputs a flip-flop's code has what it holds.
                let outputs = matches!(inline, Inline::FlipFlop { .. } | Inline::Latch { .. });
                Outputs::Word(if outputs { "(v >> 1)" } else { "v" }.into(), "!0".into())
            }
            Body::Bits { inline: None, codegen: Some(_), .. } => {
                w.write_noted(o, i)?;
                let nothing = match self.of[i].len() {
                    _ if self.odd(i) => String::new(),
                    1 => " 0".to_string(),
                    n => format!(" ({})", vec!["0"; n].join(", ")),
                };
                writeln!(
                    o,
                    "        if self.e{i}(host, rose) == 0 {{\n            return{nothing};\n        }}"
                )?;
                let pins = self.of[i].iter().flat_map(|&k| &self.fields[k].pins).map(|&(pin, ..)| {
                    let of = |which: u32| format!("(self.o{i}[{pin}].{which} & {:#x})", all(pin));
                    (pin, format!("({} & {})", of(0), of(1)), of(1))
                });
                Outputs::Pins(pins.collect())
            }
            Body::Constant(_)
            | Body::Clock { .. }
            | Body::Bits { .. }
            | Body::Hosted { .. }
            | Body::Tap(_)
            | Body::Contacts(_) => {
                unreachable!("{} is not computed here", p.name)
            }
            Body::Taken => unreachable!("code is written before any part is taken"),
        })
    }

    /// The code for the value and enabled bits of field `k`'s word.
    fn field_values(&self, k: usize, outputs: &Outputs) -> (String, String) {
        let pins = match outputs {
            Outputs::Word(v, en) => return (v.clone(), en.clone()),
            Outputs::Pins(pins) => pins,
        };
        let join = |x: &dyn Fn(&(usize, String, String)) -> &str| {
            let terms = self.fields[k].pins.iter().map(|&(pin, at, _)| {
                let x = x(pins.iter().find(|p| p.0 == pin).expect("an output")).to_string();
                if at == 0 { x } else { format!("(({x}) << {at})") }
            });
            or(&terms.collect::<Vec<_>>(), 0)
        };
        (join(&|p| &p.1), join(&|p| &p.2))
    }

    /// Has field `k`, its part's `at`th, head for the word `to`: works out
    /// `units`, those that are to change after their delay, and takes back
    /// what is on its way to elsewhere.
    fn write_heading(&self, o: &mut String, k: usize, at: usize) -> std::fmt::Result {
        let f = &self.fields[k];
        let lane = f.lane.expect("its units are in one");
        let (v, en, units) = (format!("to{at}"), format!("to_en{at}"), format!("units{at}"));
        let differ = |v: &str, en: &str, from: &str| {
            if f.sure {
                format!("{v} ^ self.{from}{k}")
            } else {
                format!("({v} ^ self.{from}{k}) | ({en} ^ self.{from}_en{k})")
            }
        };
        writeln!(o, "        let mut {units} = 0;")?;
        writeln!(o, "        let new = {};\n        if new != 0 {{", differ(&v, &en, "to"))?;
        writeln!(o, "            let new = {};", self.units_of(k, "new"))?;
        let on_way = differ(&format!("self.to{k}"), &format!("self.to_en{k}"), "is");
        writeln!(o, "            let late = {on_way};")?;
        writeln!(o, "            let late = new & ({});", self.units_of(k, "late"))?;
        writeln!(o, "            self.to{k} = {v};")?;
        if !f.sure {
            writeln!(o, "            self.to_en{k} = {en};")?;
        }
        writeln!(
            o,
            "            if late != 0 {{\n                self.take_back({lane}, late);\n            }}"
        )?;
        if f.sure && self.single(k) {
            // Of two levels, the other is the one it is at.
            writeln!(o, "            {units} = new & !late;")?;
        } else {
            writeln!(o, "            let from = {};", differ(&v, &en, "is"))?;
            writeln!(o, "            {units} = new & ({});", self.units_of(k, "from"))?;
        }
        writeln!(o, "        }}")
    }

    /// Has field `k`, its part's `at`th, head for the word `to`, for the host
    /// to keep the changes.
    fn write_send(&self, o: &mut String, k: usize, at: usize) -> std::fmt::Result {
        let f = &self.fields[k];
        let (v, en) = (format!("to{at}"), format!("to_en{at}"));
        let mut differ = format!("{v} != self.to{k}");
        if !f.sure {
            write!(differ, " || {en} != self.to_en{k}")?;
        }
        writeln!(o, "        if {differ} {{\n            self.to{k} = {v};")?;
        if !f.sure {
            writeln!(o, "            self.to_en{k} = {en};")?;
        }
        for (d, _, places) in self.drivers(k) {
            let v = self.driven(k, &v, &places);
            let en = if f.sure { "!0".to_string() } else { self.driven(k, &en, &places) };
            let bits = self.w.h.driver_mask[d as usize];
            writeln!(o, "            self.drives.push(({d}, {v}, {en} & {bits:#x}));")?;
        }
        writeln!(o, "        }}")
    }

    /// `c`: makes the changes of field `k`; and `a`: a turn of them alone.
    fn write_field(&self, o: &mut String, k: usize) -> std::fmt::Result {
        let f = &self.fields[k];
        let p = self.part(f.part);
        let name = comment(&p.name);
        let Some(lane) = f.lane else { return Ok(()) };
        let drivers = self.drivers(k);
        writeln!(o, "    /// The changes of {name} that come: `units` of its lane\n    #[inline(always)]")?;
        writeln!(o, "    fn c{k}(&mut self, w: &mut Wake, units: u64) {{")?;
        if f.pins.len() == 1 {
            writeln!(o, "        self.is{k} = self.to{k};")?;
            if !f.sure {
                writeln!(o, "        self.is_en{k} = self.to_en{k};")?;
            }
        } else {
            writeln!(o, "        let come = {};", self.bits_of(k, "units"))?;
            writeln!(o, "        let new = (self.to{k} ^ self.is{k}) & come;\n        self.is{k} ^= new;")?;
            if !f.sure {
                writeln!(o, "        let new_en = (self.to_en{k} ^ self.is_en{k}) & come;")?;
                writeln!(o, "        self.is_en{k} ^= new_en;\n        let new = new | new_en;")?;
            }
        }
        if matches!(p.body, Body::Clock { .. }) && self.w.falls_unseen(p) {
            writeln!(o, "        self.v[{}] = 0;", p.nets[0])?;
        }
        for (d, bits, places) in &drivers {
            let v = self.driven(k, &format!("self.is{k}"), places);
            let en =
                if f.sure { "!0".to_string() } else { self.driven(k, &format!("self.is_en{k}"), places) };
            let drive = self.w.drive(*d, &v, &en);
            if drivers.len() == 1 {
                writeln!(o, "        {drive}")?;
            } else {
                writeln!(o, "        if new & {bits:#x} != 0 {{ {drive} }}")?;
            }
        }
        writeln!(o, "    }}\n")?;
        writeln!(o, "    /// {name} changes, and nothing else does.\n    #[inline(never)]")?;
        writeln!(o, "    fn a{k}(&mut self, host: &mut Host, now: Time, units: u64) {{")?;
        let mine = self.units(k);
        let theirs = (0..self.fields.len())
            .filter(|&other| other != k && self.fields[other].lane == Some(lane))
            .fold(0, |m, other| m | self.units(other));
        if theirs != 0 {
            writeln!(o, "        if units & {theirs:#x} != 0 {{")?;
            writeln!(o, "            return self.several(host, now, {lane}, units);\n        }}")?;
        }
        debug_assert_eq!(mine & theirs, 0, "a unit is of one field");
        writeln!(o, "        let mut wake = Wake::default();\n        let w = &mut wake;")?;
        writeln!(o, "        self.c{k}(w, units);")?;
        self.write_rest(o, &drivers.iter().map(|d| d.0).collect::<Vec<_>>())?;
        writeln!(o, "    }}\n")
    }

    /// `t`: a turn of clock `c`'s edge alone, and then that of its change.
    fn write_clock(&self, o: &mut String, c: usize) -> std::fmt::Result {
        let i = self.clocks[c];
        let (p, k) = (self.part(i), self.of[i][0]);
        writeln!(o, "    /// Clock {} rises or falls, and nothing else changes.", comment(&p.name))?;
        writeln!(o, "    #[inline(never)]\n    fn t{c}(&mut self, host: &mut Host, now: Time, _: u64) {{")?;
        self.write_edge(o, "        ", c)?;
        writeln!(o, "        let mut wake = Wake::default();\n        let w = &mut wake;")?;
        writeln!(o, "        self.c{k}(w, {:#x});", self.units(k))?;
        self.write_rest(o, &[p.drivers[0]])?;
        writeln!(o, "    }}\n")
    }

    /// The parts that a change of what driver `d` drives can wake.
    fn readers(&self, d: u32) -> BTreeSet<usize> {
        let h = self.w.h;
        let (n, bits) = (h.driver_net[d as usize] as usize, h.driver_mask[d as usize]);
        let (s, e) = h.reader_ranges[n];
        let read = h.net_readers[s as usize..e as usize].iter().filter(|r| r.bits & bits != 0);
        let mut parts: BTreeSet<usize> = read.map(|r| h.part_of(r.code) as usize).collect();
        let (s, e) = h.watcher_ranges[n];
        let watch = h.watchers[s as usize..e as usize].iter().filter(|&&(_, own)| d != own && d != own + 1);
        parts.extend(watch.map(|&(code, _)| h.part_of(code) as usize));
        parts
    }

    /// The rest of a turn in which `drivers` have changed, and nothing else.
    fn write_rest(&self, o: &mut String, drivers: &[u32]) -> std::fmt::Result {
        let readers: BTreeSet<usize> = drivers.iter().flat_map(|&d| self.readers(d)).collect();
        if readers.len() > READERS {
            return writeln!(o, "        self.finish(host, now, w);");
        }
        let nets: BTreeSet<usize> =
            drivers.iter().map(|&d| self.w.h.driver_net[d as usize] as usize).collect();
        for (x, (n, _)) in self.shared.iter().enumerate().filter(|(_, (n, _))| nets.contains(n)) {
            let (word, bit) = bit('x', x as u32);
            writeln!(o, "        if {word} & {bit:#x} != 0 {{\n            self.x{n}(w);\n        }}")?;
        }
        let lanes: BTreeSet<usize> =
            readers.iter().flat_map(|&i| &self.of[i]).filter_map(|&k| self.fields[k].lane).collect();
        for lane in &lanes {
            writeln!(o, "        let mut m{lane} = 0u64;")?;
        }
        if !readers.is_empty() {
            writeln!(o, "        let mut n = 0;")?;
        }
        let turns = &self.turns().bits;
        for &i in &readers {
            let (word, bit) = bit('g', turns[i]);
            writeln!(o, "        if {word} & {bit:#x} != 0 {{\n            n += 1;")?;
            writeln!(o, "            {}\n        }}", self.compute(i))?;
        }
        if !readers.is_empty() {
            writeln!(o, "        self.computed += n;")?;
        }
        self.write_pushes(o, lanes.into_iter())
    }

    /// Driver `d`. One of several that drive the same bits of a net only
    /// leaves word that the net is to be worked out, once all have changed.
    fn write_driver(&self, o: &mut String, d: usize) -> std::fmt::Result {
        let (w, h) = (&self.w, self.w.h);
        let n = h.driver_net[d] as usize;
        let shares = |&e: &u32| w.constant[e as usize].is_none();
        if w.constant[d].is_some() || !w.others[d].iter().any(shares) {
            return w.write_driver(o, d);
        }
        let sure = h.driver_sure[d];
        writeln!(o, "    #[inline(always)]")?;
        writeln!(
            o,
            "    fn d{d}(&mut self, w: &mut Wake, v: u64{}) {{",
            if sure { "" } else { ", en: u64" }
        )?;
        if sure {
            writeln!(o, "        self.dv[{d}] = v;")?;
        } else {
            writeln!(o, "        let en = en & {:#x};", h.driver_mask[d])?;
            writeln!(o, "        self.dv[{d}] = v & en;\n        self.de[{d}] = en;")?;
        }
        let (s, e) = h.watcher_ranges[n];
        for &(code, own) in &h.watchers[s as usize..e as usize] {
            if d as u32 != own && d as u32 != own + 1 {
                let (word, bit) = w.wakes(code);
                writeln!(o, "        {word} |= {bit:#x};")?;
            }
        }
        let x = self.shared.iter().position(|&(net, _)| net == n).expect("a net that is shared");
        let (word, bit) = bit('x', x as u32);
        writeln!(o, "        {word} |= {bit:#x};\n    }}\n")
    }

    /// `x`: works out the bits that several parts drive of a net.
    fn write_shared(&self, o: &mut String, x: usize) -> std::fmt::Result {
        let (w, h) = (&self.w, self.w.h);
        let (n, bits) = self.shared[x];
        let (s, e) = h.driver_ranges[n];
        let of = h.net_drivers[s as usize..e as usize].iter().copied();
        let drivers: Vec<u32> = of.filter(|&d| h.driver_mask[d as usize] & bits != 0).collect();
        writeln!(
            o,
            "    /// {}, which several parts drive\n    #[inline(always)]",
            comment(&h.word_names[n])
        )?;
        writeln!(o, "    fn x{n}(&mut self, w: &mut Wake) {{")?;
        let (new, en) = w.resolution(bits, None, &drivers);
        writeln!(o, "        let new = {new};")?;
        w.write_change(o, n, bits, &en)
    }
}
