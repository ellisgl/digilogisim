//! The kernel run without generated code: what each part does is looked
//! up as it runs. It is what [`emit_code`](super::emit_code)'s programs are
//! checked against.

use std::collections::BTreeMap;

use super::profile::{Event, Profile};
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
    /// Each part's clock pins as they were when it was last computed, by
    /// pin + 1. A clock that falls is noted here without computing the part
    /// (see [`Component::rising_clocks`]).
    seen: Vec<u64>,
    /// The other edges that changed nothing, since each part was last
    /// computed (see [`Component::idle_edges`]).
    idled: Vec<IdleEdges>,
    /// The inputs that matter to each part until it is next computed (see
    /// [`Reader::care`]).
    care: Vec<u64>,
    /// Drives of the parts just computed.
    pending: Vec<Drive>,
    /// Combinational parts' drives, waiting for the end of the step, and
    /// sequential parts', waiting for the gates to settle, by driver: a part
    /// computed twice before then drives what it came to. Both in the order
    /// that generated code makes them, which can matter where one part lets
    /// go of a net as another takes over: its own parts' come first, and
    /// then those that the host computes.
    held: Vec<((bool, u32), Drive)>,
    later: BTreeMap<(bool, u32), Drive>,
    timing: Timing,
    /// What it did, if that is to be counted.
    pub(super) profile: Option<Profile>,
}

impl Interpreted {
    pub(super) fn new(host: &Host, timing: Timing) -> Interpreted {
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
            idled: vec![IdleEdges::default(); parts],
            care: vec![ALWAYS; parts],
            pending: Vec::new(),
            held: Vec::new(),
            later: BTreeMap::new(),
            timing,
            profile: None,
        }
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
    fn drive(&mut self, host: &Host, drive: Drive) {
        if self.set_driver(host, drive) {
            self.update(host, host.driver_net[drive.0 as usize] as usize);
        }
    }

    /// Sets driver `d`, waking the bus taps and contacts that look at it. True if it
    /// changed, and its net may have.
    fn set_driver(&mut self, host: &Host, (d, value, enable): Drive) -> bool {
        let di = d as usize;
        // A bit that is let go has no value.
        let value = value & enable;
        if self.driver_value[di] == value && self.driver_enable[di] == enable {
            return false;
        }
        self.driver_value[di] = value;
        self.driver_enable[di] = enable;
        let (s, e) = host.watcher_ranges[host.driver_net[di] as usize];
        for &(code, own) in &host.watchers[s as usize..e as usize] {
            if d != own && d != own + 1 {
                self.wake_code(code);
            }
        }
        true
    }

