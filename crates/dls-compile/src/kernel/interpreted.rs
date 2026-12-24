//! The kernel run without generated code: what each part does is looked
//! up as it runs. It is what [`emit_code`](super::emit_code)'s programs are
//! checked against.

use std::collections::BTreeMap;

use super::profile::Profile;
use super::*;

/// No generated code: the state in vectors, and everything computed by
/// going through the circuit's tables.
pub struct Interpreted {
    /// Each net's value, and its bits that nothing drives (read as 0).
    values: Vec<u64>,
    floating: Vec<u64>,
    /// Each driver's value and enabled bits.
    driver_value: Vec<u64>,
    driver_enable: Vec<u64>,
    /// Combinational parts to compute, by rank.
    dirty: Vec<u64>,
    /// Sequential parts to compute, once each.
    queued: Vec<u32>,
    in_queue: Vec<bool>,
    /// Each part's clock pins as they were when it was last computed: a
    /// DIP chip's inputs by pin number, another part's clocks by pin + 1.
    /// A clock that falls is noted here without computing the part (see
    /// [`Component::rising_clocks`]).
    seen: Vec<u64>,
    /// Each DIP part's input pins as they are, kept up to date as nets
    /// change.
    dip_now: Vec<u64>,
    /// Drives made in a step, applied at its end.
    pending: Vec<Drive>,
    /// Sequential parts' drives, waiting for the gates to settle, by
    /// driver: a part computed twice before then drives what it came to.
    later: BTreeMap<u32, (u64, u64)>,
    /// What it did, if that is to be counted.
    pub(super) profile: Option<Profile>,
}

impl Interpreted {
    pub(super) fn new(host: &Host) -> Interpreted {
        let (nets, drivers, parts) = (host.masks.len(), host.driver_net.len(), host.parts.len());
        Interpreted {
            values: vec![0; nets],
            floating: vec![0; nets],
            driver_value: vec![0; drivers],
            driver_enable: vec![0; drivers],
            dirty: vec![0; host.order.len().div_ceil(64)],
            queued: Vec::new(),
            in_queue: vec![false; parts],
            seen: vec![0; parts],
            dip_now: vec![0; parts],
            pending: Vec::new(),
            later: BTreeMap::new(),
            profile: None,
        }
    }

    /// Notes the levels part `p`'s clocks are at, as if it had been
    /// computed with them.
    fn note_clocks(&mut self, host: &Host, p: usize) {
        self.seen[p] = match &host.parts[p].body {
            Body::Dip { .. } => self.dip_now[p],
            _ => self.clocks(host, p),
        };
    }

    /// The levels of part `p`'s clocks, by pin + 1.
    fn clocks(&self, host: &Host, p: usize) -> u64 {
        let part = &host.parts[p];
        let level = |pin: usize| {
            from_word::<true>(self.values[part.nets[pin] as usize], part.shifts[pin], &host.slots) & 1
        };
        (0..63).filter(|pin| part.clocks >> pin & 1 == 1).fold(0, |m, pin| m | level(pin) << (pin + 1))
    }

    /// The value net `n` resolves to from its drivers, and its floating
    /// bits.
    fn resolved(&self, host: &Host, n: usize) -> (u64, u64) {
        let (s, e) = host.driver_ranges[n];
        let (mut strong, mut strong_en, mut weak, mut weak_en) = (0u64, 0u64, 0u64, 0u64);
        for &d in &host.net_drivers[s as usize..e as usize] {
            let di = d as usize;
            let en = self.driver_enable[di] & host.driver_mask[di];
            let v = self.driver_value[di];
            if host.driver_weak[di] {
                weak |= v & en;
                weak_en |= en;
            } else {
                strong |= v & en;
                strong_en |= en;
            }
        }
        let m = host.masks[n];
        (((strong & strong_en) | (weak & weak_en & !strong_en)) & m, !strong_en & !weak_en & m)
    }

    /// Marks the part with wake code `code` to be computed.
    fn wake_code(&mut self, code: u32) {
        let i = (code & INDEX) as usize;
        if code & SEQUENTIAL == 0 {
            self.dirty[i / 64] |= 1 << (i % 64);
        } else if !self.in_queue[i] {
            self.in_queue[i] = true;
            self.queued.push(i as u32);
        }
    }

