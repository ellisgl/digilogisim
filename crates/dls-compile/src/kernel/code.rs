//! A kernel written out as Rust for one circuit: its state in fields, and
//! one loop with each part's code, each driver's and each net's in place,
//! every net, driver and reader a constant.
//!
//! What is waiting to be done is bits of a few words (`Wake`), which the
//! loop keeps in registers: a combinational part to compute (`g`, by rank),
//! a sequential part to compute (`q`) or with something new to drive once
//! the gates are quiet (`h`), a clock that has risen since its part was
//! last computed (`r`), an edge that does nothing to its part, which is to
//! be told of it when it is next computed (`i`), and a combinational part
//! whose drives wait for the end of the step (`c`).
//!
//! It does what [`Interpreted`] does, step for step, so both reach the same
//! values; the tests hold them side by side.
//!
//! The functions it writes, by what they are for:
//!
//! - `p1`, `s1`: compute combinational or sequential part 1;
//! - `k1`, `c1`: make the drives of a combinational part that waited for
//!   the end of the step, or of a sequential part;
//! - `e1`: run a part's own two-state code;
//! - `x1`: run a DIP chip's code on the word of its inputs;
//! - `d1`: set driver 1; `n1`: set net 1, and wake what reads it;
//! - `run`: the loop. The steps that come up most in a first run
//!   ([`Profile`]) are written out in it as they are, each with what
//!   usually follows it behind it;
//! - in a large circuit, where that would be too much code for one
//!   function: `step1`, `commit1`: one of those steps, or of the sets of
//!   drives; `all_g1`: the parts waiting in word 1 of `g`.

use std::collections::BTreeMap;
use std::fmt::Write;

use super::profile::{Event, Profile};
use super::*;

mod delays;

/// How many parts a word of `Wake` has bits for.
const WORD: usize = 64;

/// How many of the usual sets of parts are written out, and how many parts
/// between them, unless the circuit has more than half as many.
const USUAL_STEPS: usize = 32;
const USUAL_COMMITS: usize = 16;
const USUAL_PARTS: usize = 512;
/// The same for the other sets, a word of `Wake` at a time.
const USUAL_VALUES: usize = 8;
/// How many of the sets that usually follow a usual one are written out
/// behind it.
const FOLLOWING: usize = 4;

/// With more words in `Wake` than this, there are too many to keep in
/// registers, and too much code for one function: the code for each word is
/// then one of its own.
const LARGE: usize = 12;

/// The pins of a part that share a driver: (driver, pins).
type Output = (u32, Vec<usize>);

/// The code for what pins together drive, from that for each of them.
type Join<'a> = dyn Fn(&[usize], &dyn Fn(usize) -> String) -> String + 'a;

/// Bit `i` of the words `name`: the word's field, and the bit in it.
fn bit(name: char, i: u32) -> (String, u64) {
    (format!("w.{name}{}", i / 64), 1 << (i % 64))
}

/// A name as one line of a comment.
fn comment(name: &str) -> String {
    name.replace(['\n', '\r'], " ")
}

/// `terms` and the bits `fixed` or-ed together.
fn or(terms: &[String], fixed: u64) -> String {
    let mut all = terms.to_vec();
    if fixed != 0 || all.is_empty() {
        all.push(format!("{fixed:#x}"));
    }
    all.join(" | ")
}

/// Bits of `x`, which has none but those of `all`, moved: each of `moves` is
/// (from, to). Bits that move as far move together.
fn moved(x: &str, all: u64, moves: &[(u32, u32)]) -> String {
    let mut by_shift: Vec<(i64, u64)> = Vec::new();
    for &(from, to) in moves {
        let shift = to as i64 - from as i64;
        match by_shift.iter_mut().find(|(s, _)| *s == shift) {
            Some((_, bits)) => *bits |= 1 << from,
            None => by_shift.push((shift, 1 << from)),
        }
    }
    let terms: Vec<String> = by_shift
        .into_iter()
        .map(|(shift, bits)| match shift {
            0 if all & !bits == 0 => x.to_string(),
            0 => format!("({x} & {bits:#x})"),
            s if s > 0 && all & !bits == 0 => format!("({x} << {s})"),
            s if s > 0 => format!("(({x} & {bits:#x}) << {s})"),
            // Shifted first, the bits' mask is a smaller number.
            s if (all & !bits) >> -s == 0 => format!("({x} >> {})", -s),
            s => format!("(({x} >> {}) & {:#x})", -s, bits >> -s),
        })
        .collect();
    or(&terms, 0)
}

/// The pin that enables part `p`, for the kinds whose code
/// [`Writer::open_enabled`] opens. Floating, it reads high.
fn enable(p: &Part) -> Option<usize> {
    match p.body {
        Body::Rom { .. } | Body::Bits { inline: Some(Inline::Decoder), .. } => Some(1),
        Body::Ram { .. } => Some(4),
        _ => None,
    }
}

impl Host {
    /// The hash of the code generated for this circuit with `timing`, but
    /// for what is written out in it because it is done often.
    pub(super) fn fingerprint(&self, timing: Timing) -> u64 {
        super::emit::hash(&match timing {
            Timing::Steps => self.code_text(None),
            Timing::Delays => self.delays_text(),
        })
    }

    /// The generated code for [`Timing::Steps`], but for its fingerprint,
    /// with what `profile` says is done often written out.
    pub(super) fn code_text(&self, profile: Option<&Profile>) -> String {
        let mut o = String::new();
        Writer::new(self, profile).write(&mut o).expect("writing to a string");
        o
    }
}

/// What the code is written from: the circuit, and what is worked out
/// about it first.
struct Writer<'a> {
    h: &'a Host,
    /// The bits of each net that can float.
    floats: Vec<u64>,
    /// The value each net starts with, from what never changes; and
    /// whether it never does.
    initial: Vec<u64>,
    fixed: Vec<bool>,
    /// The value of each driver that never changes.
    constant: Vec<Option<u64>>,
    /// The other drivers of the bits each driver drives.
    others: Vec<Vec<u32>>,
    /// True for a driver whose value is kept, for others of its bits to be
    /// resolved from.
    kept: Vec<bool>,
    /// The sequential parts, by their bit of `q` and `h`, and each part's.
    sequential: Vec<u32>,
    place: Vec<u32>,
    /// The bit of `r` of each part's clock: (part, pin).
    rises: HashMap<(u32, u32), u32>,
    /// The bit of `i` of each part's other clocks with an edge that changes
    /// nothing.
    idles: HashMap<(u32, u32), u32>,
    /// The combinational parts whose drives wait for the end of the step,
    /// by their bit of `c`.
    late: Vec<u32>,
    profile: Option<&'a Profile>,
    /// True for a circuit with more than `LARGE` words.
    large: bool,
    /// The values words of `q`, `g` and `h` often have, in a large circuit.
    usual_values: HashMap<String, Vec<u64>>,
    /// For [`Timing::Delays`].
    turns: Option<Turns>,
}

/// How parts are woken with [`Timing::Delays`], which computes all that it
/// has woken in one go.
struct Turns {
    /// Each part's bit of `g`, whether it is combinational or not.
    bits: Vec<u32>,
    /// The words `h` of the state. Each has bits of a word of `g`, those of
    /// the parts for which some bits of a net now matter: (net, its bits, the
    /// word of `g`).
    heard: Vec<(usize, u64, usize)>,
    /// What each part has to say there: (word, bit, those of its inputs that
    /// read the bits, one of which must matter; see [`Reader::care`]).
    hears: Vec<Vec<(usize, u64, u64)>>,
}

impl Turns {
    /// With each part computed at its bit of `g`.
    fn new(h: &Host, bits: Vec<u32>) -> Turns {
        let mut heard = Vec::new();
        let mut hears: Vec<Vec<(usize, u64, u64)>> = vec![Vec::new(); bits.len()];
        for (n, &(s, e)) in h.reader_ranges.iter().enumerate() {
            for reader in h.net_readers[s as usize..e as usize].iter().filter(|r| r.care != ALWAYS) {
                let part = h.part_of(reader.code) as usize;
                let (word, bit) = (bits[part] as usize / WORD, 1 << (bits[part] as usize % WORD));
                let key = (n, reader.bits, word);
                let at = heard.iter().position(|&of| of == key).unwrap_or_else(|| {
                    heard.push(key);
                    heard.len() - 1
                });
                // Two of its pins can be on the same wire.
                match hears[part].iter_mut().find(|own| own.0 == at) {
                    Some(own) => own.2 |= reader.care,
                    None => hears[part].push((at, bit, reader.care)),
                }
            }
        }
        Turns { bits, heard, hears }
    }

    /// The word that says for which parts of a word of `g` the bits `bits` of
    /// net `n` matter, if they do not for all that read them.
    fn heard(&self, n: usize, bits: u64, word: usize) -> Option<String> {
        self.heard.iter().position(|&of| of == (n, bits, word)).map(|at| format!("self.h{at}"))
    }
}

/// The parts that wait in words of one kind, by their bit.
struct Waiting {
    /// What the words are called.
    name: char,
    /// Whether they are gone through from the last to the first.
    last_first: bool,
    /// Whether this computes them, and so is to be counted.
    computes: bool,
    /// The code for each, if it needs any.
    code: Vec<String>,
}