    /// Works out net `n` from its drivers again, waking its readers if it
    /// changed.
    fn update(&mut self, host: &Host, n: usize) {
        let (v, f) = self.resolved(host, n);
        let changed = (v ^ self.values[n]) | (f ^ self.floating[n]);
        if changed == 0 {
            return;
        }
        self.values[n] = v;
        self.floating[n] = f;
        let (s, e) = host.reader_ranges[n];
        for &Reader { code, bits, care } in &host.net_readers[s as usize..e as usize] {
            // Only the parts reading the bits that changed.
            if changed & bits == 0 {
                continue;
            }
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            let (p, high) = ((code & INDEX) as usize, v & bits != 0);
            // An edge that changes nothing is only noted.
            match code & (IDLE_FALL | IDLE_RISE) {
                _ if clock == 0 => {
                    if care == ALWAYS || self.care[host.part_of(code) as usize] & care != 0 {
                        self.wake_code(code);
                    }
                }
                0 if !high => self.seen[p] &= !(1 << clock),
                IDLE_FALL if !high && f & bits == 0 => self.idled[p].falls |= 1 << (clock - 1),
                IDLE_RISE if high => self.idled[p].rises |= 1 << (clock - 1),
                _ => self.wake_code(code),
            }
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
        profile.note(Event::Step(parts));
    }

    /// Notes that sequential part `p`, just computed, has something to drive
    /// once the gates are quiet, if generated code would have it drive: if
    /// that is new, or if the part's own code drove it (`driven`), new or
    /// not.
    fn count_drives(&mut self, host: &Host, p: u32, driven: bool) {
        let Some(profile) = &mut self.profile else { return };
        let inline = matches!(host.parts[p as usize].body, Body::Bits { inline: Some(_), .. });
        let new = |&(d, v, en): &Drive| {
            let (d, bits) = (d as usize, host.driver_mask[d as usize]);
            v & en & bits != self.driver_value[d] || (en ^ self.driver_enable[d]) & bits != 0
        };
        if driven && !inline || self.pending.iter().any(new) {
            profile.driving.insert(p);
        }
    }

    /// Computes part `p`. Its drives wait in `pending` if `hold`. True if it
    /// runs its own code, and drove something.
    fn compute(&mut self, host: &mut Host, p: u32, init: bool, hold: bool) -> bool {
        host.count(1);
        let pi = p as usize;
        // Its clocks that have risen since it was last computed.
        let now = self.clocks(host, pi);
        let rose = if init { 0 } else { (now & !self.seen[pi]) >> 1 };
        self.seen[pi] = now;
        // A part that runs its own code.
        if let Body::Bits { .. } | Body::Hosted { .. } | Body::Tap(_) | Body::Contacts(_) =
            &host.parts[pi].body
        {
            let idled = std::mem::take(&mut self.idled[pi]);
            if !init && idled != IdleEdges::default() {
                host.clocks_moved(p, idled.falls, idled.rises);
            }
            let nets = Nets {
                values: &self.values,
                floating: &self.floating,
                driver_value: &self.driver_value,
                driver_enable: &self.driver_enable,
            };
            let driven = host.compute(p, init, rose, nets, &mut self.pending);
            if self.timing == Timing::Delays {
                self.care[pi] = host.cares();
            }
            if !hold {
                self.drain(host);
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
                    match self.pending.last_mut() {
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
            Body::Dip { code, inputs, outputs, open_collector, ttl, registers, out, enabled } => {
                let (mut x, mut risen) = (0, 0);
                for &(pin, bit) in inputs.iter() {
                    x |= (input(pin) | if *ttl { float(pin) } else { 0 }) << bit;
                    risen |= (rose >> pin & 1) << bit;
                }
                let mut care = ALWAYS;
                let (v, en) = (code.step)(x, risen, registers, &mut care);
                if self.timing == Timing::Delays {
                    self.care[pi] = care;
                }
                // Open-collector outputs let go when high.
                let en = en & !(v & *open_collector);
                let changed = (v ^ *out) | (en ^ *enabled);
                *out = v;
                *enabled = en;
                for (d, bits, pins) in outputs.iter() {
                    if init || changed & bits != 0 {
                        let word = |x: u64| pins.iter().fold(0, |v, &(bit, at)| v | (x >> bit & 1) << at);
                        self.pending.push((*d, word(v), word(en)));
                    }
                }
            }
            Body::Rom { mem } => {
                let on = (input(1) | float(1)) & 1 == 1;
                let words = &host.memories[*mem as usize];
                let v = if on { words[input(0) as usize & (words.len() - 1)] } else { 0 };
                put(2, v, if on { !0 } else { 0 });
            }
            Body::Ram { mem } => {
                // Written on the rising edge of `clk` (pin 3).
                let words = &mut host.memories[*mem as usize];
                let addr = input(0) as usize & (words.len() - 1);
                if rose >> 3 & 1 == 1 && input(2) & 1 == 1 {
                    words[addr] = input(1);
                }
                let on = (input(4) | float(4)) & 1 == 1;
                put(5, if on { words[addr] } else { 0 }, if on { !0 } else { 0 });
            }
            Body::Bits { .. } | Body::Hosted { .. } | Body::Tap(_) | Body::Contacts(_) | Body::Taken => {
                unreachable!("the host computes it")
            }
        }
        if !hold {
            self.drain(host);
        }
        false
    }

    /// Makes the drives in `pending`, in order.
    fn drain(&mut self, host: &Host) {
        for i in 0..self.pending.len() {
            self.drive(host, self.pending[i]);
        }
        self.pending.clear();
    }

    /// Computes everything woken until nothing changes.
    fn settle(&mut self, host: &mut Host) -> Result<(), u32> {
        let mut last = NONE;
        let mut steps = 0;
        loop {
            // Steps of one gate delay: every part woken computes from the
            // values of the step before.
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
                    let driven = self.compute(host, p, false, true);
                    self.count_drives(host, p, driven);
                    let hosted = host.parts[p as usize].hosted();
                    self.later.extend(self.pending.drain(..).map(|drive| ((hosted, drive.0), drive)));
                    last = p;
                }
                // Then the gates, last rank first: each reads its inputs
                // before the parts driving them, of lower ranks, change
                // them. Parts read by one of a lower rank drive at the end
                // of the step.
                let woken: Vec<u64> = self.dirty.iter_mut().map(std::mem::take).collect();
                for (word, mut bits) in woken.into_iter().enumerate().rev() {
                    while bits != 0 {
                        let bit = 63 - bits.leading_zeros() as usize;
                        bits &= !(1 << bit);
                        let rank = word * 64 + bit;
                        let entry = host.order[rank];
                        last = entry & !HELD;
                        self.compute(host, last, false, entry & HELD != 0);
                        // The last rank comes first of those that the host
                        // computes, and last of the others.
                        let hosted = host.parts[last as usize].hosted();
                        let turn = (hosted, if hosted { !(rank as u32) } else { rank as u32 });
                        self.held.extend(self.pending.drain(..).map(|drive| (turn, drive)));
                    }
                }
                self.held.sort_by_key(|&(turn, _)| turn);
                for i in 0..self.held.len() {
                    self.drive(host, self.held[i].1);
                }
                self.held.clear();
            }
            if self.later.is_empty() {
                return Ok(());
            }
            if let Some(profile) = &mut self.profile {
                let parts = std::mem::take(&mut profile.driving).into_iter().collect();
                profile.note(Event::Commit(parts));
            }
            for drive in std::mem::take(&mut self.later).into_values() {
                self.drive(host, drive);
            }
        }
    }
}

impl Interpreted {
    /// Goes on from where the circuit settled in the simulator (see
    /// [`settled`]), with every part computed once already.
    /// Gives which parts need not be computed again.
    fn take_over(&mut self, host: &mut Host, standing: Standing) -> Vec<bool> {
        let mut drives = Vec::new();
        let done = host.take_over(standing, &mut drives);
        for (d, value, enable) in drives {
            self.driver_value[d as usize] = value & enable;
            self.driver_enable[d as usize] = enable;
        }
        // Where the contacts of a ring are, it is its parts that say.
        for part in &host.parts {
            if let Body::Contacts(Contacts { levels, in_rings, .. }) = &part.body
                && !in_rings.is_empty()
            {
                let position = *part.drivers.last().expect("it has a position") as usize;
                self.driver_value[position] = levels & 1;
                self.driver_enable[position] = 1;
            }
        }
        for n in 0..self.values.len() {
            (self.values[n], self.floating[n]) = self.resolved(host, n);
        }
        // What has been woken until now was by what is gone again.
        self.dirty.fill(0);
        self.queued.clear();
        self.in_queue.fill(false);
        // So was what each part said of its inputs.
        self.care.fill(ALWAYS);
        // The parts that the kernel computes itself drive what follows from
        // what they hold, and the gates what follows from that: where all was
        // known, what they drive already.
        for p in 0..host.parts.len() as u32 {
            let part = &host.parts[p as usize];
            if part.sequential && matches!(part.body, Body::Dip { .. } | Body::Ram { .. }) {
                self.compute(host, p, true, false);
            }
        }
        for rank in 0..host.order.len() {
            let p = host.order[rank] & !HELD;
            // One with code of its own has started.
            let own = matches!(host.parts[p as usize].body, Body::Bits { .. } | Body::Hosted { .. });
            if !own || !done[p as usize] {
                self.seen[p as usize] = self.clocks(host, p as usize);
                self.compute(host, p, !own, false);
            }
        }
        done
    }

