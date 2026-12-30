//! Static checks on a built circuit.

use crate::circuit::PartId;
use crate::component::PinDir;
use crate::sim::Simulator;

/// Finds combinational loops: groups of parts where a signal can travel
/// from a part's output back to its own input without passing through a
/// sequential part (register, flip-flop, clock).
///
/// Each loop is returned as a sorted list of the parts in it. Loops are not
/// always mistakes (an SR latch built from NAND gates is one), so callers
/// should report them as warnings.
pub fn combinational_loops(sim: &Simulator) -> Vec<Vec<PartId>> {
    let n = sim.part_count();
    // The kinds of pins of the parts with pass pins, and whether those are
    // contacts, not taps that only join wires.
    let passes: Vec<Option<(Vec<PinDir>, bool)>> = (0..n)
        .map(|p| {
            let component = sim.part_component(p);
            let dirs: Vec<PinDir> = component.pins().iter().map(|pin| pin.dir).collect();
            dirs.contains(&PinDir::Pass).then(|| (dirs, component.joins().is_none()))
        })
        .collect();
    // Whether what `p` drives onto `net`, which `r` reads, goes on through
    // `r`. Switch contacts read and drive the same nets, passing on only
    // what others drive: one is not a loop by itself, nor are several in a
    // row or side by side. A relay's coil moves its contacts later.
    let leads_on = |p: usize, r: usize, net: u32| {
        let Some((dirs, contacts)) = &passes[r] else { return true };
        if !contacts {
            return p != r;
        }
        let from_contact = matches!(&passes[p], Some((_, true)));
        let moves_later = !sim.part_component(r).contacts().is_empty();
        let mut on_net = dirs.iter().zip(sim.part_pin_nets(r)).filter(|&(_, n)| n == net).peekable();
        if on_net.peek().is_none() {
            // It reads a net made of this one's bits.
            return p != r && !moves_later;
        }
        on_net.any(|(&dir, _)| if dir == PinDir::Pass { !from_contact } else { !moves_later && p != r })
    };
    // Edge p -> r when p's output feeds r's input and p is combinational.
    let adjacency: Vec<Vec<u32>> = (0..n)
        .map(|p| {
            if sim.part_component(p).is_sequential() {
                return Vec::new();
            }
            let mut out: Vec<u32> = Vec::new();
            for net in sim.part_output_nets(p) {
                out.extend(sim.net_readers(net).filter(|&r| leads_on(p, r as usize, net)));
            }
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect();

    strongly_connected_components(&adjacency)
        .into_iter()
        .filter(|scc| scc.len() > 1 || adjacency[scc[0] as usize].contains(&scc[0]))
        .map(|mut scc| {
            scc.sort_unstable();
            scc.into_iter().map(PartId).collect()
        })
        .collect()
}

/// Strongly connected components of a directed graph given as adjacency
/// lists, each component listed after every component it reaches (sinks
/// first). Tarjan's algorithm, iterative so a million-part chain cannot
/// overflow the stack.
pub fn strongly_connected_components(adj: &[Vec<u32>]) -> Vec<Vec<u32>> {
    const UNVISITED: u32 = u32::MAX;
    let n = adj.len();
    let mut index = vec![UNVISITED; n];
    let mut lowlink = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut sccs = Vec::new();
    let mut next = 0u32;
    // (node, next edge to look at)
    let mut calls: Vec<(u32, usize)> = Vec::new();

    for root in 0..n as u32 {
        if index[root as usize] != UNVISITED {
            continue;
        }
        // Push `root` as the first "call".
        let mut pending = Some(root);
        loop {
            if let Some(w) = pending.take() {
                let wi = w as usize;
                index[wi] = next;
                lowlink[wi] = next;
                next += 1;
                stack.push(w);
                on_stack[wi] = true;
                calls.push((w, 0));
            }
            let Some(&(v, edge)) = calls.last() else { break };
            let vi = v as usize;
            if let Some(&w) = adj[vi].get(edge) {
                calls.last_mut().unwrap().1 += 1;
                let wi = w as usize;
                if index[wi] == UNVISITED {
                    pending = Some(w);
                } else if on_stack[wi] {
                    lowlink[vi] = lowlink[vi].min(index[wi]);
                }
            } else {
                calls.pop();
                if let Some(&(u, _)) = calls.last() {
                    lowlink[u as usize] = lowlink[u as usize].min(lowlink[vi]);
                }
                if lowlink[vi] == index[vi] {
                    let mut scc = Vec::new();
                    loop {
                        let w = stack.pop().unwrap();
                        on_stack[w as usize] = false;
                        scc.push(w);
                        if w == v {
                            break;
                        }
                    }
                    sccs.push(scc);
                }
            }
        }
    }
    sccs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut v: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
        for s in &mut v {
            s.sort();
        }
        v.sort();
        v
    }

    #[test]
    fn finds_cycles() {
        // 0 -> 1 -> 2 -> 0, 3 -> 3, 4 -> 0
        let adj = vec![vec![1], vec![2], vec![0], vec![3], vec![0]];
        assert_eq!(sorted(strongly_connected_components(&adj)), vec![vec![0, 1, 2], vec![3], vec![4]]);
    }

    #[test]
    fn long_chain_does_not_overflow() {
        let n = 200_000;
        let adj: Vec<Vec<u32>> = (0..n).map(|i| vec![(i + 1) % n]).collect();
        let sccs = strongly_connected_components(&adj);
        assert_eq!(sccs.len(), 1);
        assert_eq!(sccs[0].len(), n as usize);
    }
}