    /// Sets driver `d` and the net it drives, waking the net's readers if
    /// it changed.
    fn drive(&mut self, host: &Host, (d, value, enable): Drive) {
        let di = d as usize;
        // A bit that is let go has no value.
        let value = value & enable;
        if self.driver_value[di] == value && self.driver_enable[di] == enable {
            return;
        }
        self.driver_value[di] = value;
        self.driver_enable[di] = enable;
        let n = host.driver_net[di] as usize;
        let (s, e) = host.watcher_ranges[n];
        for &(code, own) in &host.watchers[s as usize..e as usize] {
            if d != own && d != own + 1 {
                self.wake_code(code);
            }
        }
        let (v, f) = self.resolved(host, n);
        let changed = (v ^ self.values[n]) | (f ^ self.floating[n]);
        if changed == 0 {
            return;
        }
        self.values[n] = v;
        self.floating[n] = f;
        self.update_dip_pins(host, n);
        let (s, e) = host.reader_ranges[n];
        for i in s as usize..e as usize {
            // Only the parts reading the bits that changed.
            let bits = host.reader_masks[i];
            if changed & bits == 0 {
                continue;
            }
            let code = host.net_readers[i];
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            if clock != 0 && v & bits == 0 {
                // A clock falling: the chip only notes it.
                self.seen[(code & INDEX) as usize] &= !(1 << clock);
                continue;
            }
            self.wake_code(code);
        }
    }

    /// Brings the DIP input pins on net `n` up to date. Floating bits
    /// read high on a TTL chip.
    fn update_dip_pins(&mut self, host: &Host, n: usize) {
        let (v, f) = (self.values[n], self.floating[n]);
        let (s, e) = host.dip_ranges[n];
        for &entry in &host.dip_pins[s as usize..e as usize] {
            let float = if entry & 1 == 1 { f } else { 0 };
            let (pin, bit) = (entry >> 1 & 0x7f, entry >> 8 & 0x3f);
            let word = &mut self.dip_now[(entry >> 16) as usize];
            *word = *word & !(1 << pin) | ((v | float) >> bit & 1) << pin;
        }
    }

    /// Counts the parts woken for the next step.
    fn count_step(&mut self, host: &Host) {
        let Some(profile) = &mut self.profile else { return };
        let mut parts = self.queued.clone();
        parts.sort_unstable();
        for (word, &bits) in self.dirty.iter().enumerate() {
            let ranks = (0..64).filter(|bit| bits >> bit & 1 == 1).map(|bit| word * 64 + bit);
            parts.extend(ranks.map(|rank| host.order[rank] & !HELD));
        }
        *profile.steps.entry(parts).or_default() += 1;
    }

    /// Notes that sequential part `p`, just computed, has something to drive
    /// once the gates are quiet, if generated code would have it drive: if
    /// that is new, or if the part's own code drove it (`driven`), new or
    /// not.
    fn count_drives(&mut self, host: &Host, p: u32, driven: bool, from: usize) {
        let Some(profile) = &mut self.profile else { return };
        let inline = matches!(host.parts[p as usize].body, Body::Bits { inline: Some(_), .. });
        let new = |&(d, v, en): &Drive| {
            let (d, bits) = (d as usize, host.driver_mask[d as usize]);
            v & en & bits != self.driver_value[d] || (en ^ self.driver_enable[d]) & bits != 0
        };
        if driven && !inline || self.pending[from..].iter().any(new) {
            profile.driving.insert(p);
        }
    }

