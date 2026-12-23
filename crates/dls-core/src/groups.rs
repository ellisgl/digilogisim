//! Nets that are the same wires, laid out together.
//!
//! A two-way bus tap joins each of its field nets to a run of its bus's
//! bits: they are the same wires. [`NetGroups`] collects such joins and
//! gives every net a place in its group, so that a group can be kept as
//! one run of bits and each of its nets as a part of it; the compiled
//! kernel lays joined nets out this way. [`WireGroups`] joins them wire to
//! wire instead, so that buses with their wires crossed, or with only
//! some wires in common, are joined too, a net in as few runs of its
//! group's bits as it can be; the interactive simulator lays them out
//! this way.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

const NONE: u32 = u32::MAX;

/// Groups of nets joined bit to bit. Each net is a run of its group's
/// bits; two nets share a bit of the group only where they are the same
/// wire.
#[derive(Clone)]
pub struct NetGroups {
    widths: Vec<u32>,
    /// Each net's place is known from its parent's.
    parent: Vec<usize>,
    offset: Vec<i64>,
    /// A root's bits run from `lo` to `hi`, counted from its own first.
    lo: Vec<i64>,
    hi: Vec<i64>,
    /// A root's bits, from `lo`: the wire at each, or `NONE` where none of
    /// its nets is.
    cells: Vec<Vec<u32>>,
    /// The first wire of each net; a net's bits are wires in a row.
    first: Vec<u32>,
    /// Each wire's parent: wires joined are one.
    wire: Vec<u32>,
    /// The most bits a group may have.
    limit: Option<u32>,
}

impl NetGroups {
    /// Every net of `widths` in a group of its own. No group grows past
    /// `limit` bits, if given.
    pub fn new(widths: &[u32], limit: Option<u32>) -> NetGroups {
        let mut first = Vec::with_capacity(widths.len());
        let mut wires = 0u32;
        for &w in widths {
            first.push(wires);
            wires += w;
        }
        NetGroups {
            widths: widths.to_vec(),
            parent: (0..widths.len()).collect(),
            offset: vec![0; widths.len()],
            lo: vec![0; widths.len()],
            hi: widths.iter().map(|&w| i64::from(w)).collect(),
            cells: first.iter().zip(widths).map(|(&f, &w)| (f..f + w).collect()).collect(),
            first,
            wire: (0..wires).collect(),
            limit,
        }
    }

    /// The group of net `net` (one of its nets, the same for all of
    /// them), and the net's first bit in it, counted from the group's
    /// first bit.
    pub fn place(&self, net: usize) -> (usize, u32) {
        let (root, at) = self.find(net);
        (root, (at - self.lo[root]) as u32)
    }

    /// The bits in the group that [`NetGroups::place`] names.
    pub fn width(&self, group: usize) -> u32 {
        (self.hi[group] - self.lo[group]) as u32
    }

    /// Makes each `(a, b, at)` of `joins` the same wires: net `b` is the
    /// bits of net `a` from bit `at`. False, with nothing changed, if
    /// they cannot all be laid out: two of the nets are joined another way
    /// round already, a group would pass the limit, or two nets would
    /// have to share bits that are not the same wire (two buses with one
    /// wire in common, at the same place in both).
    pub fn join_all(&mut self, joins: impl IntoIterator<Item = (usize, usize, u32)>) -> bool {
        let before = self.clone();
        // Wires that share a bit of a group, to be found the same wire
        // once every join is made.
        let mut shared = Vec::new();
        let fits = joins.into_iter().all(|(a, b, at)| self.join(a, b, i64::from(at), &mut shared))
            && shared.iter().all(|&(x, y)| self.wire_of(x) == self.wire_of(y));
        if !fits {
            *self = before;
        }
        fits
    }

    /// The root of net `x`, and where the net's first bit is from the
    /// root's.
    fn find(&self, mut x: usize) -> (usize, i64) {
        let mut at = 0;
        while self.parent[x] != x {
            at += self.offset[x];
            x = self.parent[x];
        }
        (x, at)
    }

    fn wire_of(&self, mut w: u32) -> u32 {
        while self.wire[w as usize] != w {
            w = self.wire[w as usize];
        }
        w
    }

