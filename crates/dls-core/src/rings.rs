//! Which switch contacts could close a ring.
//!
//! A closed contact passes on to each of its nets what the others drive
//! onto the other. Two contacts side by side would so pass on what each
//! other passes on, and hold a level that nothing drives any more. The
//! contacts that could be part of such a ring are worked out together, as
//! one, by both the simulator and compiled programs; the others, which are
//! nearly all of them in most circuits, each for themselves.

use std::collections::HashMap;

/// The groups of `poles`, each given by the nets of its common pin and of
/// the two it is thrown to, that could close a ring: a pole's number once,
/// in order, with those it shares a net with. A pole is in none of them if
/// no throw of the poles makes a ring through it. (Some are in one though
/// none does.)
pub fn contact_rings(poles: &[[u32; 3]]) -> Vec<Vec<usize>> {
    // A ring goes through a pole from its common net to another, and on
    // through other poles at both: one without them is left out, which
    // may leave the next without.
    let mut on: HashMap<u32, Vec<usize>> = HashMap::new();
    for (p, nets) in poles.iter().enumerate() {
        for net in nets {
            let there = on.entry(*net).or_default();
            if there.last() != Some(&p) {
                there.push(p);
            }
        }
    }
    let mut count: HashMap<u32, usize> = on.iter().map(|(&net, poles)| (net, poles.len())).collect();
    let mut left_in = vec![true; poles.len()];
    let mut look: Vec<usize> = (0..poles.len()).rev().collect();
    while let Some(p) = look.pop() {
        let [c, a, b] = poles[p];
        let shared = |net: u32| count[&net] > 1;
        if !left_in[p] || a == c || b == c || shared(c) && (shared(a) || shared(b)) {
            continue;
        }
        left_in[p] = false;
        for net in distinct(poles[p]) {
            *count.get_mut(&net).expect("every net is counted") -= 1;
            look.extend(on[&net].iter().filter(|&&q| left_in[q]));
        }
    }
    // Those left, with the ones they reach.
    let mut groups = Vec::new();
    for first in 0..poles.len() {
        if !std::mem::take(&mut left_in[first]) {
            continue;
        }
        let mut group = vec![first];
        let mut at = 0;
        while at < group.len() {
            for net in distinct(poles[group[at]]) {
                for &q in &on[&net] {
                    if std::mem::take(&mut left_in[q]) {
                        group.push(q);
                    }
                }
            }
            at += 1;
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}

/// A pole's nets, each once.
fn distinct([c, a, b]: [u32; 3]) -> impl Iterator<Item = u32> {
    [Some(c), (a != c).then_some(a), (b != c && b != a).then_some(b)].into_iter().flatten()
}

/// For each of `nets` nets, the first of those that it is joined to by
/// `closed` contacts, each between two of them.
pub fn joined_nets(nets: usize, closed: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    fn root(of: &mut [usize], mut n: usize) -> usize {
        while of[n] != n {
            of[n] = of[of[n]];
            n = of[n];
        }
        n
    }
    let mut of: Vec<usize> = (0..nets).collect();
    for (a, b) in closed {
        let (a, b) = (root(&mut of, a), root(&mut of, b));
        of[a.max(b)] = a.min(b);
    }
    for n in 0..nets {
        // A net's is an earlier one, which has been brought up already.
        of[n] = of[of[n]];
    }
    of
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_side_by_side_are_a_ring() {
        // Net 0 to 1 by either of two, from net 5 by a third, which is
        // not part of it.
        assert_eq!(contact_rings(&[[5, 0, 6], [0, 1, 7], [0, 1, 8]]), [vec![1, 2]]);
        // Across: the common pin of one at the throw of the other.
        assert_eq!(contact_rings(&[[0, 1, 7], [1, 8, 0]]), [vec![0, 1]]);
        // Round by three.
        assert_eq!(contact_rings(&[[0, 1, 7], [1, 2, 8], [2, 0, 9]]), [vec![0, 1, 2]]);
        // A contact with both ends on a net.
        assert_eq!(contact_rings(&[[0, 0, 1]]), [vec![0]]);
        // Two rings apart.
        assert_eq!(
            contact_rings(&[[0, 1, 10], [2, 3, 11], [0, 1, 12], [2, 3, 13]]),
            [vec![0, 2], vec![1, 3]]
        );
    }

    #[test]
    fn rows_and_chains_of_contacts_are_none() {
        // A row of switches between the same two levels.
        assert!(contact_rings(&[[2, 0, 1], [3, 0, 1], [4, 0, 1]]).is_empty());
        // A chain, and the two switches of a staircase lamp.
        assert!(contact_rings(&[[0, 1, 7], [1, 2, 8], [2, 3, 9]]).is_empty());
        assert!(contact_rings(&[[0, 1, 2], [3, 1, 2]]).is_empty());
        // A pole with its throws on one net.
        assert!(contact_rings(&[[0, 1, 1]]).is_empty());
    }

    #[test]
    fn nets_are_joined_through_others() {
        assert_eq!(joined_nets(6, [(4, 5), (2, 4), (1, 0)].into_iter()), [0, 0, 2, 3, 2, 2]);
        assert_eq!(joined_nets(4, [(2, 3), (1, 2), (0, 1), (0, 3)].into_iter()), [0; 4]);
    }
}
