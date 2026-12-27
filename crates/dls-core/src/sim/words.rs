//! Parts that take their pins as the bits of two words, one of inputs and
//! one of outputs ([`Component::word_pins`]), such as the 7400-series
//! chips.
//!
//! A chip's pins are one bit wide each, but most of them go together: the
//! eight outputs of a register, or the eight wires of a data bus with eight
//! chips on them. So that such a chip costs what a part with a few wide
//! pins does:
//!
//! * The one-bit nets that the same chips drive are **bundled**
//!   ([`bundle_nets`]): kept as the bits of one net. Each of them is worked
//!   out from it only where something needs it on its own, as nets joined
//!   by a bus tap are.
//! * A chip's word of inputs is kept up to date as nets change, a run of
//!   bits at a time ([`Input`]), so that it is ready when the chip is
//!   evaluated. The chip says which bits matter until then
//!   ([`WordIo::care`]): a disabled bus driver need not follow its inputs.
//! * All the bits of its outputs that change at the same time are one
//!   event. Each still has its own timing: a bit that changes takes back
//!   that bit's change that has not come yet, and no other's ([`Port`]).

use super::*;
use crate::component::{WordIo, WordPins};

/// The parts that take their pins as words, and what they do with them.
#[derive(Clone, Default)]
pub(super) struct Words {
    /// Each part's port, or `NONE`; empty if no part has one.
    port_of: Vec<u32>,
    ports: Vec<Port>,
    /// For each net, the range of `inputs` that are bits of it.
    inputs_of: Vec<(u32, u32)>,
    inputs: Vec<Input>,
    /// Bits that a port reads only when a clock rises.
    samples: Vec<Input>,
    outputs: Vec<Output>,
    /// The ports to evaluate in this delta.
    queue: Vec<u32>,
}

/// One part's words.
#[derive(Clone)]
struct Port {
    io: WordIo,
    /// It is in the queue, and not only for a clock's rise.
    queued: bool,
    woken: bool,
    part: u32,
    /// The clocks whose level is not known, and those that have had one.
    unknown: u64,
    seen: u64,
    /// The inputs that wake it, and those read only when a clock rises.
    wakes: u64,
    sampled: u64,
    /// See [`WordPins::idle`].
    idle: [(u64, u64); IDLE_MAX],
    /// The planes (see [`Value`]) of what it drives once every change on
    /// its way has come, and of what it drives now.
    scheduled: (u64, u64),
    applied: (u64, u64),
    /// The changes on their way, the next one first: when it comes, and the
    /// bits that then change to what `scheduled` has. A bit is in one of
    /// them at most.
    pending: Vec<(Time, u64)>,
    delay: Time,
    /// Ranges of [`Words::samples`] and [`Words::outputs`].
    samples: (u32, u32),
    outputs: (u32, u32),
}

/// Bits in a row, in one word and in another, in the same order or the
/// other way round.
#[derive(Clone, Copy)]
struct Run {
    /// The first bit in the word they are taken from, and how many there
    /// are, as a mask from bit 0.
    from: u32,
    low: u64,
    /// `1` at the first bit in the word they go to; or, for one bit that
    /// goes to several, at each of them.
    to: u64,
    back: bool,
}

/// A run of bits of a net that a part has among its inputs.
#[derive(Clone, Copy)]
struct Input {
    port: u32,
    net: u32,
    run: Run,
    /// The bits as those of the net, and as those of the part's word.
    bits: u64,
    field: u64,
    /// A clock, one bit: the part is only told that it rises.
    clock: bool,
    /// Being let go is a clock's rise too ([`WordPins::open_high`]): as
    /// `bits`, or nothing.
    open: u64,
}

/// A run of bits of a part's outputs that one driver drives.
#[derive(Clone, Copy)]
struct Output {
    driver: u32,
    net: u32,
    run: Run,
    width: u32,
    /// The driver alone drives all of the net, strongly: the net is what
    /// it drives.
    alone: bool,
}

/// How many pairs [`WordPins::idle`] may have.
const IDLE_MAX: usize = 3;
/// A pair of it that is never so: no input is the 64th bit.
const NEVER: (u64, u64) = (1 << 63, 1 << 63);

/// The `width` low bits.
fn low(width: u32) -> u64 {
    !0 >> (64 - width)
}

impl Run {
    /// The run's bits of `word`, where they go.
    #[inline(always)]
    fn take(&self, word: u64) -> u64 {
        let bits = word >> self.from & self.low;
        let bits = if self.back { bits.reverse_bits() >> self.low.leading_zeros() } else { bits };
        bits.wrapping_mul(self.to)
    }
}