    /// Makes the changes that come now, and then works out each net they are
    /// on once: a driver that lets go as another takes over is no edge.
    fn arrive(&mut self, host: &mut Host) {
        host.arrive(&mut self.pending);
        let mut nets: Vec<usize> = Vec::new();
        for i in 0..self.pending.len() {
            let drive = self.pending[i];
            self.set_driver(host, drive);
            nets.push(host.driver_net[drive.0 as usize] as usize);
        }
        self.pending.clear();
        nets.sort_unstable();
        nets.dedup();
        for n in nets {
            self.update(host, n);
        }
    }

    /// Runs until `until`, or only what is to be done now, with every
    /// part's change coming after the part's delay.
    fn run_delays(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {
        let (mut last, mut turns) = (NONE, 0);
        loop {
            // Every part woken reads the nets as they now are: what any of
            // them drives, even with no delay, comes after this.
            let mut woken = std::mem::take(&mut self.queued);
            for &p in &woken {
                self.in_queue[p as usize] = false;
            }
            for (word, bits) in self.dirty.iter_mut().enumerate() {
                let bits = std::mem::take(bits);
                let ranks = (0..64).filter(|bit| bits >> bit & 1 == 1).map(|bit| word * 64 + bit);
                woken.extend(ranks.map(|rank| host.order[rank] & !HELD));
            }
            for p in woken {
                self.compute(host, p, false, true);
                host.send(&mut self.pending);
                last = p;
            }
            let next = host.next_event();
            if next > until.unwrap_or(host.now) {
                break;
            }
            if next > host.now {
                host.set_now(next);
                turns = 0;
            }
            turns += 1;
            if turns > SETTLE_LIMIT {
                return Err(last);
            }
            self.arrive(host);
            while let Some(p) = host.due() {
                if let Body::Clock { high, low, level, .. } = &mut host.parts[p as usize].body {
                    *level = !*level;
                    let at = host.now + if *level { *high } else { *low };
                    host.wake_at(at, p);
                    self.compute(host, p, false, true);
                    host.send(&mut self.pending);
                } else {
                    self.wake(host, p);
                }
            }
        }
        if let Some(until) = until {
            host.set_now(until);
        }
        Ok(())
    }
}

/// How a circuit's nets and their drivers stand once it has started.
pub struct Started {
    /// Each net's value, and its bits that nothing drives.
    pub values: Vec<u64>,
    pub floating: Vec<u64>,
    /// Each driver's value and enabled bits.
    pub driver_value: Vec<u64>,
    pub driver_enable: Vec<u64>,
    /// The inputs that matter to each part, as it says.
    pub care: Vec<u64>,
}

impl Host {
    /// For generated code: starts every part and settles the circuit, before
    /// the code takes any part. The clocks are the code's to run from then on.
    pub fn start(&mut self, timing: Timing) -> Result<Started, u32> {
        let mut code = Interpreted::new(self, timing);
        code.start(self)?;
        for (p, idled) in code.idled.iter().enumerate().filter(|(_, idled)| **idled != IdleEdges::default()) {
            self.clocks_moved(p as u32, idled.falls, idled.rises);
        }
        let parts = &self.parts;
        self.timers.retain(|Reverse((_, p))| !matches!(parts[*p as usize].body, Body::Clock { .. }));
        self.next = self.timers.peek().map_or(Time::MAX, |&Reverse((t, _))| t);
        Ok(Started {
            values: code.values,
            floating: code.floating,
            driver_value: code.driver_value,
            driver_enable: code.driver_enable,
            care: code.care,
        })
    }
}

impl Code for Interpreted {
    const FINGERPRINT: Option<u64> = None;

