//! Switch contacts that could close a ring ([`contact_rings`]), worked out
//! together: each net gets what drives the nets that closed contacts join
//! it to, but not what those contacts drive themselves.

use super::*;
use crate::rings::{contact_rings, joined_nets};

/// The rings of a circuit's contacts, and where their contacts are.
#[derive(Clone, Default)]
pub(super) struct Rings {
    rings: Vec<Ring>,
    /// By the driver of its common pin: each pole's ring, and number in it.
    of: HashMap<u32, (u32, u32)>,
    /// The rings to work out in this delta.
    due: Vec<u32>,
}

#[derive(Clone, Default)]
struct Ring {
    nets: Vec<RingNet>,
    poles: Vec<Pole>,
    due: bool,
}

#[derive(Clone)]
struct RingNet {
    width: u32,
    /// Its drivers but the ring's contacts.
    others: Vec<u32>,
}

#[derive(Clone)]
struct Pole {
    /// Its pins' nets, among the ring's, and drivers: the common pin's,
    /// then those of the two it is thrown to.
    pins: [(usize, u32); 3],
    /// The pin it is thrown to, 1 or 2; 0 before it is known.
    to: usize,
    /// The one that its part has last thrown it to.
    next: usize,
    /// The one it is thrown to in the next delta, when all of the ring's
    /// contacts take note of that; 0 if it stays.
    moving: usize,
}

impl Rings {
    /// Those of `poles`, each given by the nets and drivers of its pins.
    /// `drivers` are those of a net, and `width` its bits.
    pub(super) fn new(
        poles: &[[(u32, u32); 3]],
        width: impl Fn(u32) -> u32,
        drivers: impl Fn(u32) -> Vec<u32>,
    ) -> Rings {
        let mut all = Rings::default();
        let nets: Vec<[u32; 3]> = poles.iter().map(|pins| pins.map(|(net, _)| net)).collect();
        for group in contact_rings(&nets) {
            let mut own: Vec<u32> = Vec::new();
            for (_, driver) in group.iter().flat_map(|&p| poles[p]) {
                own.extend([driver, driver + 1]);
            }
            own.sort_unstable();
            let mut ring = Ring::default();
            let mut index: HashMap<u32, usize> = HashMap::new();
            for &p in &group {
                let pins = poles[p].map(|(net, driver)| {
                    let n = *index.entry(net).or_insert_with(|| {
                        let mut others = drivers(net);
                        others.retain(|d| own.binary_search(d).is_err());
                        ring.nets.push(RingNet { width: width(net), others });
                        ring.nets.len() - 1
                    });
                    (n, driver)
                });
                all.of.insert(pins[0].1, (all.rings.len() as u32, ring.poles.len() as u32));
                ring.poles.push(Pole { pins, to: 0, next: 0, moving: 0 });
            }
            all.rings.push(ring);
        }
        all
    }

    /// Has the pole whose common pin has driver `driver` thrown to its
    /// first or its second pin (`to`, 1 or 2), if it is in a ring. Then
    /// tells whether the ring is to be worked out in the next delta.
    pub(super) fn throw(&mut self, driver: u32, to: usize) -> Option<bool> {
        if self.of.is_empty() {
            return None;
        }
        let &(r, p) = self.of.get(&driver)?;
        let ring = &mut self.rings[r as usize];
        if !ring.due {
            ring.due = true;
            self.due.push(r);
        }
        let pole = &mut ring.poles[p as usize];
        let moves = pole.next != to;
        pole.next = to;
        Some(moves)
    }
}

impl Simulator {
    /// Works out the rings with a part that was evaluated.
    #[inline(always)]
    pub(super) fn pass_rings(&mut self) {
        if !self.sched.rings.due.is_empty() {
            self.pass_due_rings();
        }
    }

    #[cold]
    #[inline(never)]
    fn pass_due_rings(&mut self) {
        let mut rings = std::mem::take(&mut self.sched.rings);
        for r in std::mem::take(&mut rings.due) {
            let ring = &mut rings.rings[r as usize];
            ring.due = false;
            for pole in &mut ring.poles {
                if pole.moving != 0 {
                    pole.to = pole.moving;
                }
                pole.moving = if pole.next == pole.to { 0 } else { pole.next };
            }
            self.pass_ring(ring);
        }
        self.sched.rings = rings;
    }

    fn pass_ring(&mut self, ring: &Ring) {
        let closed = |pole: &Pole| (pole.to != 0).then(|| (pole.pins[0].0, pole.pins[pole.to].0));
        let groups = joined_nets(ring.nets.len(), ring.poles.iter().filter_map(closed));
        // What each net gets: what drives those of its group before it,
        // and those after it, strong and weak apart.
        let mut onto: Vec<[Resolver; 2]> =
            ring.nets.iter().map(|net| [(); 2].map(|_| Resolver::new(net.width))).collect();
        let own: Vec<[Value; 2]> = ring
            .nets
            .iter()
            .map(|net| {
                let mut own = [(); 2].map(|_| Resolver::new(net.width));
                for &d in &net.others {
                    let d = &self.sched.drivers[d as usize];
                    self.sched.add_driver(d, &mut own[(d.strength == Strength::Weak) as usize], 0);
                }
                own.map(|r| r.finish().0)
            })
            .collect();
        let mut pass = |nets: &mut dyn Iterator<Item = usize>| {
            let mut so_far: Vec<Option<[Resolver; 2]>> = vec![None; ring.nets.len()];
            for n in nets {
                let all = so_far[groups[n]]
                    .get_or_insert_with(|| [(); 2].map(|_| Resolver::new(ring.nets[n].width)));
                for k in 0..2 {
                    onto[n][k].add(&all[k].finish().0);
                    all[k].add(&own[n][k]);
                }
            }
        };
        pass(&mut (0..ring.nets.len()));
        pass(&mut (0..ring.nets.len()).rev());
        for pole in &ring.poles {
            for (k, &(net, driver)) in pole.pins.iter().enumerate() {
                let closed = pole.to != 0 && (k == 0 || k == pole.to);
                for (twin, onto) in onto[net].iter().enumerate() {
                    let value = if closed { onto.finish().0 } else { Value::z(ring.nets[net].width) };
                    self.sched.drive(driver + twin as u32, value, 0, DelayMode::default());
                }
            }
        }
    }
}