impl<'a> Writer<'a> {
    fn new(h: &'a Host, profile: Option<&'a Profile>) -> Writer<'a> {
        let nets = h.masks.len();
        let drivers = h.driver_net.len();
        let on_net = |n: usize| {
            let (s, e) = h.driver_ranges[n];
            &h.net_drivers[s as usize..e as usize]
        };
        let mut constant = vec![None; drivers];
        for p in &h.parts {
            if let Body::Constant(v) = p.body {
                let d = p.drivers[0] as usize;
                constant[d] = Some(to_word::<true>(v & mask(p.widths[0]), p.shifts[0], &h.slots));
            }
        }
        let floats: Vec<u64> = (0..nets)
            .map(|n| {
                let sure = on_net(n).iter().filter(|&&d| h.driver_sure[d as usize]);
                h.masks[n] & !sure.fold(0, |m, &d| m | h.driver_mask[d as usize])
            })
            .collect();
        let fixed = (0..nets).map(|n| on_net(n).iter().all(|&d| constant[d as usize].is_some())).collect();
        let initial = (0..nets)
            .map(|n| {
                let (mut strong, mut strong_en, mut weak) = (0, 0, 0);
                for d in on_net(n).iter().map(|&d| d as usize) {
                    if constant[d].is_none() && !h.driver_early[d] {
                        continue;
                    }
                    let v = constant[d].unwrap_or(0);
                    if h.driver_weak[d] {
                        weak |= v;
                    } else {
                        strong |= v;
                        strong_en |= h.driver_mask[d];
                    }
                }
                strong | weak & !strong_en
            })
            .collect();
        let others: Vec<Vec<u32>> = (0..drivers)
            .map(|d| {
                let of = |e: u32| h.driver_mask[e as usize];
                on_net(h.driver_net[d] as usize)
                    .iter()
                    .copied()
                    .filter(|&e| e != d as u32 && of(e) & of(d as u32) != 0)
                    .collect()
            })
            .collect();
        let watched = |d: usize| {
            let (s, e) = h.watcher_ranges[h.driver_net[d] as usize];
            s != e
        };
        let kept = (0..drivers)
            .map(|d| {
                watched(d)
                    || constant[d].is_none() && others[d].iter().any(|&e| constant[e as usize].is_none())
            })
            .collect();
        let mut place = vec![NONE; h.parts.len()];
        let mut sequential = Vec::new();
        let mut rises = HashMap::new();
        let mut idles = HashMap::new();
        for (i, p) in h.parts.iter().enumerate() {
            let computed = !matches!(p.body, Body::Constant(_) | Body::Input(_) | Body::Clock { .. });
            if p.sequential && computed {
                place[i] = sequential.len() as u32;
                sequential.push(i as u32);
            }
            for pin in (0..64).filter(|pin| p.clocks >> pin & 1 == 1) {
                rises.insert((i as u32, pin), rises.len() as u32);
            }
            for pin in (0..64).filter(|pin| (p.idle.falls | p.idle.rises) >> pin & 1 == 1) {
                idles.insert((i as u32, pin), idles.len() as u32);
            }
        }
        let late: Vec<u32> = h.order.iter().filter(|&&e| e & HELD != 0).map(|e| e & !HELD).collect();
        for (i, &p) in late.iter().enumerate() {
            place[p as usize] = i as u32;
        }
        let mut writer = Writer {
            h,
            floats,
            initial,
            fixed,
            constant,
            others,
            kept,
            sequential,
            place,
            rises,
            idles,
            late,
            profile,
            large: false,
            usual_values: HashMap::new(),
            turns: None,
        };
        writer.large = writer.words().iter().map(|w| w.1).sum::<usize>() > LARGE;
        writer.usual_values = writer.usual_values();
        writer
    }

    /// The words `Wake` needs of each kind.
    fn words(&self) -> [(char, usize); 6] {
        let words = |n: usize| n.div_ceil(WORD);
        // One more of `h` and of `c` for the drives of parts the host
        // computes.
        [
            ('g', words(self.h.order.len())),
            ('q', words(self.sequential.len())),
            ('h', words(self.sequential.len() + 1)),
            ('r', words(self.rises.len())),
            ('i', words(self.idles.len())),
            ('c', words(self.late.len() + 1)),
        ]
    }

    /// The bits of `h` and of `c` for the drives of parts the host computes.
    fn hosts_bit(&self, name: char) -> (String, u64) {
        bit(name, if name == 'h' { self.sequential.len() } else { self.late.len() } as u32)
    }

    /// The host's list that takes the drives of part `p`, which it computes:
    /// those made at once, those that wait for the end of the step, and those
    /// that wait until the gates are quiet.
    fn list(p: &Part) -> &'static str {
        match (p.sequential, p.held) {
            (true, _) => "later",
            (false, true) => "held",
            (false, false) => "pending",
        }
    }

    fn write(&self, o: &mut String) -> std::fmt::Result {
        let h = self.h;
        let mut fields = String::new();
        let mut inits = String::new();
        let mut field = |doc: &str, name: String, of: &str, init: &str| {
            writeln!(fields, "    /// {doc}\n    {name}: {of},").unwrap();
            writeln!(inits, "            {name}: {init},").unwrap();
        };
        let (mut parts_ref, mut parts_mut, mut memories) = (String::new(), String::new(), String::new());
        for (i, p) in h.parts.iter().enumerate() {
            let name = comment(&p.name);
            // What it keeps of an output, to drive it when it changes. One
            // whose drives are held makes them all at the start.
            let kept = |d: u32, at: u32| if p.held { 0 } else { self.pulled(d) >> at & 1 };
            match &p.body {
                Body::Dip { code, outputs, .. } => {
                    let chip = code.chip;
                    if p.sequential {
                        field(&format!("{chip} {name}: its registers"), format!("s{i}"), "u64", "0");
                    }
                    if p.sequential || outputs.len() > 1 {
                        let pins =
                            outputs.iter().flat_map(|(d, _, pins)| pins.iter().map(move |pin| (*d, pin)));
                        let v: u64 = pins.map(|(d, &(bit, at))| kept(d, at) << bit).sum();
                        field(
                            &format!("What {chip} {name} drives"),
                            format!("o{i}"),
                            "u64",
                            &format!("{v:#x}"),
                        );
                        if !self.sure(p) {
                            field("And which outputs it does.", format!("z{i}"), "u64", "0");
                        }
                    }
                    if p.sequential && outputs.len() > 1 {
                        field("The outputs it has new drives for.", format!("y{i}"), "u64", "0");
                    }
                }
                Body::Clock { phase, .. } => {
                    field(
                        &format!("Clock {name}: its next edge"),
                        format!("at{i}"),
                        "Time",
                        &phase.to_string(),
                    );
                    field("And its level.", format!("s{i}"), "u64", "0");
                }
                Body::Rom { mem } | Body::Ram { mem } => {
                    let len = h.memory_lens[*mem as usize];
                    let take = format!("host.take_memory({mem})");
                    field(&name, format!("m{mem}"), &format!("Box<[u64; {len}]>"), &take);
                    writeln!(memories, "            {mem} => &mut self.m{mem}[..],")?;
                    if matches!(p.body, Body::Ram { .. }) {
                        field("What it drives.", format!("s{i}"), "(u64, u64)", "(0, 0)");
                    }
                }
                Body::Bits { inline: Some(inline), .. } => match inline {
                    Inline::Register { .. }
                    | Inline::Counter { .. }
                    | Inline::FlipFlop { .. }
                    | Inline::Latch { .. } => {
                        field(&format!("{inline:?} {name}"), format!("s{i}"), "u64", "0");
                    }
                    Inline::Decoder => {
                        let outputs = p.drivers.iter().zip(&p.shifts).skip(2).enumerate();
                        let s: u64 = outputs.map(|(bit, (&d, &at))| kept(d, at) << bit).sum();
                        field(&format!("{inline:?} {name}"), format!("s{i}"), "u64", &format!("{s:#x}"));
                    }
                    _ => {}
                },
                Body::Bits { inline: None, codegen: Some(Codegen { path, .. }), .. } => {
                    let pins = p.nets.len();
                    field(&name, format!("b{i}"), path, &format!("host.take({i})"));
                    field(
                        "What it drives.",
                        format!("o{i}"),
                        &format!("[(u64, u64); {pins}]"),
                        &format!("[(0, 0); {pins}]"),
                    );
                    field("Whether it is to wake.", format!("u{i}"), "bool", "false");
                    if p.sequential || p.held {
                        field("The pins it has new drives for.", format!("y{i}"), "u64", "0");
                    }
                    writeln!(parts_ref, "            {i} => Some(&self.b{i}),")?;
                    writeln!(parts_mut, "            {i} => Some(&mut self.b{i}),")?;
                }
                _ => {}
            }
            if p.held && !matches!(p.body, Body::Bits { inline: None, .. }) && !p.hosted() {
                let groups = self.outputs(p).len();
                field(
                    &format!("What {name} drives at the end of the step."),
                    format!("l{i}"),
                    &format!("[(u64, u64); {groups}]"),
                    &format!("[(0, 0); {groups}]"),
                );
            }
        }
        let wake_fields: String = self
            .words()
            .iter()
            .flat_map(|&(c, n)| (0..n).map(move |i| format!("    {c}{i}: u64,\n")))
            .collect();
        write!(
            o,
            r#"// Generated by dls-compile: a circuit's state, and the loop that runs it.
// Do not edit; generate it again when the circuit changes.
#![allow(clippy::all, dead_code, non_snake_case, unreachable_code, unreachable_patterns, unused_imports, unused_mut, unused_parens, unused_variables)]

use dls_compile::kernel::{{Drive, Host, Nets, SETTLE_LIMIT}};
use dls_core::{{BitCode, BitIo, Component, PinBits, Time}};
use dls_parts::bits as parts;
use dls_parts::dip::bits;

const NETS: usize = {nets};
const DRIVERS: usize = {drivers};
/// The combinational parts by rank, and the sequential ones by bit, with
/// the first that the host computes for the bit of the host's drives.
const ORDER: [u32; {ranks}] = {order:?};
const SEQUENTIAL: [u32; {sequentials}] = {sequential:?};

/// What is waiting to be done.
#[derive(Clone, Copy, Default)]
struct Wake {{
{wake_fields}}}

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

struct State {{
    wake: Wake,
    /// Each net's value, and its bits that nothing drives.
    v: [u64; NETS],
    f: [u64; NETS],
    /// The value and enabled bits of each driver that shares a net.
    dv: [u64; DRIVERS],
    de: [u64; DRIVERS],
    /// Drives of the parts the host computes: made at once, at the end of
    /// the step, and once the gates are quiet.
    pending: Vec<Drive>,
    held: Vec<Drive>,
    later: Vec<Drive>,
{fields}}}

impl dls_compile::kernel::Code for Code {{
    const FINGERPRINT: Option<u64> = Some(FINGERPRINT);

    fn values(&self) -> &[u64] {{
        &self.state().v
    }}

    fn start(&mut self, host: &mut Host) -> Result<(), u32> {{
        let state = State::new(host);
        self.state.insert(Box::new(state)).start(host)
    }}

    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {{
        self.state_mut().run(host, until)
    }}

    fn wake(&mut self, _: &Host, p: u32) {{
        let state = self.state_mut();
        state.wake = State::woken(state.wake, p);
    }}

    fn set_input(&mut self, host: &mut Host, p: u32, value: u64) {{
        host.count(1);
        self.state_mut().set_input(p, value);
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
    fn new(host: &mut Host) -> State {{
        State {{
            wake: Wake::default(),
            v: [0; NETS],
            f: [0; NETS],
            dv: [0; DRIVERS],
            de: [0; DRIVERS],
            pending: Vec::new(),
            held: Vec::new(),
            later: Vec::new(),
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

"#,
            nets = h.masks.len(),
            drivers = h.driver_net.len(),
            ranks = h.order.len(),
            order = h.order.iter().map(|e| e & !HELD).collect::<Vec<_>>(),
            sequentials = self.sequential.len() + 1,
            sequential = {
                let host = self.sequential.iter().find(|&&p| h.parts[p as usize].hosted());
                self.sequential.iter().chain([host.unwrap_or(&NONE)]).collect::<Vec<_>>()
            },
        )?;
        self.write_woken(o)?;
        self.write_set_input(o)?;
        self.write_start(o)?;
        self.write_run(o)?;
        self.write_host_drives(o)?;
        for i in 0..h.parts.len() {
            self.write_part(o, i)?;
        }
        for d in 0..h.driver_net.len() {
            self.write_driver(o, d)?;
        }
        for n in 0..h.masks.len() {
            self.write_net(o, n)?;
        }
        writeln!(o, "}}")?;
        for i in 0..h.parts.len() {
            self.write_pins(o, i)?;
        }
        Ok(())
    }

    /// `woken`: what is waiting once a part is to be computed.
    fn write_woken(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    #[cold]\n    #[inline(never)]\n    fn woken(mut w: Wake, p: u32) -> Wake {{")?;
        writeln!(o, "        match p {{")?;
        for (i, p) in self.h.parts.iter().enumerate() {
            let to = if !p.sequential {
                bit('g', p.rank)
            } else if self.place[i] != NONE {
                bit('q', self.place[i])
            } else {
                continue;
            };
            writeln!(o, "            {i} => {} |= {:#x},", to.0, to.1)?;
        }
        writeln!(o, "            _ => {{}}\n        }}\n        w\n    }}\n")
    }

    fn write_set_input(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    fn set_input(&mut self, p: u32, value: u64) {{")?;
        writeln!(o, "        let mut wake = self.wake;\n        let w = &mut wake;")?;
        writeln!(o, "        match p {{")?;
        for (i, p) in self.h.parts.iter().enumerate() {
            if let Body::Input(_) = p.body {
                let v = self.at(p, 0, &format!("(value & {:#x})", mask(p.widths[0])));
                writeln!(o, "            {i} => {{ {} }}", self.drive(p.drivers[0], &v, "!0"))?;
            }
        }
        writeln!(o, "            _ => {{}}\n        }}\n        self.wake = wake;\n    }}\n")
    }

    /// What driver `d` stands for at the start, until it drives: the bits
    /// that something pulls up, if it is one that never lets go of them.
    fn pulled(&self, d: u32) -> u64 {
        if d == NONE || self.constant[d as usize].is_some() || !self.h.driver_sure[d as usize] {
            return 0;
        }
        self.initial[self.h.driver_net[d as usize] as usize] & self.h.driver_mask[d as usize]
    }

    /// `start`: what [`Interpreted`]'s does.
    fn write_start(&self, o: &mut String) -> std::fmt::Result {
        let h = self.h;
        writeln!(o, "    fn start(&mut self, host: &mut Host) -> Result<(), u32> {{")?;
        writeln!(o, "        // The nets as they are with nothing driven yet but what never")?;
        writeln!(o, "        // changes: they float until they are.")?;
        for n in 0..h.masks.len() {
            if self.initial[n] != 0 {
                writeln!(o, "        self.v[{n}] = {:#x};", self.initial[n])?;
            }
            let (s, e) = h.driver_ranges[n];
            let driven = h.net_drivers[s as usize..e as usize]
                .iter()
                .filter(|&&d| self.constant[d as usize].is_some() || h.driver_early[d as usize])
                .fold(0, |m, &d| m | h.driver_mask[d as usize]);
            if h.masks[n] & !driven != 0 {
                writeln!(o, "        self.f[{n}] = {:#x};", h.masks[n] & !driven)?;
            }
        }
        for d in (0..h.driver_net.len()).filter(|&d| self.kept[d]) {
            if h.driver_sure[d] && (self.constant[d].is_some() || h.driver_early[d]) {
                writeln!(o, "        self.de[{d}] = {:#x};", h.driver_mask[d])?;
            }
            let v = self.constant[d].unwrap_or_else(|| self.pulled(d as u32));
            if v != 0 {
                writeln!(o, "        self.dv[{d}] = {v:#x};")?;
            }
        }
        writeln!(o, "        let w = self.start_sequential(host, Wake::default());")?;
        writeln!(o, "        let mut w = self.start_gates(host, w);")?;
        writeln!(o, "        // No level a clock starts at is an edge.")?;
        for (name, words) in self.words() {
            for i in 0..words {
                let v = match name {
                    'g' => mask((h.order.len() - i * WORD).min(WORD) as u32),
                    'q' => mask((self.sequential.len() - i * WORD).min(WORD) as u32),
                    _ => 0,
                };
                writeln!(o, "        w.{name}{i} = {v:#x};")?;
            }
        }
        writeln!(o, "        host.count({});", h.parts.len())?;
        writeln!(o, "        self.wake = w;\n        self.run(host, None)\n    }}\n")?;
        // The parts that are not combinational, but for the constants.
        writeln!(o, "    #[cold]\n    #[inline(never)]")?;
        writeln!(o, "    fn start_sequential(&mut self, host: &mut Host, mut wake: Wake) -> Wake {{")?;
        writeln!(o, "        let w = &mut wake;")?;
        for (i, p) in h.parts.iter().enumerate().filter(|(_, p)| p.sequential) {
            match &p.body {
                Body::Constant(_) => {}
                Body::Clock { .. } => writeln!(o, "        {}", self.drive(p.drivers[0], "0", "!0"))?,
                Body::Input(v) => {
                    let v = self.at(p, 0, &format!("{:#x}", v & mask(p.widths[0])));
                    writeln!(o, "        {}", self.drive(p.drivers[0], &v, "!0"))?;
                }
                Body::Bits { inline: Some(inline), .. } => {
                    match inline {
                        Inline::Register { initial } => writeln!(o, "        self.s{i} = {initial:#x};")?,
                        Inline::Counter { initial } => {
                            let full = format!("{:#x}", mask(p.widths[0]));
                            writeln!(
                                o,
                                "        self.s{i} = {initial:#x} | (({} && {initial:#x} == {full}) as u64) << {};",
                                self.high_or_undriven(p, 5),
                                p.widths[0],
                            )?;
                        }
                        Inline::FlipFlop { initial, .. } => {
                            writeln!(o, "        self.s{i} = parts::flip_flop_bits({});", *initial == 1)?;
                        }
                        // As it computes it.
                        _ => writeln!(o, "        self.s{i}(w);")?,
                    }
                    writeln!(o, "        self.c{i}(w);")?;
                }
                Body::Bits { .. } if !p.hosted() => {
                    writeln!(o, "        self.i{i}(host);\n        self.c{i}(w);")?;
                }
                Body::Dip { inputs, ttl, .. } => {
                    let x = self.chip_inputs(p, inputs, *ttl, true);
                    writeln!(o, "        self.x{i}(w, {x}, 0);\n        self.c{i}(w);")?;
                }
                Body::Ram { .. } => {
                    writeln!(o, "        {}", self.rose(i, &|pin| pin).1)?;
                    writeln!(o, "        self.x{i}(w, {});", self.high_or_undriven(p, 4))?;
                    writeln!(o, "        self.c{i}(w);")?;
                }
                _ => {
                    writeln!(o, "        self.e{i}(host, true, 0);")?;
                    writeln!(o, "        *w = self.drive_later(*w);")?;
                }
            }
            self.write_driven(o, p)?;
        }
        writeln!(o, "        wake\n    }}\n")?;
        writeln!(o, "    #[cold]\n    #[inline(never)]")?;
        writeln!(o, "    fn start_gates(&mut self, host: &mut Host, mut wake: Wake) -> Wake {{")?;
        writeln!(o, "        let w = &mut wake;")?;
        for &entry in &h.order {
            let i = (entry & !HELD) as usize;
            let p = &h.parts[i];
            match &p.body {
                _ if p.hosted() => {
                    writeln!(o, "        self.e{i}(host, true, 0);")?;
                    writeln!(o, "        *w = self.drive_{}(*w);", Self::list(p))?;
                }
                Body::Bits { inline: None, .. } => {
                    let new = if p.held { "" } else { ", !0" };
                    writeln!(o, "        self.i{i}(host);\n        self.k{i}(w{new});")?;
                }
                body => {
                    if let Body::Dip { inputs, ttl, .. } = body {
                        writeln!(o, "        self.x{i}(w, {}, 0);", self.chip_inputs(p, inputs, *ttl, true))?;
                    } else if let Some(pin) = enable(p) {
                        writeln!(o, "        self.x{i}(w, {});", self.high_or_undriven(p, pin))?;
                    } else {
                        writeln!(o, "        self.p{i}(w);")?;
                    }
                    if p.held {
                        writeln!(o, "        self.k{i}(w);")?;
                    }
                }
            }
            self.write_driven(o, p)?;
        }
        writeln!(o, "        wake\n    }}\n")
    }

    /// At the start: the bits part `p` drives, if it never lets go of
    /// them, do not float any more.
    fn write_driven(&self, o: &mut String, p: &Part) -> std::fmt::Result {
        for (d, _) in self.outputs(p) {
            let (n, d) = (self.h.driver_net[d as usize], d as usize);
            if self.h.driver_sure[d] && self.constant[d].is_none() {
                writeln!(o, "        self.f[{n}] &= !{:#x};", self.h.driver_mask[d])?;
                if self.kept[d] && !self.h.driver_early[d] {
                    writeln!(o, "        self.de[{d}] = {:#x};", self.h.driver_mask[d])?;
                }
            }
        }
        Ok(())
    }

    /// The parts waiting in each kind of word: those to compute, and those
    /// whose drives have waited.
    fn waiting_parts(&self) -> [Waiting; 4] {
        let drives = |parts: &[u32], list: &str| -> Vec<String> {
            // The host's make theirs together, last.
            let own = |&p: &u32| {
                if self.h.parts[p as usize].hosted() { String::new() } else { self.commit(p) }
            };
            parts.iter().map(own).chain([self.host_drives(list)]).collect()
        };
        let sequential = self.sequential.iter().map(|&p| self.compute(p)).collect();
        let gates = self.h.order.iter().map(|e| self.compute(e & !HELD)).collect();
        [
            Waiting { name: 'q', last_first: false, computes: true, code: sequential },
            Waiting { name: 'g', last_first: true, computes: true, code: gates },
            Waiting { name: 'c', last_first: false, computes: false, code: drives(&self.late, "held") },
            Waiting {
                name: 'h',
                last_first: false,
                computes: false,
                code: drives(&self.sequential, "later"),
            },
        ]
    }

    /// How many words of `Wake` are called `name`.
    fn count(&self, name: char) -> usize {
        self.words().iter().find(|w| w.0 == name).map_or(0, |w| w.1)
    }

    /// The words of `Wake` called one of `names`.
    fn names(&self, names: &[char]) -> Vec<String> {
        let of = |&name: &char| (0..self.count(name)).map(move |i| format!("w.{name}{i}"));
        names.iter().flat_map(of).collect()
    }

    /// Takes the words called `name`, which the parts gone through next set
    /// again for the next step.
    fn write_take(&self, o: &mut String, pad: &str, name: char) -> std::fmt::Result {
        for i in 0..self.count(name) {
            writeln!(o, "{pad}let mut {name}{i} = std::mem::take(&mut w.{name}{i});")?;
        }
        Ok(())
    }

    /// Goes through the parts whose bits are set in the words taken: a word
    /// at a time, and in a large circuit, each in a function of its own.
    fn write_waiting(
        &self,
        o: &mut String,
        apart: &mut String,
        pad: &str,
        parts: &Waiting,
    ) -> std::fmt::Result {
        let &Waiting { name, last_first, computes, ref code } = parts;
        let mut words: Vec<usize> = (0..self.count(name)).collect();
        if last_first {
            words.reverse();
        }
        for i in words {
            if !self.large {
                self.write_word(o, pad, parts, i, &[])?;
                continue;
            }
            let (count, gives) = if computes { ("computed += ", " -> u64") } else { ("", "") };
            writeln!(o, "{pad}if {name}{i} != 0 {{")?;
            writeln!(o, "{pad}    {count}self.all_{name}{i}(&mut w, host, {name}{i});\n{pad}}}")?;
            writeln!(apart, "    #[inline(never)]\n    fn all_{name}{i}(")?;
            writeln!(apart, "        &mut self,\n        mut w: &mut Wake,\n        host: &mut Host,")?;
            writeln!(apart, "        mut {name}{i}: u64,\n    ){gives} {{")?;
            if computes {
                writeln!(apart, "        let mut computed = 0;")?;
            }
            let usual = self.usual_values.get(&format!("w.{name}{i}")).map_or(&[][..], |v| v);
            self.write_word(apart, "        ", parts, i, usual)?;
            writeln!(apart, "{}    }}\n", if computes { "        computed\n" } else { "" })?;
        }
        debug_assert!(code.len() <= self.count(name) * WORD);
        Ok(())
    }

    /// Goes through the parts of word `i`, which is one of `usual` often.
    fn write_word(
        &self,
        o: &mut String,
        pad: &str,
        parts: &Waiting,
        i: usize,
        usual: &[u64],
    ) -> std::fmt::Result {
        let &Waiting { name, last_first, computes, ref code } = parts;
        let code = &code[(i * WORD).min(code.len())..((i + 1) * WORD).min(code.len())];
        if !usual.is_empty() {
            writeln!(o, "{pad}match {name}{i} {{\n{pad}    0 => {{}}")?;
        }
        for value in usual {
            writeln!(o, "{pad}    {value:#x} => {{")?;
            if computes {
                writeln!(o, "{pad}        computed += {};", value.count_ones())?;
            }
            let mut set: Vec<&String> =
                code.iter().enumerate().filter(|(b, _)| value >> b & 1 == 1).map(|(_, code)| code).collect();
            if last_first {
                set.reverse();
            }
            for code in set.iter().filter(|code| !code.is_empty()) {
                writeln!(o, "{pad}        {code}")?;
            }
            writeln!(o, "{pad}    }}")?;
        }
        writeln!(o, "{pad}{}while {name}{i} != 0 {{", if usual.is_empty() { "" } else { "_ => " })?;
        if last_first {
            writeln!(o, "{pad}    let i = 63 - {name}{i}.leading_zeros();")?;
            writeln!(o, "{pad}    {name}{i} &= !(1 << i);")?;
        } else {
            writeln!(o, "{pad}    let i = {name}{i}.trailing_zeros();")?;
            writeln!(o, "{pad}    {name}{i} &= {name}{i} - 1;")?;
        }
        if computes {
            writeln!(o, "{pad}    computed += 1;")?;
        }
        writeln!(o, "{pad}    match i {{")?;
        for (bit, code) in code.iter().enumerate().filter(|(_, code)| !code.is_empty()) {
            writeln!(o, "{pad}        {bit} => {{ {code} }}")?;
        }
        writeln!(o, "{pad}        _ => {{}}\n{pad}    }}\n{pad}}}")?;
        if !usual.is_empty() {
            writeln!(o, "{pad}}}")?;
        }
        Ok(())
    }

    /// `run`: the loop.
    fn write_run(&self, o: &mut String) -> std::fmt::Result {
        // True if any word of `names` has a bit.
        let any = |names: &[char]| match self.names(names) {
            all if all.is_empty() => "false".to_string(),
            all => format!("({}) != 0", all.join(" | ")),
        };
        let [sequential, gates, late, commits] = self.waiting_parts();
        // The functions it calls in a large circuit.
        let mut apart = String::new();
        writeln!(
            o,
            r#"    #[inline(never)]
    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {{
        let mut w = self.wake;
        let mut computed = 0u64;
        let result = 'run: loop {{
            let mut rounds = 0;
            loop {{
                // Steps of one gate delay: every part woken computes from
                // the values of the step before.
                let mut steps = 0;
                while {} {{
                    steps += 1;
                    if steps > SETTLE_LIMIT {{
                        break 'run Err(Self::unsettled(&w));
                    }}"#,
            any(&['g', 'q']),
        )?;
        let pad = "                    ";
        self.write_usual_steps(o, &mut apart, pad)?;
        // Taken together: what is computed in this step wakes parts for
        // the next.
        self.write_take(o, pad, 'q')?;
        self.write_take(o, pad, 'g')?;
        writeln!(o, "{pad}// Sequential parts sample first, and drive once the gates are quiet.")?;
        self.write_waiting(o, &mut apart, pad, &sequential)?;
        writeln!(o, "{pad}// Then the gates, last rank first, so that each reads its inputs")?;
        writeln!(o, "{pad}// before the parts driving them change them.")?;
        self.write_waiting(o, &mut apart, pad, &gates)?;
        if !self.late.is_empty() {
            writeln!(o, "{pad}// Then the drives that waited for the end of the step.")?;
            writeln!(o, "{pad}if {} {{", any(&['c']))?;
            let pad = "                        ";
            self.write_take(o, pad, 'c')?;
            self.write_waiting(o, &mut apart, pad, &late)?;
            writeln!(o, "                    }}")?;
        }
        writeln!(o, "                }}")?;
        let pad = "                ";
        writeln!(o, "{pad}if !({}) {{\n{pad}    break;\n{pad}}}", any(&['h']))?;
        writeln!(o, "{pad}rounds += 1;\n{pad}if rounds > SETTLE_LIMIT {{")?;
        writeln!(o, "{pad}    break 'run Err(Self::unsettled(&w));\n{pad}}}")?;
        self.write_usual_commits(o, &mut apart, pad)?;
        self.write_take(o, pad, 'h')?;
        self.write_waiting(o, &mut apart, pad, &commits)?;
        writeln!(o, "            }}")?;
        self.write_time(o)?;
        writeln!(o, "        }};\n        self.wake = w;\n        host.count(computed);")?;
        writeln!(o, "        result\n    }}\n")?;
        o.push_str(&apart);
        self.write_unsettled(o)
    }

    /// In the loop, once the circuit is quiet: moves on to when a clock's
    /// edge or a timer is due, and does it.
    fn write_time(&self, o: &mut String) -> std::fmt::Result {
        let h = self.h;
        let clocks: Vec<(usize, Time, Time, &Part)> = h
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p.body {
                Body::Clock { high, low, .. } => Some((i, high, low, p)),
                _ => None,
            })
            .collect();
        writeln!(o, "            let Some(until) = until else {{ break Ok(()) }};")?;
        writeln!(o, "            let mut at = host.next_timer();")?;
        for (i, ..) in &clocks {
            writeln!(o, "            at = at.min(self.at{i});")?;
        }
        writeln!(o, "            if at > until {{\n                host.set_now(until);")?;
        for (i, _, low, p) in clocks.iter().filter(|c| self.falls_unseen(c.3)) {
            writeln!(o, "                if self.s{i} == 1 && self.at{i} - {low} <= until {{")?;
            writeln!(o, "                    // Its fall, passed over until now.")?;
            writeln!(o, "                    self.s{i} = 0;")?;
            writeln!(o, "                    self.v[{}] = 0;", p.nets[0])?;
            writeln!(o, "                    computed += 1;\n                }}")?;
        }
        writeln!(o, "                break Ok(());\n            }}\n            host.set_now(at);")?;
        for (i, high, low, p) in &clocks {
            writeln!(o, "            if self.at{i} == at {{")?;
            if self.falls_unseen(p) {
                let n = p.nets[0];
                writeln!(o, "                // Nothing sees it fall: from one rise to the next.")?;
                writeln!(o, "                computed += 1 + self.s{i};\n                self.s{i} = 1;")?;
                writeln!(o, "                self.at{i} = at + {};", high + low)?;
                writeln!(o, "                self.v[{n}] = 0;\n                self.n{n}(&mut w, 1);")?;
            } else {
                let drive = self.drive(p.drivers[0], &self.at(p, 0, &format!("self.s{i}")), "!0");
                writeln!(o, "                self.s{i} ^= 1;")?;
                write!(o, "                self.at{i} = at + ")?;
                writeln!(o, "if self.s{i} == 1 {{ {high} }} else {{ {low} }};")?;
                writeln!(o, "                computed += 1;")?;
                writeln!(o, "                let w = &mut w;\n                {drive}")?;
            }
            writeln!(o, "            }}")?;
        }
        writeln!(o, "            while host.next_timer() == at {{")?;
        writeln!(
            o,
            "                let Some(p) = host.due() else {{ break }};\n                match p {{"
        )?;
        for (i, p) in h.parts.iter().enumerate() {
            if matches!(p.body, Body::Bits { inline: None, codegen: Some(_), .. }) {
                writeln!(o, "                    {i} => self.u{i} = true,")?;
            }
        }
        writeln!(o, "                    _ => {{}}\n                }}")?;
        writeln!(o, "                w = Self::woken(w, p);\n            }}")
    }

    /// `unsettled`: the part to name when the circuit does not settle, the
    /// first of those waiting.
    fn write_unsettled(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    #[cold]\n    fn unsettled(w: &Wake) -> u32 {{")?;
        for (name, list) in [('g', "ORDER"), ('q', "SEQUENTIAL"), ('h', "SEQUENTIAL")] {
            for i in 0..self.count(name) {
                let bit = format!("{} + w.{name}{i}.trailing_zeros() as usize", i * WORD);
                writeln!(o, "        if w.{name}{i} != 0 {{\n            return {list}[{bit}];\n        }}")?;
            }
        }
        writeln!(o, "        u32::MAX\n    }}\n")
    }

    /// True if nothing can tell when clock `clock` falls: it alone drives
    /// its net, and every pin on it is a clock that acts on its rising edge
    /// only.
    fn falls_unseen(&self, clock: &Part) -> bool {
        let (h, n) = (self.h, clock.nets[0]);
        let of = |ranges: &[(u32, u32)]| ranges[n as usize].1 - ranges[n as usize].0;
        let rises_only = |p: &Part| (0..p.nets.len()).all(|pin| p.nets[pin] != n || p.clocks >> pin & 1 == 1);
        h.masks[n as usize] == 1
            && of(&h.driver_ranges) == 1
            && of(&h.watcher_ranges) == 0
            && h.parts.iter().all(|p| std::ptr::eq(p, clock) || rises_only(p))
    }

    /// The call that computes part `p`.
    fn compute(&self, p: u32) -> String {
        let part = &self.h.parts[p as usize];
        let own = matches!(part.body, Body::Bits { inline: None, .. }) || part.hosted();
        let (f, host) = (if part.sequential { 's' } else { 'p' }, if own { ", host" } else { "" });
        format!("self.{f}{p}(&mut w{host});")
    }

    /// The call that makes the drives of part `p` that have waited.
    fn commit(&self, p: u32) -> String {
        let part = &self.h.parts[p as usize];
        match (part.hosted(), part.sequential) {
            (true, _) => self.host_drives(Self::list(part)),
            (false, true) => format!("self.c{p}(&mut w);"),
            (false, false) => format!("self.k{p}(&mut w);"),
        }
    }

    /// The call that makes the drives in the host's list `list`.
    fn host_drives(&self, list: &str) -> String {
        // In a large circuit, `w` is a reference where this is called.
        let w = if self.large { "*w" } else { "w" };
        format!("{w} = self.drive_{list}({w});")
    }

    /// The bit of `h` or `c` for the drives of part `p` that wait.
    fn waiting(&self, name: char, p: u32) -> (String, u64) {
        if self.h.parts[p as usize].hosted() {
            self.hosts_bit(name)
        } else {
            bit(name, self.place[p as usize])
        }
    }

    /// The pattern that the words of `names` match when just `bits` are set
    /// in them, and the code to clear them.
    fn exactly(&self, names: &[char], bits: &[(String, u64)]) -> (String, String) {
        let mut values = Vec::new();
        let mut clear = String::new();
        for word in self.names(names) {
            let value = bits.iter().filter(|b| b.0 == word).fold(0, |v, b| v | b.1);
            if value != 0 {
                write!(clear, "{word} = 0; ").unwrap();
            }
            values.push(format!("{value:#x}"));
        }
        (values.join(", "), clear)
    }

    /// The bit of `q` or `g` for part `p` to be computed.
    fn to_compute(&self, p: u32) -> (String, u64) {
        let part = &self.h.parts[p as usize];
        if part.sequential { bit('q', self.place[p as usize]) } else { bit('g', part.rank) }
    }

    /// How many parts the usual sets written out have between them.
    fn usual_parts(&self) -> usize {
        USUAL_PARTS.max(2 * self.h.parts.len())
    }

    /// The values that words of `q`, `g` and `h` often have in the steps
    /// and drives that are not written out as they are: in a large circuit,
    /// where the same step seldom comes up twice. A small one gains nothing.
    fn usual_values(&self) -> HashMap<String, Vec<u64>> {
        let Some(profile) = self.profile.filter(|_| self.large) else { return HashMap::new() };
        // The words of a set, from the bit of each of its parts.
        let words = |parts: &[u32], bit: &dyn Fn(u32) -> (String, u64)| {
            let mut words: BTreeMap<String, u64> = BTreeMap::new();
            parts.iter().map(|&p| bit(p)).for_each(|(word, bit)| *words.entry(word).or_default() |= bit);
            words.into_iter().collect::<Vec<_>>()
        };
        let room = self.usual_parts();
        let (steps, commits) = (&profile.steps, &profile.commits);
        let mut usual = Profile::usual_words(
            steps,
            &Profile::usual(steps, USUAL_STEPS, room),
            |parts| words(parts, &|p| self.to_compute(p)),
            USUAL_VALUES,
            room,
        );
        usual.extend(Profile::usual_words(
            commits,
            &Profile::usual(commits, USUAL_COMMITS, room),
            |parts| words(parts, &|p| self.waiting('h', p)),
            USUAL_VALUES,
            room,
        ));
        usual
    }

    /// Steps that compute the same parts as many others do, written out.
    fn write_usual_steps(&self, out: &mut String, apart: &mut String, pad: &str) -> std::fmt::Result {
        let Some(profile) = self.profile else { return Ok(()) };
        let usual = Profile::usual(&profile.steps, USUAL_STEPS, self.usual_parts());
        if usual.is_empty() {
            return Ok(());
        }
        let all = self.names(&['g', 'q']).join(", ");
        writeln!(out, "{pad}// The usual sets of parts.\n{pad}match ({all},) {{")?;
        for (k, (parts, share)) in usual.into_iter().enumerate() {
            let bits: Vec<(String, u64)> = parts.iter().map(|&p| self.to_compute(p)).collect();
            let (values, clear) = self.exactly(&['g', 'q'], &bits);
            writeln!(out, "{pad}    // {:.1}%\n{pad}    ({values},) => {{", share * 100.0)?;
            writeln!(out, "{pad}        {clear}\n{pad}        computed += {};", parts.len())?;
            let (o, end) = self.write_apart(out, apart, pad, &format!("step{k}"))?;
            self.write_step(o, &format!("{pad}        "), parts)?;
            self.write_following(o, &format!("{pad}        "), &Event::Step(parts.to_vec()), FOLLOWING)?;
            o.push_str(end);
            writeln!(out, "{pad}        continue;\n{pad}    }}")?;
        }
        writeln!(out, "{pad}    _ => {{}}\n{pad}}}")
    }

    /// Computes `parts`, those of a step.
    fn write_step(&self, o: &mut String, pad: &str, parts: &[u32]) -> std::fmt::Result {
        let part = |p: u32| &self.h.parts[p as usize];
        for &p in parts.iter().filter(|&&p| part(p).sequential) {
            writeln!(o, "{pad}{}", self.compute(p))?;
        }
        let mut gates: Vec<u32> = parts.iter().copied().filter(|&p| !part(p).sequential).collect();
        gates.sort_by_key(|&p| std::cmp::Reverse(part(p).rank));
        for &p in &gates {
            writeln!(o, "{pad}{}", self.compute(p))?;
        }
        // The drives that waited for the end of the step.
        let mut late: Vec<u32> = gates.into_iter().filter(|&p| part(p).held).collect();
        late.sort_by_key(|&p| (part(p).hosted(), self.place[p as usize]));
        late.dedup_by_key(|p| if part(*p).hosted() { NONE } else { *p });
        for p in late {
            let (word, bit) = self.waiting('c', p);
            writeln!(o, "{pad}if {word} & {bit:#x} != 0 {{ {word} &= !{bit:#x}; {} }}", self.commit(p))?;
        }
        Ok(())
    }

    /// Makes the drives of `parts`, those of a round.
    fn write_commit(&self, o: &mut String, pad: &str, parts: &[u32]) -> std::fmt::Result {
        // The host's come last, all together.
        let hosted = |p: &&u32| self.h.parts[**p as usize].hosted();
        for &p in parts.iter().filter(|p| !hosted(p)).chain(parts.iter().find(hosted)) {
            writeln!(o, "{pad}{}", self.commit(p))?;
        }
        Ok(())
    }

    /// Right behind the code for `event`, that for what usually follows it,
    /// and so on, `most` times: done if it does follow this time. These
    /// steps and rounds are not counted: there are only so many.
    fn write_following(&self, o: &mut String, pad: &str, event: &Event, most: usize) -> std::fmt::Result {
        let Some(profile) = self.profile.filter(|_| !self.large && most > 0) else { return Ok(()) };
        let Some(next) = profile.after(event) else { return Ok(()) };
        // What is waiting then, and nothing else that would come first.
        let (names, bits): (&[char], Vec<(String, u64)>) = match next {
            Event::Step(parts) => (&['g', 'q'], parts.iter().map(|&p| self.to_compute(p)).collect()),
            Event::Commit(parts) => (&['g', 'q', 'h'], parts.iter().map(|&p| self.waiting('h', p)).collect()),
        };
        let (values, clear) = self.exactly(names, &bits);
        writeln!(o, "{pad}if ({},) == ({values},) {{", self.names(names).join(", "))?;
        let inner = format!("{pad}    ");
        match next {
            Event::Step(parts) => {
                writeln!(o, "{inner}{clear}computed += {};", parts.len())?;
                self.write_step(o, &inner, parts)?;
            }
            Event::Commit(parts) => {
                writeln!(o, "{inner}{clear}")?;
                self.write_commit(o, &inner, parts)?;
            }
        }
        self.write_following(o, &inner, next, most - 1)?;
        writeln!(o, "{pad}}}")
    }

    /// The drives sequential parts often make together, written out.
    fn write_usual_commits(&self, out: &mut String, apart: &mut String, pad: &str) -> std::fmt::Result {
        let Some(profile) = self.profile else { return Ok(()) };
        let usual = Profile::usual(&profile.commits, USUAL_COMMITS, self.usual_parts());
        if usual.is_empty() {
            return Ok(());
        }
        writeln!(out, "{pad}match ({},) {{", self.names(&['h']).join(", "))?;
        for (k, (parts, share)) in usual.into_iter().enumerate() {
            let bits: Vec<(String, u64)> = parts.iter().map(|&p| self.waiting('h', p)).collect();
            let (values, clear) = self.exactly(&['h'], &bits);
            writeln!(
                out,
                "{pad}    // {:.1}%\n{pad}    ({values},) => {{\n{pad}        {clear}",
                share * 100.0
            )?;
            let (o, end) = self.write_apart(out, apart, pad, &format!("commit{k}"))?;
            self.write_commit(o, &format!("{pad}        "), parts)?;
            self.write_following(o, &format!("{pad}        "), &Event::Commit(parts.to_vec()), FOLLOWING)?;
            o.push_str(end);
            writeln!(out, "{pad}        continue;\n{pad}    }}")?;
        }
        writeln!(out, "{pad}    _ => {{}}\n{pad}}}")
    }

    /// Where the code of a usual set goes, and what comes after it: in a
    /// large circuit, a function of its own, `name`.
    fn write_apart<'o>(
        &self,
        out: &'o mut String,
        apart: &'o mut String,
        pad: &str,
        name: &str,
    ) -> Result<(&'o mut String, &'static str), std::fmt::Error> {
        if !self.large {
            return Ok((out, ""));
        }
        writeln!(out, "{pad}        self.{name}(&mut w, host);")?;
        writeln!(apart, "    #[inline(never)]")?;
        writeln!(apart, "    fn {name}(&mut self, mut w: &mut Wake, host: &mut Host) {{")?;
        Ok((apart, "    }\n\n"))
    }

    /// The drives the host makes for the parts it computes.
    fn write_host_drives(&self, o: &mut String) -> std::fmt::Result {
        writeln!(o, "    fn drive(&mut self, w: &mut Wake, (d, v, en): Drive) {{\n        match d {{")?;
        for p in self.h.parts.iter().filter(|p| p.hosted()) {
            let passes = p.body.passes();
            let mut last = NONE;
            for &d in p.drivers.iter().filter(|&&d| d != NONE) {
                // Pins that share a driver come together.
                if d == last {
                    continue;
                }
                last = d;
                for d in d..=d + passes as u32 {
                    writeln!(o, "            {d} => {{ {} }}", self.drive(d, "v", "en"))?;
                }
            }
        }
        writeln!(o, "            _ => {{}}\n        }}\n    }}\n")?;
        for list in ["pending", "held", "later"] {
            writeln!(o, "    #[inline(never)]\n    fn drive_{list}(&mut self, mut w: Wake) -> Wake {{")?;
            let mut drive = format!("self.drive(&mut w, self.{list}[i]);");
            if list == "later" {
                // A part that was computed again before it drove anything
                // drives what it came to: no net has a value in between.
                writeln!(o, "        self.later.sort_by_key(|drive| drive.0);")?;
                let last = "self.later.get(i + 1).is_none_or(|next| next.0 != self.later[i].0)";
                drive = format!("if {last} {{\n                {drive}\n            }}");
            }
            writeln!(o, "        let mut i = 0;\n        while i < self.{list}.len() {{")?;
            writeln!(o, "            {drive}\n            i += 1;\n        }}")?;
            writeln!(o, "        self.{list}.clear();\n        w\n    }}\n")?;
        }
        Ok(())
    }

    /// The bit that has the part with wake code `code` computed.
    fn wakes(&self, code: u32) -> (String, u64) {
        let index = code & INDEX;
        match &self.turns {
            Some(turns) => bit('g', turns.bits[self.h.part_of(code) as usize]),
            None if code & SEQUENTIAL == 0 => bit('g', index),
            None => bit('q', self.place[index as usize]),
        }
    }

    /// Bit `at` of those that note an edge that changes nothing. They wait
    /// until the part is next computed, for [`Timing::Delays`] in the state.
    fn notes(&self, at: u32) -> (String, u64) {
        let (word, bit) = bit('i', at);
        (if self.turns.is_some() { word.replace("w.", "self.") } else { word }, bit)
    }

    /// The word of net `n`, and its floating bits.
    fn word(&self, n: usize) -> String {
        if self.fixed[n] { format!("{:#x}u64", self.initial[n]) } else { format!("self.v[{n}]") }
    }

    fn float_word(&self, n: usize) -> String {
        if self.fixed[n] || self.floats[n] == 0 {
            format!("{:#x}u64", self.floats[n])
        } else {
            format!("self.f[{n}]")
        }
    }

    /// The bits of pin `pin` of part `p` in `word`, the code for its net's
    /// word.
    fn bits_of(&self, p: &Part, pin: usize, word: &str) -> String {
        let (place, bits) = (p.shifts[pin], mask(p.widths[pin]));
        if place & IN_RUNS != 0 {
            let runs = &self.h.slots[(place & !IN_RUNS) as usize].runs;
            let moves: Vec<(u32, u32)> =
                runs.iter().flat_map(|r| (0..r.width).map(|k| (r.to + k, r.from + k))).collect();
            format!("({})", moved(word, self.h.masks[p.nets[pin] as usize], &moves))
        } else if place == 0 && bits == self.h.masks[p.nets[pin] as usize] {
            word.to_string()
        } else if place == 0 {
            format!("({word} & {bits:#x})")
        } else {
            format!("({word} >> {place} & {bits:#x})")
        }
    }

    /// What pin `pin` of part `p` reads, and its floating bits.
    fn value(&self, p: &Part, pin: usize) -> String {
        self.bits_of(p, pin, &self.word(p.nets[pin] as usize))
    }

    fn floating(&self, p: &Part, pin: usize) -> String {
        self.bits_of(p, pin, &self.float_word(p.nets[pin] as usize))
    }

    /// Whether pin `pin` of part `p`, of one bit, is high.
    fn high(&self, p: &Part, pin: usize) -> String {
        format!("({} & 1 != 0)", self.value(p, pin))
    }

    /// Whether it is high or nothing drives it.
    fn high_or_floating(&self, p: &Part, pin: usize) -> String {
        format!("(({} | {}) & 1 != 0)", self.value(p, pin), self.floating(p, pin))
    }

    /// The same at the start, when a net floats until it is driven, whether
    /// it ever does later or not.
    fn high_or_undriven(&self, p: &Part, pin: usize) -> String {
        let undriven = self.bits_of(p, pin, &format!("self.f[{}]", p.nets[pin]));
        format!("(({} | {undriven}) & 1 != 0)", self.value(p, pin))
    }

    /// The bits `x` of pin `pin` of part `p` (and no others) where its
    /// net's word has them.
    fn at(&self, p: &Part, pin: usize, x: &str) -> String {
        let place = p.shifts[pin];
        if place & IN_RUNS != 0 {
            let runs = &self.h.slots[(place & !IN_RUNS) as usize].runs;
            let moves: Vec<(u32, u32)> =
                runs.iter().flat_map(|r| (0..r.width).map(|k| (r.from + k, r.to + k))).collect();
            format!("({})", moved(x, mask(p.widths[pin]), &moves))
        } else if place == 0 {
            x.to_string()
        } else {
            format!("(({x}) << {place})")
        }
    }

    /// The word that DIP chip `p`'s code reads: `inputs`, each with its bit
    /// of the word. A floating input of a TTL chip (`ttl`) reads high; at
    /// the `start`, a net floats until it is driven, whether it ever does
    /// later or not.
    fn chip_inputs(&self, p: &Part, inputs: &[(usize, u32)], ttl: bool, start: bool) -> String {
        let mut nets: Vec<(usize, Vec<(u32, u32)>)> = Vec::new();
        for &(pin, bit) in inputs {
            let (n, from) = (p.nets[pin] as usize, p.shifts[pin]);
            match nets.iter_mut().find(|net| net.0 == n) {
                Some(net) => net.1.push((from, bit)),
                None => nets.push((n, vec![(from, bit)])),
            }
        }
        let terms: Vec<String> = nets
            .iter()
            .map(|(n, moves)| {
                let word = if ttl && start {
                    format!("({} | self.f[{n}])", self.word(*n))
                } else if ttl && self.floats[*n] != 0 {
                    format!("({} | {})", self.word(*n), self.float_word(*n))
                } else {
                    self.word(*n)
                };
                moved(&word, self.h.masks[*n], moves)
            })
            .collect();
        or(&terms, 0)
    }

    /// True if part `p` never lets go of what it drives.
    fn sure(&self, p: &Part) -> bool {
        p.drivers.iter().all(|&d| d == NONE || self.h.driver_sure[d as usize])
    }

    /// The output pins of part `p` by driver.
    fn outputs(&self, p: &Part) -> Vec<Output> {
        let mut outputs: Vec<Output> = Vec::new();
        for (pin, &d) in p.drivers.iter().enumerate().filter(|&(_, &d)| d != NONE) {
            match outputs.last_mut() {
                Some((last, pins)) if *last == d => pins.push(pin),
                _ => outputs.push((d, vec![pin])),
            }
        }
        outputs
    }

    /// Code to set driver `d` to `v`, bits of the net's word that it
    /// drives, and lets go of those not in `en`.
    fn drive(&self, d: u32, v: &str, en: &str) -> String {
        if self.h.driver_sure[d as usize] {
            format!("self.d{d}(w, {v});")
        } else {
            format!("self.d{d}(w, {v}, {en});")
        }
    }

    /// Code for combinational part `i` to set its `k`th driver, now or at
    /// the end of the step.
    fn put(&self, i: usize, k: usize, d: u32, v: &str, en: &str) -> String {
        if self.h.parts[i].held {
            let (word, bit) = bit('c', self.place[i]);
            format!("self.l{i}[{k}] = ({v}, {en}); {word} |= {bit:#x};")
        } else {
            self.drive(d, v, en)
        }
    }

    /// Which clocks of part `i` have risen since it was last computed, each
    /// as the bit that `to` gives for its pin; and code to forget them.
    fn rose(&self, i: usize, to: &dyn Fn(u32) -> u32) -> (String, String) {
        let mut moves: Vec<(usize, u32, u32)> = Vec::new();
        for pin in (0..64).filter(|pin| self.h.parts[i].clocks >> pin & 1 == 1) {
            let at = self.rises[&(i as u32, pin)];
            moves.push((at as usize / WORD, at % 64, to(pin)));
        }
        let mut terms = Vec::new();
        let mut forget = String::new();
        for word in 0..self.rises.len().div_ceil(WORD) {
            let here: Vec<(u32, u32)> =
                moves.iter().filter(|m| m.0 == word).map(|&(_, from, to)| (from, to)).collect();
            if here.is_empty() {
                continue;
            }
            terms.push(moved(&format!("w.r{word}"), !0, &here));
            let bits = here.iter().fold(0u64, |m, (from, _)| m | 1 << from);
            write!(forget, "w.r{word} &= !{bits:#x};").unwrap();
        }
        (or(&terms, 0), forget)
    }

    /// Opens the code of part `i`, which has an [`enable`] pin: a function
    /// `x` that is told whether the part is enabled, so that the start can
    /// say so too.
    fn open_enabled(&self, o: &mut String, i: usize, kind: &str) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let (name, f) = (comment(&p.name), if p.sequential { 's' } else { 'p' });
        let on = self.high_or_floating(p, enable(p).expect("a part with an enable pin"));
        writeln!(
            o,
            "    /// {kind} {name}\n    #[inline(always)]\n    fn {f}{i}(&mut self, w: &mut Wake) {{"
        )?;
        writeln!(o, "        self.x{i}(w, {on});\n    }}\n")?;
        writeln!(o, "    /// {kind} {name}, `on` if it is enabled\n    #[inline(always)]")?;
        writeln!(o, "    fn x{i}(&mut self, w: &mut Wake, on: bool) {{")
    }

    /// Part `i`'s computation.
    fn write_part(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let outputs = self.outputs(p);
        let val = |pin: usize| self.value(p, pin);
        let high = |pin: usize| self.high(p, pin);
        // Code to drive all of output `pin`, alone on its driver or not.
        let put = |pin: usize, v: &str, en: &str| {
            let k = outputs.iter().position(|(d, _)| *d == p.drivers[pin]).expect("an output");
            self.put(i, k, p.drivers[pin], &self.at(p, pin, v), en)
        };
        let all = |pin: usize| mask(p.widths[pin]);
        // The pins a merged driver drives, each `x(pin)`.
        let join = |pins: &[usize], x: &dyn Fn(usize) -> String| -> String {
            pins.iter().map(|&pin| self.at(p, pin, &x(pin))).collect::<Vec<_>>().join(" | ")
        };
        let name = comment(&p.name);
        let open = |o: &mut String, f: char, kind: &str| {
            writeln!(
                o,
                "    /// {kind} {name}\n    #[inline(always)]\n    fn {f}{i}(&mut self, w: &mut Wake) {{"
            )
        };
        let close = |o: &mut String| writeln!(o, "    }}\n");
        let new = |o: &mut String| {
            let (word, bit) = bit('h', self.place[i]);
            writeln!(o, "            {word} |= {bit:#x};\n        }}")
        };
        match &p.body {
            Body::Constant(_) | Body::Input(_) | Body::Clock { .. } => return Ok(()),
            Body::Gate { op, inputs } => {
                open(o, 'p', &format!("{op:?}"))?;
                let sep = match op {
                    GateOp::And | GateOp::Nand => " & ",
                    GateOp::Or | GateOp::Nor => " | ",
                    GateOp::Xor | GateOp::Xnor => " ^ ",
                };
                let v = (0..*inputs).map(val).collect::<Vec<_>>().join(sep);
                if matches!(op, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
                    writeln!(o, "        let v = !({v}) & {:#x};", all(*inputs))?;
                } else {
                    writeln!(o, "        let v = {v};")?;
                }
                writeln!(o, "        {}", put(*inputs, "v", "!0"))?;
                close(o)?;
            }
            Body::Not => {
                open(o, 'p', "Not")?;
                writeln!(o, "        let v = {} ^ {:#x};", val(0), all(1))?;
                writeln!(o, "        {}", put(1, "v", "!0"))?;
                close(o)?;
            }
            Body::Buffer => {
                open(o, 'p', "Buffer")?;
                writeln!(o, "        let v = {};", val(0))?;
                writeln!(o, "        {}", put(1, "v", "!0"))?;
                close(o)?;
            }
            Body::TriState => {
                open(o, 'p', "TriState")?;
                writeln!(o, "        let v = {};", val(0))?;
                writeln!(o, "        let en = if {} {{ !0 }} else {{ 0 }};", high(1))?;
                writeln!(o, "        {}", put(2, "v", "en"))?;
                close(o)?;
            }
            Body::Split(fields) => {
                open(o, 'p', "Split")?;
                writeln!(o, "        let v = {};", val(0))?;
                let los: Vec<u32> = fields
                    .iter()
                    .scan(0, |lo, &w| {
                        *lo += w;
                        Some(*lo - w)
                    })
                    .collect();
                for (k, (d, pins)) in outputs.iter().enumerate() {
                    let field = |pin: usize| match los[pin - 1] {
                        lo if lo >= 64 => "0".to_string(),
                        lo => format!("(v >> {lo} & {:#x})", all(pin)),
                    };
                    writeln!(o, "        let x = {};", join(pins, &field))?;
                    writeln!(o, "        {}", self.put(i, k, *d, "x", "!0"))?;
                }
                close(o)?;
            }
            Body::Merge(fields) => {
                open(o, 'p', "Merge")?;
                let mut lo = 0;
                let mut terms = Vec::new();
                for (k, &w) in fields.iter().enumerate() {
                    if lo < 64 {
                        terms.push(format!("({} << {lo})", val(k)));
                    }
                    lo += w;
                }
                writeln!(o, "        let v = {};", or(&terms, 0))?;
                writeln!(o, "        {}", put(fields.len(), "v", "!0"))?;
                close(o)?;
            }
            Body::Rom { mem } => {
                self.open_enabled(o, i, "ROM")?;
                let len = self.h.memory_lens[*mem as usize];
                writeln!(o, "        let (v, en) = if on {{")?;
                writeln!(
                    o,
                    "            (self.m{mem}[{} as usize & {:#x}] & {:#x}, !0)",
                    val(0),
                    len - 1,
                    all(2)
                )?;
                writeln!(o, "        }} else {{\n            (0, 0)\n        }};")?;
                writeln!(o, "        {}", put(2, "v", "en"))?;
                close(o)?;
            }
            Body::Ram { mem } => {
                self.open_enabled(o, i, "RAM")?;
                let len = self.h.memory_lens[*mem as usize];
                let (rose, forget) = self.rose(i, &|pin| pin);
                writeln!(o, "        let rose = ({rose}) != 0;\n        {forget}")?;
                writeln!(o, "        let addr = {} as usize & {:#x};", val(0), len - 1)?;
                writeln!(o, "        if rose && {} {{", high(2))?;
                writeln!(o, "            self.m{mem}[addr] = {};\n        }}", val(1))?;
                writeln!(o, "        let new = if on {{")?;
                writeln!(
                    o,
                    "            (self.m{mem}[addr] & {:#x}, !0)\n        }} else {{\n            (0, 0)\n        }};",
                    all(5)
                )?;
                writeln!(o, "        if new != self.s{i} {{\n            self.s{i} = new;")?;
                new(o)?;
                close(o)?;
                open(o, 'c', "RAM")?;
                writeln!(o, "        let (v, en) = self.s{i};")?;
                writeln!(o, "        {}", self.drive(p.drivers[5], &self.at(p, 5, "v"), "en"))?;
                close(o)?;
            }
            Body::Dip { code, inputs, outputs, open_collector, ttl, .. } => {
                open(o, if p.sequential { 's' } else { 'p' }, code.chip)?;
                let bit = |pin: u32| inputs.iter().find(|x| x.0 == pin as usize).expect("an input").1;
                let (rose, forget) = self.rose(i, &bit);
                writeln!(o, "        let x = {};", self.chip_inputs(p, inputs, *ttl, false))?;
                writeln!(o, "        let rose = {rose};\n        {forget}\n        self.x{i}(w, x, rose);")?;
                close(o)?;
                writeln!(o, "    /// {} {name}: from its inputs, and its clocks that have risen", code.chip)?;
                writeln!(
                    o,
                    "    #[inline(always)]\n    fn x{i}(&mut self, w: &mut Wake, x: u64, rose: u64) {{"
                )?;
                let registers = if p.sequential { format!("&mut self.s{i}") } else { "&mut 0".into() };
                writeln!(o, "        let (v, en) = bits::{}(x, rose, {registers});", code.function)?;
                if *open_collector != 0 {
                    writeln!(o, "        // Open-collector outputs let go when high.")?;
                    writeln!(o, "        let en = en & !(v & {open_collector:#x});")?;
                }
                let sure = self.sure(p);
                if !sure {
                    writeln!(o, "        let v = v & en;")?;
                }
                // Drives those of the outputs that are `new`.
                let drives = |o: &mut String| {
                    for (k, (d, bits, pins)) in outputs.iter().enumerate() {
                        let (v, en) = (moved("v", !0, pins), moved("en", !0, pins));
                        let drive =
                            if p.sequential { self.drive(*d, &v, &en) } else { self.put(i, k, *d, &v, &en) };
                        if outputs.len() == 1 {
                            writeln!(o, "        {drive}")?;
                        } else {
                            writeln!(o, "        if new & {bits:#x} != 0 {{ {drive} }}")?;
                        }
                    }
                    Ok::<(), std::fmt::Error>(())
                };
                // One driver knows by itself whether what it drives is new.
                if p.sequential || outputs.len() > 1 {
                    let (lets_go, keep) = if sure {
                        (String::new(), String::new())
                    } else {
                        (format!(" | (en ^ self.z{i})"), format!(" self.z{i} = en;"))
                    };
                    writeln!(o, "        let new = (v ^ self.o{i}){lets_go};")?;
                    writeln!(o, "        if new == 0 {{\n            return;\n        }}")?;
                    writeln!(o, "        self.o{i} = v;{keep}")?;
                    if p.sequential {
                        let (word, bit) = self::bit('h', self.place[i]);
                        if outputs.len() > 1 {
                            writeln!(o, "        self.y{i} |= new;")?;
                        }
                        writeln!(o, "        {word} |= {bit:#x};")?;
                        close(o)?;
                        open(o, 'c', code.chip)?;
                        if outputs.len() > 1 {
                            writeln!(o, "        let new = std::mem::take(&mut self.y{i});")?;
                        }
                        let en = if sure { "!0u64".to_string() } else { format!("self.z{i}") };
                        writeln!(o, "        let (v, en) = (self.o{i}, {en});")?;
                    }
                }
                drives(o)?;
                close(o)?;
            }
            Body::Bits { inline: Some(inline), .. } => {
                self.write_inline(o, i, *inline, &outputs, &join, &open)?;
            }
            Body::Bits { inline: None, codegen: Some(Codegen { path, bit_code }), .. } => {
                let words = self.pin_words(p);
                let waits = p.sequential || p.held;
                writeln!(o, "    /// Starts {path} {name}\n    #[cold]\n    #[inline(never)]")?;
                writeln!(o, "    fn i{i}(&mut self, host: &mut Host) {{\n{words}")?;
                writeln!(
                    o,
                    "        let mut io = BitIo::new(host.now(), false, &values, &floating, &mut self.o{i});"
                )?;
                writeln!(o, "        self.b{i}.init_bits(&mut io);")?;
                writeln!(
                    o,
                    "        if let Some(at) = io.wake_at() {{\n            host.wake_at(at, {i});\n        }}"
                )?;
                writeln!(
                    o,
                    "{}    }}\n",
                    if waits { format!("        self.y{i} = !0;\n") } else { String::new() }
                )?;
                self.write_call(o, i, path, *bit_code)?;
                self.write_own(o, i, path)?;
                let f = if p.sequential { 'c' } else { 'k' };
                writeln!(o, "    /// The drives of {name}\n    #[inline(always)]")?;
                if waits {
                    writeln!(o, "    fn {f}{i}(&mut self, w: &mut Wake) {{")?;
                    writeln!(o, "        let new = std::mem::take(&mut self.y{i});")?;
                } else {
                    writeln!(o, "    fn {f}{i}(&mut self, w: &mut Wake, new: u64) {{")?;
                }
                for (d, pins) in &outputs {
                    let of = |which: usize| {
                        join(pins, &|pin| format!("(self.o{i}[{pin}].{which} & {:#x})", all(pin)))
                    };
                    let bits = pins.iter().fold(0u64, |m, pin| m | 1 << pin);
                    writeln!(
                        o,
                        "        if new & {bits:#x} != 0 {{\n            {}\n        }}",
                        self.drive(*d, &of(0), &of(1))
                    )?;
                }
                close(o)?;
            }
            Body::Bits { .. } | Body::Hosted { .. } | Body::Tap(_) | Body::Contacts(_) => {
                let list = Self::list(p);
                writeln!(o, "    /// {name}\n    #[inline(never)]")?;
                writeln!(o, "    fn e{i}(&mut self, host: &mut Host, init: bool, rose: u64) -> bool {{")?;
                writeln!(
                    o,
                    "        let nets = Nets {{ values: &self.v, floating: &self.f, driver_value: &self.dv, driver_enable: &self.de }};"
                )?;
                writeln!(o, "        host.compute({i}, init, rose, nets, &mut self.{list});")?;
                writeln!(o, "        !self.{list}.is_empty()\n    }}\n")?;
                self.write_own(o, i, "")?;
            }
            Body::Taken => unreachable!("code is written before any part is taken"),
        }
        // Drives that waited for the end of the step.
        if p.held && !p.hosted() && !matches!(p.body, Body::Bits { inline: None, .. }) {
            open(o, 'k', "The drives of")?;
            for (k, (d, _)) in outputs.iter().enumerate() {
                writeln!(o, "        let (v, en) = self.l{i}[{k}];")?;
                writeln!(o, "        {}", self.drive(*d, "v", "en"))?;
            }
            close(o)?;
        }
        Ok(())
    }

    /// The pins of part `p`, which runs its own code, as words of their own:
    /// `values` and `floating`. At the start a net floats until it is driven,
    /// whether it ever does later or not.
    fn pin_words(&self, p: &Part) -> String {
        let pins = p.nets.len();
        let list = |f: &dyn Fn(usize) -> String| (0..pins).map(f).collect::<Vec<_>>().join(", ");
        let floating = |pin: usize| self.bits_of(p, pin, &format!("self.f[{}]", p.nets[pin]));
        format!(
            "        let values: [u64; {pins}] = [{}];\n        let floating: [u64; {pins}] = [{}];",
            list(&|pin| self.value(p, pin)),
            list(&floating)
        )
    }

    /// `e`: runs the two-state code of part `i`, of type `path`, which
    /// leaves what it drives in `o`, and gives the pins it drove.
    fn write_call(&self, o: &mut String, i: usize, path: &str, bit_code: bool) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let (name, words) = (comment(&p.name), self.pin_words(p));
        writeln!(o, "    /// {path} {name}: the pins it drives\n    #[inline(never)]")?;
        writeln!(o, "    fn e{i}(&mut self, host: &mut Host, rose: u64) -> u64 {{")?;
        writeln!(o, "        let wakeup = std::mem::take(&mut self.u{i});")?;
        let cares = self.turns.is_some() && p.cares;
        if bit_code {
            let care = if cares { ", care: !0" } else { "" };
            writeln!(
                o,
                "        let mut io = P{i} {{ now: host.now(), wakeup, rose, v: &self.v, f: &self.f, out: &mut self.o{i}, driven: 0, wake_at: Time::MAX{care} }};"
            )?;
            writeln!(o, "        self.b{i}.eval_code(&mut io);")?;
            writeln!(o, "        let (driven, wake_at) = (io.driven, io.wake_at);")?;
            if cares {
                writeln!(o, "        let care = io.care;")?;
            }
        } else {
            writeln!(o, "{words}")?;
            writeln!(
                o,
                "        let mut io = BitIo::new(host.now(), wakeup, &values, &floating, &mut self.o{i}).with_rose(rose);"
            )?;
            writeln!(o, "        self.b{i}.eval_bits(&mut io);")?;
            writeln!(o, "        let driven = if io.driven() {{ !0 }} else {{ 0 }};")?;
            writeln!(o, "        let wake_at = io.wake_at().unwrap_or(Time::MAX);")?;
            if cares {
                writeln!(o, "        let care = io.cares();")?;
            }
        }
        self.write_care(o, i)?;
        writeln!(
            o,
            "        if wake_at != Time::MAX {{\n            host.wake_at(wake_at, {i});\n        }}"
        )?;
        writeln!(o, "        driven\n    }}\n")
    }

    /// Has the nets that part `i` reads know which of its inputs matter until
    /// it is next computed: those in `care`, if it says.
    fn write_care(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let Some(turns) = self.turns.as_ref().filter(|_| self.h.parts[i].cares) else { return Ok(()) };
        writeln!(o, "        if care != self.k{i} {{\n            self.k{i} = care;")?;
        for (word, bit, of) in &turns.hears[i] {
            let matters = format!("((care & {of:#x} != 0) as u64) << {}", bit.trailing_zeros());
            writeln!(o, "            self.h{word} = self.h{word} & !{bit:#x} | {matters};")?;
        }
        writeln!(o, "        }}")
    }

    /// Tells part `i`, which runs its own code, of the edges that changed
    /// nothing, noted since it was last computed.
    fn write_noted(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let p = &self.h.parts[i];
        if p.idle == IdleEdges::default() {
            return Ok(());
        }
        let (mut falls, mut rises, mut bits) = (Vec::new(), Vec::new(), Vec::<(String, u64)>::new());
        for pin in 0..64 {
            let Some(&at) = self.idles.get(&(i as u32, pin)) else { continue };
            let (word, bit) = self.notes(at);
            let list = if p.idle.falls >> pin & 1 == 1 { &mut falls } else { &mut rises };
            list.push(moved(&word, !0, &[(at % 64, pin)]));
            match bits.iter_mut().find(|b| b.0 == word) {
                Some(b) => b.1 |= bit,
                None => bits.push((word, bit)),
            }
        }
        let any: Vec<String> = bits.iter().map(|(word, bits)| format!("{word} & {bits:#x}")).collect();
        writeln!(o, "        if ({}) != 0 {{", any.join(" | "))?;
        let hosted = p.hosted();
        let part =
            if hosted { format!("host.clocks_moved({i}, ") } else { format!("self.b{i}.clocks_moved(") };
        writeln!(o, "            {part}{}, {});", or(&falls, 0), or(&rises, 0))?;
        for (word, bits) in &bits {
            writeln!(o, "            {word} &= !{bits:#x};")?;
        }
        writeln!(o, "        }}")
    }

    /// What the loop does for part `i`, which runs its own code: calls it
    /// (`e`), and makes its drives or marks them to be made.
    fn write_own(&self, o: &mut String, i: usize, kind: &str) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let hosted = p.hosted();
        let f = if p.sequential { 's' } else { 'p' };
        writeln!(o, "    /// {kind} {}\n    #[inline(always)]", comment(&p.name))?;
        writeln!(o, "    fn {f}{i}(&mut self, w: &mut Wake, host: &mut Host) {{")?;
        let (rose, forget) = self.rose(i, &|pin| pin);
        writeln!(o, "        let rose = {rose};\n        {forget}")?;
        self.write_noted(o, i)?;
        if hosted {
            writeln!(o, "        if self.e{i}(host, false, rose) {{")?;
        } else {
            writeln!(o, "        let new = self.e{i}(host, rose);\n        if new != 0 {{")?;
        }
        if p.sequential || p.held {
            let name = if p.sequential { 'h' } else { 'c' };
            let (word, bit) = if hosted { self.hosts_bit(name) } else { bit(name, self.place[i]) };
            if !hosted {
                writeln!(o, "            self.y{i} |= new;")?;
            }
            writeln!(o, "            {word} |= {bit:#x};")?;
        } else if hosted {
            writeln!(o, "            *w = self.drive_pending(*w);")?;
        } else {
            writeln!(o, "            self.k{i}(w, new);")?;
        }
        writeln!(o, "        }}\n    }}\n")
    }

    /// The pins of part `i`, for its [`BitCode`] to be compiled for: each
    /// is read where its net is kept.
    fn write_pins(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let Body::Bits { inline: None, codegen: Some(Codegen { bit_code: true, .. }), .. } = &p.body else {
            return Ok(());
        };
        let pins = p.nets.len();
        let arms = |f: &dyn Fn(usize) -> String| -> String {
            (0..pins).map(|pin| format!("            {pin} => {},\n", f(pin))).collect()
        };
        let (field, function) = match self.turns.is_some() && p.cares {
            true => (
                "    care: u64,\n",
                "\n    #[inline(always)]\n    fn care(&mut self, pins: u64) {\n        self.care = pins;\n    }\n",
            ),
            false => ("", ""),
        };
        write!(
            o,
            r#"
/// The pins of {name}.
struct P{i}<'a> {{
    now: Time,
    wakeup: bool,
    rose: u64,
    v: &'a [u64; NETS],
    f: &'a [u64; NETS],
    out: &'a mut [(u64, u64); {pins}],
    driven: u64,
    wake_at: Time,
{field}}}

impl PinBits for P{i}<'_> {{
    #[inline(always)]
    fn now(&self) -> Time {{
        self.now
    }}

    #[inline(always)]
    fn is_wakeup(&self) -> bool {{
        self.wakeup
    }}

    #[inline(always)]
    fn rose(&self, pin: usize) -> bool {{
        self.rose >> pin & 1 == 1
    }}

    #[inline(always)]
    fn input(&self, pin: usize) -> u64 {{
        match pin {{
{values}            _ => 0,
        }}
    }}

    #[inline(always)]
    fn floating(&self, pin: usize) -> u64 {{
        match pin {{
{floating}            _ => 0,
        }}
    }}

    #[inline(always)]
    fn drive_enabled(&mut self, pin: usize, value: u64, enabled: u64) {{
        self.out[pin] = (value, enabled);
        self.driven |= 1 << pin;
    }}

    #[inline(always)]
    fn wake_after(&mut self, delay: Time) {{
        self.wake_at = self.wake_at.min(self.now + delay);
    }}
{function}}}
"#,
            name = comment(&p.name),
            values = arms(&|pin| self.value(p, pin)),
            floating = arms(&|pin| self.floating(p, pin)),
        )
    }

    /// Part `i`'s computation, if it is simple enough to be written out.
    #[allow(clippy::too_many_arguments)]
    fn write_inline(
        &self,
        o: &mut String,
        i: usize,
        inline: Inline,
        outputs: &[Output],
        join: &Join,
        open: &dyn Fn(&mut String, char, &str) -> std::fmt::Result,
    ) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let all = |pin: usize| mask(p.widths[pin]);
        let kind = format!("{inline:?}");
        // Drives each output with bits of `v`, `at` giving each pin's place
        // in it, if they are among `new`.
        let drive_new = |o: &mut String, at: &dyn Fn(usize) -> u32| {
            for (k, (d, pins)) in outputs.iter().enumerate() {
                let bits = pins.iter().fold(0u64, |m, &pin| m | all(pin) << at(pin));
                let v = join(pins, &|pin| match at(pin) {
                    0 => format!("(v & {:#x})", all(pin)),
                    at => format!("(v >> {at} & {:#x})", all(pin)),
                });
                let drive =
                    if p.sequential { self.drive(*d, &v, "!0") } else { self.put(i, k, *d, &v, "!0") };
                if outputs.len() == 1 || p.sequential {
                    writeln!(o, "        {drive}")?;
                } else {
                    writeln!(o, "        if new & {bits:#x} != 0 {{ {drive} }}")?;
                }
            }
            Ok::<(), std::fmt::Error>(())
        };
        // A part with a clock: whether it rose.
        let rose = |o: &mut String| {
            let (rose, forget) = self.rose(i, &|pin| pin);
            writeln!(o, "        let rose = ({rose}) != 0;\n        {forget}")
        };
        // Keeps the state `v`, to be driven if it is new.
        let keep = |o: &mut String| {
            let (word, bit) = bit('h', self.place[i]);
            writeln!(o, "        if v != self.s{i} {{\n            self.s{i} = v;")?;
            writeln!(o, "            {word} |= {bit:#x};\n        }}\n    }}\n")
        };
        // Drives each output `x(pin)`, those that share a driver together.
        let drive_all = |o: &mut String, x: &dyn Fn(usize) -> String| {
            for (k, (d, pins)) in outputs.iter().enumerate() {
                writeln!(o, "        {}", self.put(i, k, *d, &join(pins, x), "!0"))?;
            }
            writeln!(o, "    }}\n")
        };
        match inline {
            Inline::Mux { .. }
            | Inline::Encoder { .. }
            | Inline::Comparator { .. }
            | Inline::Alu
            | Inline::Adder => {
                open(o, 'p', &kind)?;
                let values = self.write_values(o, i, inline)?;
                drive_all(o, &|pin| values.iter().find(|v| v.0 == pin).expect("an output").1.clone())
            }
            Inline::Decoder => {
                self.open_enabled(o, i, &kind)?;
                self.write_next(o, i, inline, "")?;
                writeln!(
                    o,
                    "        let new = v ^ self.s{i};\n        if new == 0 {{\n            return;\n        }}"
                )?;
                writeln!(o, "        self.s{i} = v;")?;
                drive_new(o, &|pin| pin as u32 - 2)?;
                writeln!(o, "    }}\n")
            }
            Inline::Register { .. } => {
                open(o, 's', &kind)?;
                rose(o)?;
                self.write_next(o, i, inline, &format!("self.s{i}"))?;
                keep(o)?;
                open(o, 'c', &kind)?;
                writeln!(o, "        let v = self.s{i};")?;
                drive_new(o, &|_| 0)?;
                writeln!(o, "    }}\n")
            }
            Inline::Counter { .. } => {
                let w = p.widths[0];
                open(o, 's', &kind)?;
                rose(o)?;
                self.write_next(o, i, inline, &format!("self.s{i} & {:#x}", all(0)))?;
                keep(o)?;
                open(o, 'c', &kind)?;
                writeln!(o, "        let v = self.s{i};")?;
                drive_new(o, &|pin| if pin == 2 { 0 } else { w })?;
                writeln!(o, "    }}\n")
            }
            Inline::FlipFlop { kind: of, .. } => {
                let n = if of == FlipFlopKind::Jk { 2 } else { 1 };
                open(o, 's', &kind)?;
                rose(o)?;
                self.write_next(o, i, inline, &format!("(self.s{i} & 1 != 0)"))?;
                keep(o)?;
                open(o, 'c', &kind)?;
                writeln!(o, "        let v = self.s{i};")?;
                drive_new(o, &|pin| (pin - n - 2) as u32)?;
                writeln!(o, "    }}\n")
            }
            Inline::Latch { .. } => {
                open(o, 's', &kind)?;
                self.write_next(o, i, inline, &format!("self.s{i} & 1 != 0"))?;
                keep(o)?;
                open(o, 'c', &kind)?;
                writeln!(o, "        let v = self.s{i};")?;
                drive_new(o, &|pin| pin as u32 - 1)?;
                writeln!(o, "    }}\n")
            }
        }
    }

    /// Works out what part `i` drives, if it keeps nothing: the code for
    /// each output pin's value, once what this writes has run.
    fn write_values(
        &self,
        o: &mut String,
        i: usize,
        inline: Inline,
    ) -> Result<Vec<(usize, String)>, std::fmt::Error> {
        let p = &self.h.parts[i];
        let val = |pin: usize| self.value(p, pin);
        let list = |pins: &[(usize, &str)]| pins.iter().map(|&(pin, v)| (pin, v.to_string())).collect();
        Ok(match inline {
            Inline::Mux { select } => {
                let n = 1usize << select;
                writeln!(o, "        let v = match {} {{", val(n))?;
                for k in 0..n - 1 {
                    writeln!(o, "            {k} => {},", val(k))?;
                }
                writeln!(o, "            _ => {},\n        }};", val(n - 1))?;
                list(&[(n + 1, "v")])
            }
            Inline::Encoder { select } => {
                let n = 1usize << select;
                let terms: Vec<String> = (0..n).map(|k| format!("({} << {k})", val(k))).collect();
                writeln!(o, "        let x = {};", terms.join(" | "))?;
                writeln!(o, "        let v = (63 - (x | 1).leading_zeros()) as u64;")?;
                list(&[(n, "v"), (n + 1, "((x != 0) as u64)")])
            }
            Inline::Comparator { signed } => {
                if signed {
                    // With their signs turned round, they compare as
                    // unsigned numbers do.
                    let sign = 1u64 << (p.widths[0] - 1);
                    writeln!(o, "        let (a, b) = ({} ^ {sign:#x}, {} ^ {sign:#x});", val(0), val(1))?;
                } else {
                    writeln!(o, "        let (a, b) = ({}, {});", val(0), val(1))?;
                }
                list(&[(2, "((a < b) as u64)"), (3, "((a == b) as u64)"), (4, "((a > b) as u64)")])
            }
            Inline::Alu => {
                let w = p.widths[0];
                writeln!(o, "        let (v, carry) = parts::alu({w}, {}, {}, {});", val(2), val(0), val(1))?;
                list(&[(3, "v"), (4, "carry"), (5, "((v == 0) as u64)")])
            }
            Inline::Adder => {
                let w = p.widths[0];
                writeln!(o, "        let (v, carry) = parts::add({w}, {}, {}, {});", val(0), val(1), val(2))?;
                list(&[(3, "v"), (4, "carry")])
            }
            _ => unreachable!("{inline:?} keeps something"),
        })
    }

    /// Works out `v`, what part `i` drives from now on with each output pin
    /// at its place in one word: a decoder, told whether it is `on`, or a
    /// part that keeps `held`, told whether its clock `rose`.
    fn write_next(&self, o: &mut String, i: usize, inline: Inline, held: &str) -> std::fmt::Result {
        let p = &self.h.parts[i];
        let val = |pin: usize| self.value(p, pin);
        let high = |pin: usize| self.high(p, pin);
        match inline {
            Inline::Decoder => writeln!(o, "        let v = if on {{ 1u64 << {} }} else {{ 0 }};", val(0)),
            Inline::Register { .. } => writeln!(
                o,
                "        let v = if {} {{ 0 }} else if rose && {} {{ {} }} else {{ {held} }};",
                high(4),
                self.high_or_floating(p, 3),
                val(0)
            ),
            // The count, with the carry above it.
            Inline::Counter { .. } => {
                let (w, all) = (p.widths[0], mask(p.widths[0]));
                writeln!(o, "        let en = {};", self.high_or_floating(p, 5))?;
                writeln!(
                    o,
                    "        let q = parts::count({w}, {held}, rose, {}, {}, en, {});",
                    val(0),
                    high(4),
                    high(6)
                )?;
                writeln!(o, "        let v = q | ((en && q == {all:#x}) as u64) << {w};")
            }
            Inline::FlipFlop { kind: of, .. } => {
                let n = if of == FlipFlopKind::Jk { 2 } else { 1 };
                let next = match of {
                    FlipFlopKind::D => high(0),
                    FlipFlopKind::T => format!("{held} ^ {}", high(0)),
                    FlipFlopKind::Jk => format!("({} && !{held}) || (!{} && {held})", high(0), high(1)),
                };
                writeln!(
                    o,
                    "        let v = parts::flip_flop({held}, rose, {next}, {}, {});",
                    high(n + 1),
                    high(n + 2)
                )
            }
            Inline::Latch { kind: of } => {
                let f = if of == LatchKind::D { "d_latch" } else { "sr_latch" };
                writeln!(o, "        let v = parts::{f}({held}, {}, {});", high(0), high(1))
            }
            _ => unreachable!("{inline:?} keeps nothing"),
        }
    }

    /// Driver `d`: `v`, bits it drives and no others, and for one that can
    /// let go of them, `en`, the bits it does drive.
    fn write_driver(&self, o: &mut String, d: usize) -> std::fmt::Result {
        let h = self.h;
        let n = h.driver_net[d] as usize;
        if self.constant[d].is_some() {
            return Ok(());
        }
        let (bits, sure) = (h.driver_mask[d], h.driver_sure[d]);
        writeln!(o, "    #[inline(always)]")?;
        writeln!(
            o,
            "    fn d{d}(&mut self, w: &mut Wake, v: u64{}) {{",
            if sure { "" } else { ", en: u64" }
        )?;
        if !sure {
            writeln!(o, "        let en = en & {bits:#x};\n        let v = v & en;")?;
        }
        if self.kept[d] {
            if sure {
                writeln!(o, "        if v == self.dv[{d}] {{\n            return;\n        }}")?;
                writeln!(o, "        self.dv[{d}] = v;")?;
            } else {
                writeln!(
                    o,
                    "        if v == self.dv[{d}] && en == self.de[{d}] {{\n            return;\n        }}"
                )?;
                writeln!(o, "        self.dv[{d}] = v;\n        self.de[{d}] = en;")?;
            }
            // The bus taps and contacts on the net, but for their own drivers.
            let (s, e) = h.watcher_ranges[n];
            for &(code, own) in &h.watchers[s as usize..e as usize] {
                if d as u32 != own && d as u32 != own + 1 {
                    let (word, bit) = self.wakes(code);
                    writeln!(o, "        {word} |= {bit:#x};")?;
                }
            }
        }
        let (new, en) = self.resolution(bits, Some(d), &self.others[d]);
        writeln!(o, "        let new = {new};")?;
        self.write_change(o, n, bits, &en)
    }

    /// The end of a function that worked out `new`, the bits `bits` of net
    /// `n`, of which `en` are driven: has the net change.
    fn write_change(&self, o: &mut String, n: usize, bits: u64, en: &str) -> std::fmt::Result {
        let floats = self.floats[n];
        let keep = self.h.masks[n] & !bits;
        let v = if keep == 0 { "new".to_string() } else { format!("(self.v[{n}] & {keep:#x}) | new") };
        if floats == 0 {
            return writeln!(o, "        self.n{n}(w, {v});\n    }}\n");
        }
        let f = if floats & bits == 0 {
            format!("self.f[{n}]")
        } else if keep == 0 {
            format!("!({en}) & {bits:#x}")
        } else {
            format!("(self.f[{n}] & {keep:#x}) | (!({en}) & {bits:#x})")
        };
        writeln!(o, "        let floating = {f};")?;
        writeln!(o, "        self.n{n}(w, {v}, floating);\n    }}\n")
    }

    /// What the drivers of the bits `bits` of a net make of them, as code:
    /// their values, and which of them any drives. Driver `own`, if it is
    /// one, drives `v` and `en`, and `others` what is kept of them, or what
    /// they always do.
    fn resolution(&self, bits: u64, own: Option<usize>, others: &[u32]) -> (String, String) {
        let h = self.h;
        // (Values, enabled bits) of the strong and of the weak, each as
        // terms and the bits that never change.
        let mut sides = [(Vec::new(), 0u64, Vec::new(), 0u64), (Vec::new(), 0, Vec::new(), 0)];
        for e in own.into_iter().chain(others.iter().map(|&e| e as usize)) {
            let (values, fixed, enables, always) = &mut sides[h.driver_weak[e] as usize];
            let of = h.driver_mask[e];
            // A driver of other bits too.
            let within = |x: String| if of & !bits == 0 { x } else { format!("({x} & {bits:#x})") };
            match self.constant[e] {
                Some(v) => *fixed |= v & bits,
                None if own == Some(e) => values.push("v".to_string()),
                None => values.push(within(format!("self.dv[{e}]"))),
            }
            if h.driver_sure[e] {
                *always |= of & bits;
            } else if own == Some(e) {
                enables.push("en".to_string());
            } else {
                enables.push(within(format!("self.de[{e}]")));
            }
        }
        let [(strong, strong_fixed, strong_en, strong_always), (weak, weak_fixed, weak_en, weak_always)] =
            sides;
        let alone = weak.is_empty() && weak_fixed == 0;
        let mut v = or(&strong, strong_fixed);
        if !alone && strong_always != bits {
            v = format!("{v} | (({}) & !({}))", or(&weak, weak_fixed), or(&strong_en, strong_always));
        }
        let enables: Vec<String> = strong_en.into_iter().chain(weak_en).collect();
        (v, or(&enables, strong_always | weak_always))
    }

    /// Net `n`: what a change of it updates and wakes.
    fn write_net(&self, o: &mut String, n: usize) -> std::fmt::Result {
        let h = self.h;
        if self.fixed[n] {
            return Ok(());
        }
        let m = h.masks[n];
        let floats = self.floats[n] != 0;
        writeln!(o, "    /// {}\n    #[inline(always)]", comment(&h.word_names[n]))?;
        writeln!(
            o,
            "    fn n{n}(&mut self, w: &mut Wake, v: u64{}) {{",
            if floats { ", f: u64" } else { "" }
        )?;
        let f = if floats { format!(" | (f ^ self.f[{n}])") } else { String::new() };
        writeln!(o, "        let new = (v ^ self.v[{n}]){f};")?;
        writeln!(o, "        if new == 0 {{\n            return;\n        }}")?;
        writeln!(o, "        self.v[{n}] = v;")?;
        if floats {
            writeln!(o, "        self.f[{n}] = f;")?;
        }
        // What to wake or note, by the bits it reads, as (word, bits): to
        // set for a change, for a clock's rise, for its fall, for a fall to
        // 0 and for one to floating, if they differ; and to clear for a
        // fall.
        #[derive(Default)]
        struct Wakes {
            change: Vec<(String, u64)>,
            rise: Vec<(String, u64)>,
            fall: Vec<(String, u64)>,
            idle_fall: Vec<(String, u64)>,
            let_go: Vec<(String, u64)>,
            forget: Vec<(String, u64)>,
        }
        fn add(list: &mut Vec<(String, u64)>, (word, bit): (String, u64)) {
            match list.iter_mut().find(|(w, _)| *w == word) {
                Some((_, bits)) => *bits |= bit,
                None => list.push((word, bit)),
            }
        }
        let mut wakes: Vec<(u64, Wakes)> = Vec::new();
        let (s, e) = h.reader_ranges[n];
        for &Reader { code, bits: read, care } in &h.net_readers[s as usize..e as usize] {
            let at = match wakes.iter().position(|(of, _)| *of == read) {
                Some(at) => at,
                None => {
                    wakes.push((read, Wakes::default()));
                    wakes.len() - 1
                }
            };
            let to = &mut wakes[at].1;
            let (index, wake) = (code & INDEX, self.wakes(code));
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            if code & SEQUENTIAL == 0 || clock == 0 {
                let always = self.turns.is_none() || care == ALWAYS;
                add(&mut to.change, if always { wake } else { (wake.0, 0) });
                continue;
            }
            // An edge that changes nothing is noted without computing the
            // part.
            match code & (IDLE_FALL | IDLE_RISE) {
                IDLE_FALL => {
                    add(&mut to.rise, wake.clone());
                    add(&mut to.idle_fall, self.notes(self.idles[&(index, clock - 1)]));
                    add(&mut to.let_go, wake);
                }
                IDLE_RISE => {
                    add(&mut to.fall, wake);
                    add(&mut to.rise, self.notes(self.idles[&(index, clock - 1)]));
                }
                _ => {
                    let risen = bit('r', self.rises[&(index, clock - 1)]);
                    add(&mut to.rise, wake);
                    add(&mut to.rise, risen.clone());
                    // With delays, a rise is seen to at once.
                    if self.turns.is_none() {
                        add(&mut to.forget, risen);
                    }
                }
            }
        }
        for (read, to) in wakes {
            let pad = if read == m { "        " } else { "            " };
            if read != m {
                writeln!(o, "        if new & {read:#x} != 0 {{")?;
            }
            for (word, bits) in &to.change {
                // Those that read it, and those for which it now matters.
                let heard = self
                    .turns
                    .as_ref()
                    .and_then(|turns| turns.heard(n, read, word.strip_prefix("w.g")?.parse().ok()?));
                match heard {
                    Some(heard) if *bits == 0 => writeln!(o, "{pad}{word} |= {heard};")?,
                    Some(heard) => writeln!(o, "{pad}{word} |= {bits:#x} | {heard};")?,
                    None => writeln!(o, "{pad}{word} |= {bits:#x};")?,
                }
            }
            if !to.rise.is_empty() {
                writeln!(o, "{pad}if v & {read:#x} != 0 {{")?;
                for (word, bits) in &to.rise {
                    writeln!(o, "{pad}    {word} |= {bits:#x};")?;
                }
                writeln!(o, "{pad}}} else {{")?;
                let set = |list: &[(String, u64)]| -> String {
                    list.iter().map(|(word, bits)| format!("{word} |= {bits:#x}; ")).collect()
                };
                if !to.fall.is_empty() {
                    writeln!(o, "{pad}    {}", set(&to.fall))?;
                }
                if !to.idle_fall.is_empty() && floats {
                    let (idle, wake) = (set(&to.idle_fall), set(&to.let_go));
                    writeln!(o, "{pad}    if f & {read:#x} == 0 {{ {idle}}} else {{ {wake}}}")?;
                } else if !to.idle_fall.is_empty() {
                    writeln!(o, "{pad}    {}", set(&to.idle_fall))?;
                }
                for (word, bits) in &to.forget {
                    writeln!(o, "{pad}    {word} &= !{bits:#x};")?;
                }
                writeln!(o, "{pad}}}")?;
            }
            if read != m {
                writeln!(o, "        }}")?;
            }
        }
        writeln!(o, "    }}\n")
    }
}
