//! Keeps wires drawn by hand in shape when the pins at their ends move:
//! the corner next to a pin that moved goes along with it, so that runs
//! that were straight stay straight.

use std::collections::BTreeMap;

use dls_format::CircuitFile;

use crate::route::net_ends;
use crate::symbol::GridPos;

/// Where each wire with points of its own begins and ends, by its key in
/// the file's `wires`.
pub type Ends = BTreeMap<String, (GridPos, GridPos)>;

/// The ends of the wires of `file` that are drawn by hand.
pub fn drawn_ends(file: &CircuitFile) -> Ends {
    let mut found = Ends::new();
    if file.wires.values().all(|w| w.via.is_none()) {
        return found;
    }
    for ends in net_ends(file).values() {
        let root = &ends[crate::route::root_of(ends)];
        for end in ends {
            let key = end.pin.to_string();
            if file.wires.get(&key).is_some_and(|w| w.via.is_some()) {
                found.insert(key, (root.pos, end.pos));
            }
        }
    }
    found
}

/// Has the wires of `file` drawn by hand follow their pins, whose places
/// were `before`.
pub fn follow(file: &mut CircuitFile, before: &Ends) {
    for (key, (root, sink)) in drawn_ends(file) {
        let Some(&(old_root, old_sink)) = before.get(&key) else { continue };
        let Some(via) = file.wires.get_mut(&key).and_then(|w| w.via.as_mut()) else { continue };
        let (at_root, at_sink) = (root - old_root, sink - old_sink);
        if at_root == at_sink {
            via.iter_mut().for_each(|p| *p = (p.0 + at_root.x, p.1 + at_root.y));
            continue;
        }
        let mut points = vec![old_root];
        points.extend(via.iter().map(|&p| GridPos::from(p)));
        points.push(old_sink);
        move_last(&mut points, at_sink);
        points.reverse();
        move_last(&mut points, at_root);
        points.reverse();
        *via = points[1..points.len() - 1].iter().map(|p| (p.x, p.y)).collect();
    }
}

/// Which way a run goes.
#[derive(Clone, Copy, PartialEq)]
enum Run {
    Across,
    Down,
    Slanted,
}

/// Which way the run after point `i` goes. One without length, as when a
/// pin is moved over a corner, turns from the one before it.
fn run(points: &[GridPos], i: usize) -> Run {
    let (a, b) = (points[i], points[i + 1]);
    match (a.x == b.x, a.y == b.y) {
        (true, true) if i == 0 => Run::Across,
        (true, true) => match run(points, i - 1) {
            Run::Across => Run::Down,
            _ => Run::Across,
        },
        (true, false) => Run::Down,
        (false, true) => Run::Across,
        (false, false) => Run::Slanted,
    }
}

/// Moves the last of `points` by `by`, and those before it as far as it
/// takes to keep the runs between them straight. The first one stays: a
/// wire that is straight up to there gets a step in its first run.
fn move_last(points: &mut Vec<GridPos>, by: GridPos) {
    let runs: Vec<Run> = (0..points.len() - 1).map(|i| run(points, i)).collect();
    let mut shift = by;
    for i in (0..points.len()).rev() {
        if i + 1 < points.len() {
            shift = match runs[i] {
                Run::Across => GridPos::new(0, shift.y),
                Run::Down => GridPos::new(shift.x, 0),
                Run::Slanted => GridPos::default(),
            };
        }
        if shift == GridPos::default() {
            return;
        }
        if i > 0 {
            points[i] = points[i] + shift;
        }
    }
    let (a, b) = (points[0], points[1]);
    let step = if runs[0] == Run::Across {
        let x = (a.x + b.x).div_euclid(2);
        [GridPos::new(x, a.y), GridPos::new(x, b.y)]
    } else {
        let y = (a.y + b.y).div_euclid(2);
        [GridPos::new(a.x, y), GridPos::new(b.x, y)]
    };
    points.splice(1..1, step);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(of: &[(i32, i32)]) -> Vec<GridPos> {
        of.iter().map(|&p| p.into()).collect()
    }

    fn moved(of: &[(i32, i32)], by: (i32, i32)) -> Vec<(i32, i32)> {
        let mut points = points(of);
        move_last(&mut points, by.into());
        points.iter().map(|p| (p.x, p.y)).collect()
    }

    #[test]
    fn the_corner_next_to_a_pin_goes_with_it() {
        // Down to a pin, and across to one.
        assert_eq!(moved(&[(0, 0), (5, 0), (5, 5)], (2, 3)), [(0, 0), (7, 0), (7, 8)]);
        assert_eq!(moved(&[(0, 0), (4, 0), (4, 5), (9, 5)], (2, 3)), [(0, 0), (4, 0), (4, 8), (11, 8)]);
        // Two points on one run.
        assert_eq!(moved(&[(0, 0), (0, 5), (4, 5), (9, 5)], (0, 2)), [(0, 0), (0, 7), (4, 7), (9, 7)]);
        // A run the user drew slanting stays as it starts.
        assert_eq!(moved(&[(0, 0), (4, 0), (9, 5)], (1, 1)), [(0, 0), (4, 0), (10, 6)]);
    }

    #[test]
    fn a_straight_wire_gets_a_step() {
        assert_eq!(moved(&[(0, 0), (4, 0), (8, 0)], (1, 3)), [(0, 0), (2, 0), (2, 3), (4, 3), (9, 3)]);
        assert_eq!(moved(&[(0, 0), (0, 8)], (3, 0)), [(0, 0), (0, 4), (3, 4), (3, 8)]);
        assert_eq!(moved(&[(0, 0), (8, 0)], (2, 0)), [(0, 0), (10, 0)], "along itself it only grows");
    }

    /// Dragged step by step, any way and over its own corners, a wire
    /// keeps all its runs straight and its other end in place.
    #[test]
    fn a_dragged_wire_never_slants() {
        let mut random = 1u32;
        let mut next = |n: u32| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (random >> 16) % n
        };
        for start in [
            points(&[(0, 0), (6, 0), (6, 5)]),
            points(&[(0, 0), (4, 0), (4, 5), (9, 5)]),
            points(&[(0, 0), (4, 0), (8, 0)]),
            points(&[(0, 0), (0, 3)]),
        ] {
            let mut wire = start.clone();
            for _ in 0..2000 {
                let end = *wire.last().unwrap();
                let by = GridPos::new(next(3) as i32 - 1, next(3) as i32 - 1);
                move_last(&mut wire, by);
                assert_eq!((wire[0], *wire.last().unwrap()), (start[0], end + by));
                assert!(wire.windows(2).all(|w| w[0].x == w[1].x || w[0].y == w[1].y), "{wire:?}");
                assert!(wire.len() <= start.len() + 2, "{wire:?}");
            }
        }
    }
}