    /// One join of [`NetGroups::join_all`], which checks `shared`
    /// afterwards. On false, some of it may have been made.
    fn join(&mut self, a: usize, b: usize, at: i64, shared: &mut Vec<(u32, u32)>) -> bool {
        if at + i64::from(self.widths[b]) > i64::from(self.widths[a]) {
            return false;
        }
        for i in 0..self.widths[b] {
            let (x, y) = (self.wire_of(self.first[a] + at as u32 + i), self.wire_of(self.first[b] + i));
            self.wire[y as usize] = x;
        }
        let ((ra, oa), (rb, ob)) = (self.find(a), self.find(b));
        let d = oa + at - ob;
        if ra == rb {
            // Laid out together already: this way round, or not.
            return d == 0;
        }
        let (lo, hi) = (self.lo[ra].min(self.lo[rb] + d), self.hi[ra].max(self.hi[rb] + d));
        if self.limit.is_some_and(|limit| hi - lo > i64::from(limit)) {
            return false;
        }
        let mut cells = vec![NONE; (hi - lo) as usize];
        let at_a = (self.lo[ra] - lo) as usize;
        cells[at_a..at_a + self.cells[ra].len()].copy_from_slice(&self.cells[ra]);
        let at_b = (self.lo[rb] + d - lo) as usize;
        for (k, &w) in self.cells[rb].iter().enumerate() {
            let cell = &mut cells[at_b + k];
            if *cell == NONE {
                *cell = w;
            } else if w != NONE {
                shared.push((*cell, w));
            }
        }
        self.cells[ra] = cells;
        self.cells[rb] = Vec::new();
        self.parent[rb] = ra;
        self.offset[rb] = d;
        (self.lo[ra], self.hi[ra]) = (lo, hi);
        true
    }
}

/// Bits of a net that lie in a row in its group: bits `from .. from +
/// width` of the net are bits `to .. to + width` of the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub from: u32,
    pub to: u32,
    pub width: u32,
}

/// Groups of nets joined wire to wire, in any order. Each net's bits are
/// wires, and nets joined share them; a group is the wires of its nets,
/// and [`WireGroups::layout`] puts them in a row, each net as one or more
/// runs of it.
#[derive(Clone)]
pub struct WireGroups {
    widths: Vec<u32>,
    /// The first wire of each net; a net's bits are wires in a row.
    first: Vec<u32>,
    /// Each wire's parent: wires joined are one.
    wire: Vec<u32>,
    /// Each net's parent: nets joined are one group.
    parent: Vec<usize>,
    /// Every join made, to lay the groups out from.
    joins: Vec<(usize, usize, u32)>,
    /// The most wires a group may have.
    limit: Option<u32>,
}

impl WireGroups {
    /// Every net of `widths` in a group of its own. No group grows past
    /// `limit` wires, if given.
    pub fn new(widths: &[u32], limit: Option<u32>) -> WireGroups {
        let mut first = Vec::with_capacity(widths.len());
        let mut wires = 0u32;
        for &w in widths {
            first.push(wires);
            wires += w;
        }
        WireGroups {
            widths: widths.to_vec(),
            first,
            wire: (0..wires).collect(),
            parent: (0..widths.len()).collect(),
            joins: Vec::new(),
            limit,
        }
    }

    /// Makes each `(a, b, at)` of `joins` the same wires: net `b` is the
    /// bits of net `a` from bit `at`. Any nets can be joined so, whatever
    /// order their wires are in. False, with nothing changed, if a net
    /// would run past the end of the one it is joined to, or a group
    /// would pass the limit.
    pub fn join_all(&mut self, joins: impl IntoIterator<Item = (usize, usize, u32)>) -> bool {
        let joins: Vec<_> = joins.into_iter().collect();
        if joins
            .iter()
            .any(|&(a, b, at)| u64::from(at) + u64::from(self.widths[b]) > u64::from(self.widths[a]))
        {
            return false;
        }
        let before = self.limit.map(|_| self.clone());
        for &(a, b, at) in &joins {
            for i in 0..self.widths[b] {
                let (x, y) = (self.wire_of(self.first[a] + at + i), self.wire_of(self.first[b] + i));
                self.wire[y as usize] = x;
            }
            let (ra, rb) = (self.root(a), self.root(b));
            self.parent[rb] = ra;
        }
        if let (Some(limit), Some(before)) = (self.limit, before) {
            let roots: HashSet<usize> = joins.iter().map(|&(a, ..)| self.root(a)).collect();
            if roots.into_iter().any(|r| self.wire_count(r) > limit as usize) {
                *self = before;
                return false;
            }
        }
        self.joins.extend(joins);
        true
    }