    /// Computes part `p`. Its drives wait in `pending` if `hold`. True if it
    /// runs its own code, and drove something.
    fn compute(&mut self, host: &mut Host, p: u32, init: bool, hold: bool) -> bool {
        host.count(1);
        let pi = p as usize;
        let from = self.pending.len();
        // A part that runs its own code.
        if let Body::Bits { .. } | Body::Hosted { .. } | Body::Tap(_) = &host.parts[pi].body {
            let now = self.clocks(host, pi);
            let rose = (now & !self.seen[pi]) >> 1;
            self.seen[pi] = now;
            let nets = Nets {
                values: &self.values,
                floating: &self.floating,
                driver_value: &self.driver_value,
                driver_enable: &self.driver_enable,
            };
            let driven = host.compute(p, init, rose, nets, &mut self.pending);
            if !hold {
                self.drain(host, from);
            }
            return driven;
        }
        let part = &mut host.parts[pi];
        let slots = &host.slots;
        let input = |pin: usize| {
            from_word::<true>(self.values[part.nets[pin] as usize], part.shifts[pin], slots)
                & mask(part.widths[pin])
        };
        let float = |pin: usize| {
            from_word::<true>(self.floating[part.nets[pin] as usize], part.shifts[pin], slots)
                & mask(part.widths[pin])
        };
        // Drives output `pin`.
        let mut put = |pin: usize, v: u64, en: u64| {
            let word = |v: u64| to_word::<true>(v & mask(part.widths[pin]), part.shifts[pin], slots);
            self.pending.push((part.drivers[pin], word(v), word(en)));
        };
        match &mut part.body {
            Body::Gate { op, inputs } => {
                let v = (1..*inputs).map(&input).fold(input(0), |v, x| match op {
                    GateOp::And | GateOp::Nand => v & x,
                    GateOp::Or | GateOp::Nor => v | x,
                    GateOp::Xor | GateOp::Xnor => v ^ x,
                });
                let invert = matches!(op, GateOp::Nand | GateOp::Nor | GateOp::Xnor);
                put(*inputs, if invert { !v } else { v }, !0);
            }
            Body::Not => put(1, !input(0), !0),
            Body::Buffer => put(1, input(0), !0),
            Body::TriState => put(2, input(0), if input(1) & 1 == 1 { !0 } else { 0 }),
            Body::Split(fields) => {
                // Fields that share a driver are driven together.
                let v = input(0);
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    let field = to_word::<true>((v >> lo) & mask(w), part.shifts[i + 1], slots);
                    let bits = to_word::<true>(mask(w), part.shifts[i + 1], slots);
                    let d = part.drivers[i + 1];
                    match self.pending[from..].last_mut() {
                        Some(last) if last.0 == d => {
                            last.1 |= field;
                            last.2 |= bits;
                        }
                        _ => self.pending.push((d, field, bits)),
                    }
                    lo += w;
                }
            }
            Body::Merge(fields) => {
                let mut v = 0u64;
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    v |= input(i) << lo;
                    lo += w;
                }
                put(fields.len(), v, !0);
            }
            Body::Constant(v) | Body::Input(v) => put(0, *v, !0),
            // Its timer toggles it (see `run`).
            Body::Clock { level, .. } => put(0, *level as u64, !0),
            Body::Dip { code, pins, outputs, open_collector, out, enabled, .. } => {
                let now = self.dip_now[pi];
                pins.before = if init { now } else { self.seen[pi] };
                self.seen[pi] = now;
                pins.now = now;
                (*code)(pins);
                // Open-collector outputs let go when high.
                let en = pins.enabled & !(pins.out & *open_collector);
                let changed = (pins.out ^ *out) | (en ^ *enabled);
                *out = pins.out;
                *enabled = en;
                for (d, watch, pins) in outputs.iter() {
                    if !init && changed & watch == 0 {
                        continue;
                    }
                    let gather = |x: u64| pins.iter().fold(0, |v, &(n, shift)| v | (x >> n & 1) << shift);
                    self.pending.push((*d, gather(*out), gather(en)));
                }
            }
            Body::Rom { mem } => {
                let on = (input(1) | float(1)) & 1 == 1;
                let words = &host.memories[*mem as usize];
                let v = if on { words[input(0) as usize & (words.len() - 1)] } else { 0 };
                put(2, v, if on { !0 } else { 0 });
            }
            Body::Ram { mem } => {
                // Written on the rising edge of `clk` (pin 3), whose level
                // is kept in `seen` as the pin and one, so that a fall can
                // be noted there without computing the RAM at all.
                let now = input(3) & 1 == 1;
                let before = self.seen[pi] >> 4 & 1 == 1;
                self.seen[pi] = (now as u64) << 4;
                let words = &mut host.memories[*mem as usize];
                let addr = input(0) as usize & (words.len() - 1);
                if !init && !before && now && input(2) & 1 == 1 {
                    words[addr] = input(1);
                }
                let on = (input(4) | float(4)) & 1 == 1;
                put(5, if on { words[addr] } else { 0 }, if on { !0 } else { 0 });
            }
            Body::Bits { .. } | Body::Hosted { .. } | Body::Tap(_) | Body::Taken => {
                unreachable!("the host computes it")
            }
        }
        if !hold {
            self.drain(host, from);
        }
        false
    }

    /// Makes the drives in `pending` from `from` on, in order.
    fn drain(&mut self, host: &Host, from: usize) {
        for i in from..self.pending.len() {
            self.drive(host, self.pending[i]);
        }
        self.pending.truncate(from);
    }

    /// Computes everything woken until nothing changes.
    fn settle(&mut self, host: &mut Host) -> Result<(), u32> {
        let mut last = NONE;
        for _ in 0..SETTLE_LIMIT {
            // Steps of one gate delay: every part woken computes from the
            // values of the step before.
            let mut steps = 0;
            while !self.queued.is_empty() || self.dirty.iter().any(|&w| w != 0) {
                steps += 1;
                if steps > SETTLE_LIMIT {
                    return Err(last);
                }
                self.count_step(host);
                // Sequential parts sample first; they drive once the gates
                // have settled, as a register is slower than a gate.
                let queued = std::mem::take(&mut self.queued);
                for &p in &queued {
                    self.in_queue[p as usize] = false;
                    let from = self.pending.len();
                    let driven = self.compute(host, p, false, true);
                    self.count_drives(host, p, driven, from);
                    last = p;
                }
                self.later.extend(self.pending.drain(..).map(|(d, v, en)| (d, (v, en))));
                // Then the gates, last rank first: each reads its inputs
                // before the parts driving them, of lower ranks, change
                // them. Parts read by one of a lower rank drive at the end
                // of the step.
                let woken: Vec<u64> = self.dirty.iter_mut().map(std::mem::take).collect();
                for (word, mut bits) in woken.into_iter().enumerate().rev() {
                    while bits != 0 {
                        let bit = 63 - bits.leading_zeros() as usize;
                        bits &= !(1 << bit);
                        let entry = host.order[word * 64 + bit];
                        last = entry & !HELD;
                        self.compute(host, last, false, entry & HELD != 0);
                    }
                }
                self.drain(host, 0);
            }
            if self.later.is_empty() {
                break;
            }
            if let Some(profile) = &mut self.profile {
                let parts = std::mem::take(&mut profile.driving).into_iter().collect();
                *profile.commits.entry(parts).or_default() += 1;
            }
            for (d, (v, en)) in std::mem::take(&mut self.later) {
                self.drive(host, (d, v, en));
            }
        }
        Ok(())
    }
}