impl Port {
    /// Puts the bits `field` of the planes `val` and `mask` among the
    /// inputs, and gives those that are not as they were.
    #[inline(always)]
    fn put(&mut self, field: u64, val: u64, mask: u64) -> u64 {
        let (v, m) = ((self.io.val ^ val) & field, (self.io.mask ^ mask) & field);
        self.io.val ^= v;
        self.io.mask ^= m;
        v | m
    }

    /// True if a clock's rise does nothing, as things are.
    #[inline(always)]
    fn is_idle(&self) -> bool {
        self.idle.iter().any(|&(of, are)| ((self.io.val ^ are) | self.io.mask) & of == 0)
    }

    /// Notes the level of a clock, `input`, that is unknown or was; `low`
    /// says that it was 0. Returns whether it rose, or may have.
    #[cold]
    #[inline(never)]
    fn clock_level(&mut self, input: &Input, level: Logic, low: bool) -> bool {
        let field = input.field;
        // A TTL input that nothing drives reads high.
        let level = if level == Logic::Z && input.open != 0 { Logic::One } else { level };
        let was_unknown = self.unknown & field != 0;
        let mut rose = false;
        if level.is_known() {
            if level == Logic::One && low {
                self.io.rose |= field;
                rose = true;
            } else if level == Logic::One && was_unknown && self.seen & field != 0 {
                self.io.unsure |= field;
                rose = true;
            }
            self.unknown &= !field;
            self.seen |= field;
        } else {
            if low {
                self.io.unsure |= field;
                rose = true;
            }
            self.unknown |= field;
            // It had a level, unless it never was known.
            if !was_unknown {
                self.seen |= field;
            }
        }
        rose
    }

    /// Takes the next change on its way, which comes now: the bits that
    /// change.
    #[inline(always)]
    fn next_change(&mut self, now: Time) -> u64 {
        let (at, bits) =
            if self.pending.len() == 1 { self.pending.pop().unwrap() } else { self.pending.remove(0) };
        debug_assert_eq!(at, now);
        self.applied.0 ^= (self.applied.0 ^ self.scheduled.0) & bits;
        self.applied.1 ^= (self.applied.1 ^ self.scheduled.1) & bits;
        bits
    }
}

impl Words {
    /// The port of part `part`, if it takes words.
    pub(super) fn port(&self, part: u32) -> Option<u32> {
        self.port_of.get(part as usize).copied().filter(|&p| p != NONE)
    }

    /// True if no part takes words.
    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        self.ports.is_empty()
    }

    /// Has `port` evaluated in this delta, whatever has changed.
    pub(super) fn wake(&mut self, port: u32) {
        let p = &mut self.ports[port as usize];
        p.woken = true;
        if !p.queued {
            p.queued = true;
            self.queue.push(port);
        }
    }
}

impl Scheduler {
    /// Has port `port` drive what its part has worked out, after its delay.
    #[inline(always)]
    fn drive_word(&mut self, port: u32) {
        let p = &mut self.words.ports[port as usize];
        let (val, mask) = (p.io.out, p.io.off);
        let changed = (val ^ p.scheduled.0) | (mask ^ p.scheduled.1);
        if changed == 0 {
            return; // already heading there
        }
        // A bit's change that has not come yet is taken back: a pulse
        // shorter than the delay is swallowed.
        for (_, bits) in &mut p.pending {
            *bits &= !changed;
        }
        p.scheduled = (val, mask);
        let start = changed & ((val ^ p.applied.0) | (mask ^ p.applied.1));
        if start == 0 {
            return;
        }
        let time = self.now + p.delay;
        if let Some((at, bits)) = p.pending.last_mut()
            && *at == time
        {
            *bits |= start;
            return;
        }
        p.pending.push((time, start));
        self.push(time, EventKind::Word { port });
    }

    /// True if port `port` has a change on its way that has not been taken
    /// back.
    pub(super) fn word_pending(&self, port: u32) -> bool {
        self.words.ports[port as usize].pending.iter().any(|&(_, bits)| bits != 0)
    }
}