    /// Lays every group out: a net joined to no other is in none. A group
    /// whose nets fit in a row, each one run of it, is laid out so, as
    /// [`NetGroups`] would. Otherwise its wires are put in a row from one
    /// of its widest nets, then each other net's new wires as they come,
    /// widest nets first; of the widest nets, the one to start from is
    /// the one that leaves the fewest runs.
    pub fn layout(&self) -> WireLayout {
        let n = self.widths.len();
        let mut joins: BTreeMap<usize, Vec<(usize, usize, u32)>> = BTreeMap::new();
        for &join in &self.joins {
            joins.entry(self.root(join.0)).or_default().push(join);
        }
        let mut nets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for net in 0..n {
            let root = self.root(net);
            if joins.contains_key(&root) {
                nets.entry(root).or_default().push(net);
            }
        }
        let mut layout =
            WireLayout { group: vec![NONE; n], widths: Vec::new(), spans: vec![(0, 0); n], runs: Vec::new() };
        let mut rows = NetGroups::new(&self.widths, None);
        for (root, joins) in joins {
            let nets = &nets[&root];
            let group = layout.widths.len() as u32;
            let runs: Vec<Vec<Run>> = if rows.join_all(joins) {
                layout.widths.push(rows.width(rows.place(nets[0]).0));
                nets.iter()
                    .map(|&net| vec![Run { from: 0, to: rows.place(net).1, width: self.widths[net] }])
                    .collect()
            } else {
                let (width, runs) = self.scatter(nets);
                layout.widths.push(width);
                runs
            };
            for (&net, runs) in nets.iter().zip(runs) {
                layout.group[net] = group;
                let start = layout.runs.len() as u32;
                layout.runs.extend(runs);
                layout.spans[net] = (start, layout.runs.len() as u32);
            }
        }
        layout
    }

    /// The root of net `x`'s group.
    fn root(&self, mut x: usize) -> usize {
        while self.parent[x] != x {
            x = self.parent[x];
        }
        x
    }

    fn wire_of(&self, mut w: u32) -> u32 {
        while self.wire[w as usize] != w {
            w = self.wire[w as usize];
        }
        w
    }

    /// The wires in the group with root `root`.
    fn wire_count(&self, root: usize) -> usize {
        let mut wires = HashSet::new();
        for net in (0..self.widths.len()).filter(|&x| self.root(x) == root) {
            wires.extend((0..self.widths[net]).map(|i| self.wire_of(self.first[net] + i)));
        }
        wires.len()
    }

    /// Lays the group of `nets` out wire by wire (see
    /// [`WireGroups::layout`]): its width, and the runs of each net.
    fn scatter(&self, nets: &[usize]) -> (u32, Vec<Vec<Run>>) {
        let mut order = nets.to_vec();
        order.sort_by_key(|&net| (Reverse(self.widths[net]), net));
        let widest = self.widths[order[0]];
        let mut best: Option<(usize, u32, Vec<Vec<Run>>)> = None;
        // A group with many nets as wide as its widest tries the first
        // few of them.
        for &start in order.iter().take_while(|&&net| self.widths[net] == widest).take(16) {
            let mut place: HashMap<u32, u32> = HashMap::new();
            for &net in std::iter::once(&start).chain(order.iter().filter(|&&net| net != start)) {
                for i in 0..self.widths[net] {
                    let next = place.len() as u32;
                    place.entry(self.wire_of(self.first[net] + i)).or_insert(next);
                }
            }
            let runs: Vec<Vec<Run>> = nets.iter().map(|&net| self.runs(net, &place)).collect();
            let count = runs.iter().map(Vec::len).sum();
            if best.as_ref().is_none_or(|&(fewest, ..)| count < fewest) {
                best = Some((count, place.len() as u32, runs));
            }
        }
        let (_, width, runs) = best.expect("a group has a net");
        (width, runs)
    }

    /// Net `net`'s bits, with each wire at its place in `place`, as runs.
    fn runs(&self, net: usize, place: &HashMap<u32, u32>) -> Vec<Run> {
        let mut runs: Vec<Run> = Vec::new();
        for i in 0..self.widths[net] {
            let to = place[&self.wire_of(self.first[net] + i)];
            match runs.last_mut() {
                Some(run) if run.to + run.width == to => run.width += 1,
                _ => runs.push(Run { from: i, to, width: 1 }),
            }
        }
        runs
    }
}