impl Code for Interpreted {
    const FINGERPRINT: Option<u64> = None;

    fn values(&self) -> &[u64] {
        &self.values
    }

    fn start(&mut self, host: &mut Host) -> Result<(), u32> {
        for d in (0..host.driver_net.len()).filter(|&d| host.driver_early[d]) {
            self.driver_enable[d] = host.driver_mask[d];
        }
        for n in 0..self.values.len() {
            (self.values[n], self.floating[n]) = self.resolved(host, n);
            self.update_dip_pins(host, n);
        }
        // What never changes is there from the start.
        let parts = host.parts.len() as u32;
        for p in 0..parts {
            if let Body::Constant(_) = host.parts[p as usize].body {
                self.compute(host, p, true, false);
            }
        }
        for p in 0..parts {
            if let Body::Clock { phase, .. } = host.parts[p as usize].body {
                host.wake_at(phase, p);
            }
            if host.parts[p as usize].sequential && !matches!(host.parts[p as usize].body, Body::Constant(_))
            {
                self.compute(host, p, true, false);
            }
        }
        // The gates settle before any clocked part looks, and no level a
        // clock starts at is an edge: everything was unknown before.
        for rank in 0..host.order.len() {
            self.compute(host, host.order[rank] & !HELD, true, false);
        }
        for p in 0..parts {
            self.note_clocks(host, p as usize);
            // A part that reads nothing has nothing to look at.
            if !matches!(host.parts[p as usize].body, Body::Constant(_) | Body::Input(_) | Body::Clock { .. })
            {
                self.wake(host, p);
            }
        }
        self.settle(host)
    }

    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {
        self.settle(host)?;
        let Some(until) = until else { return Ok(()) };
        while host.next_timer() <= until {
            host.set_now(host.next_timer());
            while let Some(p) = host.due() {
                if let Body::Clock { high, low, level, .. } = &mut host.parts[p as usize].body {
                    *level = !*level;
                    let at = host.now + if *level { *high } else { *low };
                    host.wake_at(at, p);
                    self.compute(host, p, false, false);
                } else {
                    self.wake(host, p);
                }
            }
            self.settle(host)?;
        }
        host.set_now(until);
        Ok(())
    }

    fn wake(&mut self, host: &Host, p: u32) {
        self.wake_code(host.codes[p as usize]);
    }

    fn set_input(&mut self, host: &mut Host, p: u32, _value: u64) {
        self.compute(host, p, false, false);
    }
}