impl Simulator {
    /// The next change on its way from port `port` has come.
    #[inline(never)]
    pub(super) fn apply_word<O: Observer + ?Sized>(
        &mut self,
        port: u32,
        t: Time,
        obs: &mut O,
    ) -> Result<(), SimError> {
        let p = &mut self.sched.words.ports[port as usize];
        let bits = p.next_change(t);
        if bits == 0 {
            return Ok(());
        }
        let ((val, mask), (a, b)) = (p.applied, p.outputs);
        for i in a..b {
            let o = self.sched.words.outputs[i as usize];
            let moved = o.run.take(bits);
            if moved == 0 {
                continue;
            }
            let (val, mask) = (o.run.take(val), o.run.take(mask));
            let n = o.net as usize;
            if o.alone {
                let value = &mut self.nets[n].value;
                let (v, m) = value.to_planes_u64().expect("a word's net is narrow");
                value.copy_from(&Value::from_planes_u64(o.width, val, mask));
                let mut derived = std::mem::take(&mut self.dirty_derived);
                let done =
                    self.net_changed::<true, O>(n, moved, !(v | m) & (val | mask), t, obs, &mut derived);
                self.dirty_derived = derived;
                done?;
                continue;
            }
            let value = Value::from_planes_u64(o.width, val, mask);
            let driver = &mut self.sched.drivers[o.driver as usize];
            if driver.tally == NONE {
                driver.value.copy_from(&value);
            } else {
                self.sched.retally(o.driver as usize, value);
            }
            let net = &mut self.nets[n];
            if !net.dirty {
                net.dirty = true;
                self.dirty.push(o.net);
            }
        }
        Ok(())
    }

    /// Net `n`, with bits that are parts' inputs, has changed in the bits
    /// `changed`, of which `rises` were 0.
    #[inline(never)]
    pub(super) fn change_inputs(&mut self, n: usize, changed: u64, rises: u64) {
        let (val, mask) = self.nets[n].value.to_planes_u64().expect("words are of narrow nets");
        let words = &mut self.sched.words;
        let (a, b) = words.inputs_of[n];
        for input in &words.inputs[a as usize..b as usize] {
            if input.bits & changed == 0 {
                continue;
            }
            let p = &mut words.ports[input.port as usize];
            if input.clock {
                // Its level is unknown, or was.
                if input.bits & mask != 0 || p.unknown & input.field != 0 {
                    let level = Logic::from_planes(input.bits & val != 0, input.bits & mask != 0);
                    if !p.clock_level(input, level, input.bits & rises != 0) {
                        continue;
                    }
                } else if input.bits & rises & (val | input.open) == 0 {
                    self.stats.falls_skipped += 1;
                    continue;
                } else {
                    p.io.rose |= input.field;
                }
            } else {
                let moved = p.put(input.field, input.run.take(val), input.run.take(mask));
                if moved & p.io.care == 0 {
                    continue;
                }
                p.woken = true;
            }
            if !p.queued {
                p.queued = true;
                words.queue.push(input.port);
            }
        }
    }

    /// Evaluates the queued ports.
    #[inline(never)]
    pub(super) fn evaluate_words(&mut self) {
        for i in 0..self.sched.words.queue.len() {
            let port = self.sched.words.queue[i];
            self.evaluate_word(port);
        }
        self.sched.words.queue.clear();
    }

    #[inline(always)]
    fn evaluate_word(&mut self, port: u32) {
        let words = &mut self.sched.words;
        let p = &mut words.ports[port as usize];
        p.queued = false;
        let woken = std::mem::take(&mut p.woken);
        if p.io.rose | p.io.unsure != 0 {
            if !woken && p.is_idle() {
                (p.io.rose, p.io.unsure) = (0, 0);
                self.stats.falls_skipped += 1;
                return;
            }
            for s in &words.samples[p.samples.0 as usize..p.samples.1 as usize] {
                let value = &self.nets[s.net as usize].value;
                let (val, mask) = value.to_planes_u64().expect("words are of narrow nets");
                p.put(s.field, s.run.take(val), s.run.take(mask));
            }
        }
        self.stats.evaluations += 1;
        self.components[p.part as usize].evaluate_word(&mut p.io);
        (p.io.rose, p.io.unsure) = (0, 0);
        p.io.care &= p.wakes;
        // What was sampled does not matter any more, known or not.
        p.io.mask &= !p.sampled;
        self.sched.drive_word(port);
    }