    fn timing(&self) -> Timing {
        self.timing
    }

    fn values(&self) -> &[u64] {
        &self.values
    }

    fn start(&mut self, host: &mut Host) -> Result<(), u32> {
        for d in (0..host.driver_net.len()).filter(|&d| host.driver_early[d]) {
            self.driver_enable[d] = host.driver_mask[d];
        }
        for n in 0..self.values.len() {
            (self.values[n], self.floating[n]) = self.resolved(host, n);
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
        let done = match host.standing.take() {
            Some(standing) => self.take_over(host, standing),
            None => vec![false; host.parts.len()],
        };
        for p in 0..parts {
            self.seen[p as usize] = self.clocks(host, p as usize);
            self.idled[p as usize] = IdleEdges::default();
            // A part that reads nothing has nothing to look at.
            let source = matches!(
                host.parts[p as usize].body,
                Body::Constant(_) | Body::Input(_) | Body::Clock { .. }
            );
            if !source && !done[p as usize] {
                self.wake(host, p);
            }
        }
        // It starts settled, however long that takes.
        self.settle(host)?;
        if self.timing == Timing::Delays {
            let drivers = self.driver_value.iter().zip(&self.driver_enable);
            host.delayed = Delayed::new(drivers.map(|(&value, &enable)| [value, enable]));
            host.asked.clear();
        }
        Ok(())
    }

    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32> {
        if self.timing == Timing::Delays {
            return self.run_delays(host, until);
        }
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
        let delays = self.timing == Timing::Delays;
        self.compute(host, p, false, delays);
        if delays {
            host.send(&mut self.pending);
        }
    }
}
