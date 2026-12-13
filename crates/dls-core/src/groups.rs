//! Nets that are the same wires, laid out together.
//!
//! A two-way bus tap joins each of its field nets to a run of its bus's
//! bits: they are the same wires. [`NetGroups`] collects such joins and
//! gives every net a place in its group, so that a group can be kept as
//! one run of bits and each of its nets as a part of it. The interactive
//! simulator and the compiled kernel both lay joined nets out this way.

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
}