    /// The nets that port `port` has a change on its way to.
    pub(super) fn moving_nets(&self, port: u32) -> Vec<u32> {
        let words = &self.sched.words;
        let p = &words.ports[port as usize];
        let bits = p.pending.iter().fold(0, |all, &(_, bits)| all | bits);
        let mut nets = Vec::new();
        for o in &words.outputs[p.outputs.0 as usize..p.outputs.1 as usize] {
            let moving = o.run.take(bits);
            match (o.net as usize).checked_sub(self.first_bundle) {
                Some(bundle) => {
                    let of = self.bundles[bundle].iter().enumerate();
                    nets.extend(of.filter(|&(bit, _)| moving >> bit & 1 == 1).map(|(_, &net)| net));
                }
                None if moving != 0 => nets.push(o.net),
                None => {}
            }
        }
        nets
    }

    /// Evaluates every part that takes words for the first time.
    pub(super) fn init_words(&mut self) {
        let words = &mut self.sched.words;
        for input in words.inputs.iter().filter(|i| !i.clock) {
            let value = &self.nets[input.net as usize].value;
            let (val, mask) = value.to_planes_u64().expect("words are of narrow nets");
            words.ports[input.port as usize].put(input.field, input.run.take(val), input.run.take(mask));
        }
        for input in words.inputs.iter().filter(|i| i.clock) {
            let value = &self.nets[input.net as usize].value;
            let (val, mask) = value.to_planes_u64().expect("words are of narrow nets");
            let level = Logic::from_planes(input.bits & val != 0, input.bits & mask != 0);
            // The first level is no edge.
            words.ports[input.port as usize].clock_level(input, level, false);
        }
        for port in 0..words.ports.len() as u32 {
            self.evaluate_word(port);
        }
    }
}

/// A part that takes words, while the simulator is built.
pub(super) struct WordPart {
    pub(super) part: u32,
    pub(super) pins: WordPins,
    /// The pins, a bit for each, that do not wake it.
    pub(super) sampled: u64,
    pub(super) delay: Time,
}

/// `component`, part `part` with `pins`, as one that takes words, if it
/// does and can: only one-bit pins with strong drivers, and one delay for
/// every output.
pub(super) fn word_part(
    part: u32,
    component: &dyn Component,
    pins: &[PinSpec],
    delay: &Delay,
) -> Option<WordPart> {
    let plain = |p: &PinSpec| p.width == 1 && p.dir != PinDir::Pass && p.strength == Strength::Strong;
    if delay.rise != delay.fall || delay.mode != DelayMode::Inertial || !pins.iter().all(plain) {
        return None;
    }
    let words = component.word_pins()?;
    let named = |list: &[(usize, u32)], wanted: fn(&PinSpec) -> bool| {
        let mut of: Vec<usize> = list.iter().map(|&(pin, _)| pin).collect();
        of.sort_unstable();
        of.into_iter().eq((0..pins.len()).filter(|&i| wanted(&pins[i]))) && list.iter().all(|&(_, b)| b < 63)
    };
    assert!(
        named(&words.inputs, PinSpec::is_input) && named(&words.outputs, PinSpec::is_output),
        "{} names its pins' bits wrongly",
        component.type_name()
    );
    assert!(words.idle.len() <= IDLE_MAX, "{} is idle in too many ways", component.type_name());
    let sampled = pins.iter().enumerate().filter(|(_, p)| p.sampled).fold(0, |m, (i, _)| m | 1 << i);
    Some(WordPart { part, pins: words, sampled, delay: delay.rise })
}

/// Bundles the one-bit nets that the same parts of `words` drive: adds a
/// net for each bundle, which every driver of its nets then drives at its
/// bit, and says so in `joined` as for nets joined by bus taps. Returns the
/// nets of each bundle, by bit. Nets with a switch contact on them are left
/// alone, as a part with one works out what the others on its own net
/// drive.
pub(super) fn bundle_nets(
    words: &[WordPart],
    parts: &[PartState],
    (pin_nets, pin_drivers): (&[u32], &[u32]),
    pass_pairs: &[(u32, u32)],
    joined: &mut JoinedNets,
    (net_names, net_widths, net_private): (&mut Vec<String>, &mut Vec<u32>, &mut Vec<bool>),
    drivers: &mut [Driver],
) -> Vec<Vec<u32>> {
    let mut left_out = vec![false; net_names.len()];
    for net in joined.nets.iter().map(|&(net, _)| net).chain(pass_pairs.iter().map(|&(net, _)| net)) {
        left_out[net as usize] = true;
    }
    // Each net's drivers of a word, as (part, bit), in part order.
    let mut driven: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    for w in words {
        let first = parts[w.part as usize].pins.0 as usize;
        for &(pin, bit) in &w.pins.outputs {
            debug_assert_ne!(pin_drivers[first + pin], NONE);
            let net = pin_nets[first + pin];
            if !left_out[net as usize] {
                driven.entry(net).or_default().push((w.part, bit));
            }
        }
    }
    let mut together: BTreeMap<Vec<u32>, Vec<(u32, u32)>> = BTreeMap::new();
    for (&net, by) in &driven {
        let mut key: Vec<u32> = by.iter().map(|&(part, _)| part).collect();
        key.dedup();
        together.entry(key).or_default().push((by[0].1, net));
    }
    let mut place = vec![(NONE, 0); net_names.len()];
    let mut bundles = Vec::new();
    for mut members in together.into_values().filter(|m| m.len() > 1) {
        members.sort_unstable();
        let bundle = net_names.len() as u32;
        net_names.push(net_names[members[0].1 as usize].clone());
        net_widths.push(members.len() as u32);
        net_private.push(true);
        for (bit, &(_, net)) in members.iter().enumerate() {
            place[net as usize] = (bundle, bit as u32);
            joined.nets.push((net, vec![Piece { net: bundle, lo: bit as u32, width: 1 }]));
        }
        bundles.push(members.into_iter().map(|(_, net)| net).collect());
    }
    for driver in drivers.iter_mut() {
        if let Some(&(bundle, bit)) = place.get(driver.net as usize)
            && bundle != NONE
        {
            (driver.net, driver.lo) = (bundle, bit);
        }
    }
    bundles
}