/// Where [`WireGroups::layout`] puts each net.
#[derive(Clone, Debug)]
pub struct WireLayout {
    /// Each net's group, or `NONE`.
    group: Vec<u32>,
    /// Each group's bits.
    widths: Vec<u32>,
    /// Each net's runs: a range into `runs`.
    spans: Vec<(u32, u32)>,
    runs: Vec<Run>,
}

impl WireLayout {
    /// The number of groups.
    pub fn groups(&self) -> usize {
        self.widths.len()
    }

    /// The group of net `net`, from 0, or `None` for a net joined to no
    /// other.
    pub fn group(&self, net: usize) -> Option<usize> {
        let group = self.group[net];
        (group != NONE).then_some(group as usize)
    }

    /// The bits of group `group`.
    pub fn width(&self, group: usize) -> u32 {
        self.widths[group]
    }

    /// Where net `net`'s bits are in its group, in the order of the net's
    /// bits: one run for a net whose wires are in a row there, none for a
    /// net in no group.
    pub fn runs(&self, net: usize) -> &[Run] {
        let (s, e) = self.spans[net];
        &self.runs[s as usize..e as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_bits_of_their_bus() {
        // bus (4 bits) = a (1), b (2), c (1).
        let mut g = NetGroups::new(&[4, 1, 2, 1], None);
        assert!(g.join_all([(0, 1, 0), (0, 2, 1), (0, 3, 3)]));
        let group = g.place(0).0;
        assert_eq!(g.width(group), 4);
        assert_eq!([0, 1, 2, 3].map(|n| g.place(n)), [(group, 0), (group, 0), (group, 1), (group, 3)]);
        // Joined again the same way: nothing to do.
        assert!(g.join_all([(0, 2, 1)]));
        // Joined another way round: refused.
        assert!(!g.join_all([(0, 2, 0)]));
        assert_eq!(g.place(2), (group, 1));
    }

    #[test]
    fn a_group_grows_on_both_sides() {
        // x = a, b and y = b, c: b is x's second bit and y's first.
        let mut g = NetGroups::new(&[2, 2, 1, 1, 1], None);
        assert!(g.join_all([(0, 2, 0), (0, 3, 1)]));
        assert!(g.join_all([(1, 3, 0), (1, 4, 1)]));
        let group = g.place(0).0;
        assert_eq!(g.width(group), 3);
        assert_eq!([0, 1, 2, 3, 4].map(|n| g.place(n).1), [0, 1, 0, 1, 2]);
    }

    #[test]
    fn nets_that_are_not_the_same_wires_do_not_share_bits() {
        // x = a, b and y = a, c: x and y would lie on the same two bits,
        // with b and c, different wires, on the second.
        let mut g = NetGroups::new(&[2, 2, 1, 1, 1], None);
        assert!(g.join_all([(0, 2, 0), (0, 3, 1)]));
        assert!(!g.join_all([(1, 2, 0), (1, 4, 1)]));
        // Nothing of the second join is left: y and c are on their own.
        assert_eq!((g.place(1), g.place(4)), ((1, 0), (4, 0)));
        assert_eq!(g.width(g.place(0).0), 2);
        // The same buses with both wires in common do share them.
        assert!(g.join_all([(1, 2, 0), (1, 3, 1)]));
        assert_eq!(g.place(1), (g.place(0).0, 0));
    }

    #[test]
    fn a_group_stays_within_its_limit() {
        let mut g = NetGroups::new(&[40, 40, 1], Some(64));
        assert!(g.join_all([(0, 2, 39)]));
        assert!(!g.join_all([(1, 2, 0)]), "79 bits");
        let mut g = NetGroups::new(&[40, 40, 1], None);
        assert!(g.join_all([(0, 2, 39), (1, 2, 0)]));
        assert_eq!(g.width(g.place(0).0), 79);
    }

    #[test]
    fn a_field_past_the_end_of_its_bus_is_refused() {
        let mut g = NetGroups::new(&[2, 2], None);
        assert!(!g.join_all([(0, 1, 1)]));
    }

    fn run(from: u32, to: u32, width: u32) -> Run {
        Run { from, to, width }
    }

    #[test]
    fn crossed_buses_are_joined_wire_to_wire() {
        // x = a, b and y = b, a.
        let mut g = WireGroups::new(&[2, 2, 1, 1], None);
        assert!(g.join_all([(0, 2, 0), (0, 3, 1)]));
        assert!(g.join_all([(1, 3, 0), (1, 2, 1)]));
        let l = g.layout();
        assert_eq!(l.groups(), 1);
        assert_eq!(l.width(0), 2);
        assert!([0, 1, 2, 3].iter().all(|&n| l.group(n) == Some(0)));
        // x is laid out first; y is its bits the other way round.
        assert_eq!(l.runs(0), [run(0, 0, 2)]);
        assert_eq!(l.runs(1), [run(0, 1, 1), run(1, 0, 1)]);
        assert_eq!((l.runs(2), l.runs(3)), (&[run(0, 0, 1)][..], &[run(0, 1, 1)][..]));
    }

    #[test]
    fn buses_with_only_some_wires_in_common_keep_the_others_apart() {
        // x = a, b and y = a, c: b and c are different wires.
        let mut g = WireGroups::new(&[2, 2, 1, 1, 1], None);
        assert!(g.join_all([(0, 2, 0), (0, 3, 1)]));
        assert!(g.join_all([(1, 2, 0), (1, 4, 1)]));
        let l = g.layout();
        assert_eq!(l.width(0), 3);
        let place = |net: usize| l.runs(net)[0].to;
        assert_eq!(place(2), l.runs(0)[0].to, "a is the first wire of x");
        assert_eq!(place(2), l.runs(1)[0].to, "and of y");
        assert_ne!(place(3), place(4));
        assert_eq!(l.runs(0).len() + l.runs(1).len(), 3, "one bus in a row, the other in two runs");
    }

    #[test]
    fn a_group_that_fits_in_a_row_is_laid_out_as_net_groups_would() {
        // x = a, b and y = b, c, as in `a_group_grows_on_both_sides`.
        let joins = [[(0, 2, 0), (0, 3, 1)], [(1, 3, 0), (1, 4, 1)]];
        let (mut g, mut rows) =
            (WireGroups::new(&[2, 2, 1, 1, 1], None), NetGroups::new(&[2, 2, 1, 1, 1], None));
        for j in joins {
            assert!(g.join_all(j) && rows.join_all(j));
        }
        let l = g.layout();
        assert_eq!(l.width(0), 3);
        for net in 0..5 {
            assert_eq!(l.runs(net), [run(0, rows.place(net).1, [2, 2, 1, 1, 1][net])]);
        }
    }

    #[test]
    fn the_layout_starts_from_the_bus_that_leaves_the_fewest_runs() {
        // r = a, b, d, c, then p and q = a, b, c, d: starting from r would
        // leave p and q in three runs each, starting from p leaves r so.
        let mut g = WireGroups::new(&[4, 4, 4, 1, 1, 1, 1], None);
        assert!(g.join_all([(0, 3, 0), (0, 4, 1), (0, 6, 2), (0, 5, 3)]));
        for bus in [1, 2] {
            assert!(g.join_all([(bus, 3, 0), (bus, 4, 1), (bus, 5, 2), (bus, 6, 3)]));
        }
        let l = g.layout();
        assert_eq!((l.runs(1), l.runs(2)), (&[run(0, 0, 4)][..], &[run(0, 0, 4)][..]));
        assert_eq!(l.runs(0), [run(0, 0, 2), run(2, 3, 1), run(3, 2, 1)]);
    }

    #[test]
    fn two_bits_of_a_bus_can_be_one_wire() {
        // A tap with both its fields on the same net: the bus's bits are
        // the same wire.
        let mut g = WireGroups::new(&[2, 1], None);
        assert!(g.join_all([(0, 1, 0), (0, 1, 1)]));
        let l = g.layout();
        assert_eq!(l.width(0), 1);
        assert_eq!(l.runs(0), [run(0, 0, 1), run(1, 0, 1)]);
    }

    #[test]
    fn wire_groups_stay_within_their_limit() {
        let mut g = WireGroups::new(&[40, 40, 1], Some(64));
        assert!(g.join_all([(0, 2, 39)]));
        assert!(!g.join_all([(1, 2, 0)]), "79 wires");
        let l = g.layout();
        assert_eq!((l.group(0), l.group(1)), (Some(0), None), "nothing of the refused join is left");
        assert_eq!(l.width(0), 40);
    }

    #[test]
    fn a_net_past_the_end_of_the_one_it_joins_is_refused() {
        let mut g = WireGroups::new(&[2, 2], None);
        assert!(!g.join_all([(0, 1, 1)]));
        assert_eq!(g.layout().groups(), 0);
    }
}