/// Bits of a word that are bits in a row of a net.
struct Bits {
    net: u32,
    /// The first bit of the word, and how many there are.
    first: u32,
    width: u32,
    /// The lowest bit of the net.
    lo: u32,
    back: bool,
    /// All of them are one bit of the net.
    fan: bool,
}

/// The runs that `bits`, as (bit of the word, net, bit of the net) in word
/// order, are in.
fn runs_of(bits: &[(u32, u32, u32)], fans: bool) -> Vec<Bits> {
    let mut out: Vec<Bits> = Vec::new();
    for &(bit, net, at) in bits {
        if let Some(run) = out.last_mut()
            && run.net == net
            && bit == run.first + run.width
        {
            let single = run.width == 1;
            if !run.back && !run.fan && at == run.lo + run.width {
                run.width += 1;
                continue;
            }
            if (single || run.back) && !run.fan && at + 1 == run.lo {
                (run.back, run.lo, run.width) = (true, at, run.width + 1);
                continue;
            }
            if fans && (single || run.fan) && at == run.lo {
                (run.fan, run.width) = (true, run.width + 1);
                continue;
            }
        }
        out.push(Bits { net, first: bit, width: 1, lo: at, back: false, fan: false });
    }
    out
}

impl Words {
    /// Gives each of `words` a port, with a driver for each run of its
    /// outputs in the place of one for each pin: marks the others `idle`.
    /// `claim` is told, for each driver, the bits of it that are each pin's
    /// own net.
    pub(super) fn new(
        words: &[WordPart],
        parts: &[PartState],
        (pin_nets, pin_drivers): (&[u32], &[u32]),
        drivers: &mut [Driver],
        idle: &mut [bool],
        mut claim: impl FnMut(u32, Vec<(u32, u64)>),
    ) -> Words {
        if words.is_empty() {
            return Words::default();
        }
        let mut all = Words { port_of: vec![NONE; parts.len()], ..Words::default() };
        for w in words {
            let first = parts[w.part as usize].pins.0 as usize;
            // Each output's bit, net, bit of the net, and pin.
            let mut pins: Vec<(u32, u32, u32, usize)> = w
                .pins
                .outputs
                .iter()
                .map(|&(pin, bit)| {
                    let d = &drivers[pin_drivers[first + pin] as usize];
                    debug_assert_eq!(d.lo & IN_RUNS, 0, "one bit is in one run");
                    (bit, d.net, d.lo, first + pin)
                })
                .collect();
            pins.sort_unstable();
            let bits: Vec<(u32, u32, u32)> = pins.iter().map(|&(bit, net, at, _)| (bit, net, at)).collect();
            let start = all.outputs.len() as u32;
            for run in runs_of(&bits, false) {
                // The run's drivers, the one of the net's lowest bit first.
                let in_run = |p: &&(u32, u32, u32, usize)| (run.first..run.first + run.width).contains(&p.0);
                let mut of: Vec<usize> = pins.iter().filter(in_run).map(|p| p.3).collect();
                if run.back {
                    of.reverse();
                }
                let driver = pin_drivers[of[0]];
                claim(driver, of.iter().enumerate().map(|(i, &pin)| (pin_nets[pin], 1 << i)).collect());
                for &pin in &of[1..] {
                    idle[pin_drivers[pin] as usize] = true;
                }
                let d = &mut drivers[driver as usize];
                debug_assert_eq!((d.net, d.lo), (run.net, run.lo));
                (d.value, d.scheduled) = (Value::x(run.width), Value::x(run.width));
                all.outputs.push(Output {
                    driver,
                    net: run.net,
                    run: Run { from: run.first, low: low(run.width), to: 1, back: run.back },
                    width: run.width,
                    alone: false,
                });
            }
            let x = bits.iter().fold(0, |x, &(bit, _, _)| x | 1 << bit);
            let mut idle = [NEVER; IDLE_MAX];
            idle[..w.pins.idle.len()].copy_from_slice(&w.pins.idle);
            all.port_of[w.part as usize] = all.ports.len() as u32;
            all.ports.push(Port {
                io: WordIo { val: 0, mask: 0, rose: 0, unsure: 0, out: x, off: x, care: !0 },
                queued: false,
                woken: false,
                part: w.part,
                unknown: w.pins.clocks,
                seen: 0,
                wakes: 0,
                sampled: 0,
                idle,
                scheduled: (x, x),
                applied: (x, x),
                pending: Vec::with_capacity(4),
                delay: w.delay,
                samples: (0, 0),
                outputs: (start, all.outputs.len() as u32),
            });
        }
        all
    }

    /// Marks the outputs whose nets no other driver is on.
    pub(super) fn find_alone(&mut self, alone: impl Fn(u32) -> bool) {
        for o in &mut self.outputs {
            o.alone = alone(o.driver);
        }
    }

    /// Connects the inputs of `word`, as (bit of the word, net, bit of the
    /// net), each with whether it wakes the part.
    pub(super) fn connect(&mut self, word: &WordPart, inputs: &[(u32, u32, u32, bool)]) {
        let port = self.port_of[word.part as usize];
        let has = |bits: u64, bit: u32| bits >> bit & 1 == 1;
        // What decides whether a rise is idle has to be known before it.
        let decides = word.pins.idle.iter().fold(0, |bits, &(of, _)| bits | of);
        let (mut clocks, mut levels, mut samples) = (Vec::new(), Vec::new(), Vec::new());
        for &(bit, net, at, wakes) in inputs {
            let list = if has(word.pins.clocks, bit) {
                &mut clocks
            } else if wakes || has(decides, bit) {
                &mut levels
            } else {
                &mut samples
            };
            list.push((bit, net, at));
        }
        self.inputs.extend(clocks.into_iter().map(|(bit, net, at)| Input {
            port,
            net,
            run: Run { from: at, low: 1, to: 1 << bit, back: false },
            bits: 1 << at,
            field: 1 << bit,
            clock: true,
            open: if word.pins.open_high { 1 << at } else { 0 },
        }));
        let runs = |mut bits: Vec<(u32, u32, u32)>| {
            bits.sort_unstable();
            runs_of(&bits, true).into_iter().map(move |run| {
                let field = low(run.width) << run.first;
                let (low, to) = if run.fan { (1, field) } else { (low(run.width), 1 << run.first) };
                Input {
                    port,
                    net: run.net,
                    run: Run { from: run.lo, low, to, back: run.back },
                    bits: low << run.lo,
                    field,
                    clock: false,
                    open: 0,
                }
            })
        };
        self.inputs.extend(runs(levels));
        let start = self.samples.len() as u32;
        self.samples.extend(runs(samples));
        let p = &mut self.ports[port as usize];
        p.samples = (start, self.samples.len() as u32);
        p.sampled = self.samples[start as usize..].iter().fold(0, |bits, s| bits | s.field);
        p.wakes = inputs.iter().filter(|i| i.3).fold(0, |bits, i| bits | 1 << i.0);
    }

    /// Sorts the inputs by net, once all are connected; returns whether
    /// each net has any.
    pub(super) fn sort_inputs(&mut self, net_count: usize) -> Vec<bool> {
        if self.ports.is_empty() {
            return vec![false; net_count];
        }
        let pairs: Vec<(u32, u32)> = self.inputs.iter().enumerate().map(|(i, x)| (x.net, i as u32)).collect();
        let (ranges, order) = group_by_net(net_count, &pairs);
        self.inputs = order.iter().map(|&i| self.inputs[i as usize]).collect();
        self.inputs_of = ranges;
        self.inputs_of.iter().map(|&(a, b)| a != b).collect()
    }
}
