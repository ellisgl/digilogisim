//! Automatic wire drawing: each net is drawn as orthogonal branches from
//! its driver pin to every other pin on it.

use dls_core::PinDir;
use dls_format::CircuitFile;

use crate::model::PinRef;
use crate::symbol::{GridPos, Placed, Side};

/// One drawn connection from a net's root pin to one other pin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// The pin this branch ends at. Deleting the branch disconnects it.
    pub sink: PinRef,
    /// Polyline from the root pin to the sink pin.
    pub points: Vec<GridPos>,
}

/// How a whole net is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRoute {
    pub net: String,
    pub root: PinRef,
    pub branches: Vec<Branch>,
    /// Where branches split, for junction dots.
    pub junctions: Vec<GridPos>,
}

struct End {
    pin: PinRef,
    pos: GridPos,
    side: Side,
    driver: bool,
    /// Bottom edge of the part's body.
    bottom: i32,
}

/// Removes repeated points and points in the middle of straight runs.
fn simplify(points: Vec<GridPos>) -> Vec<GridPos> {
    let mut out: Vec<GridPos> = Vec::with_capacity(points.len());
    for p in points {
        if out.last() == Some(&p) {
            continue;
        }
        if out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let collinear = (a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y);
            if collinear {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// An orthogonal path from `from` (leaving along `from_side`) to `to`
/// (arriving from `to_side`), with one grid unit of straight stub at each
/// end.
pub fn path(from: GridPos, from_side: Side, to: GridPos, to_side: Side) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    let mid = match (from_side.is_horizontal(), to_side.is_horizontal()) {
        (true, true) => {
            let mx = (a.x + b.x).div_euclid(2);
            vec![GridPos::new(mx, a.y), GridPos::new(mx, b.y)]
        }
        (false, false) => {
            let my = (a.y + b.y).div_euclid(2);
            vec![GridPos::new(a.x, my), GridPos::new(b.x, my)]
        }
        (true, false) => vec![GridPos::new(b.x, a.y)],
        (false, true) => vec![GridPos::new(a.x, b.y)],
    };
    let mut pts = vec![from, a];
    pts.extend(mid);
    pts.push(b);
    pts.push(to);
    simplify(pts)
}

/// True when both pins face away from each other horizontally (a feedback
/// wire from an output back to an input on its left).
fn is_backward(from: GridPos, from_side: Side, to: GridPos, to_side: Side) -> bool {
    from_side.is_horizontal()
        && to_side.is_horizontal()
        && from_side.normal().x * (to.x - from.x) < 0
        && to_side.normal().x * (from.x - to.x) < 0
}

/// A path that leaves `from`, drops to row `y` (below the parts), runs
/// across, and comes back up into `to`.
pub fn detour(from: GridPos, from_side: Side, to: GridPos, to_side: Side, y: i32) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    simplify(vec![from, a, GridPos::new(a.x, y), GridPos::new(b.x, y), b, to])
}

/// Routes every net in the file.
pub fn route_all(file: &CircuitFile) -> Vec<NetRoute> {
    use std::collections::BTreeMap;
    let mut ends: BTreeMap<&str, Vec<End>> = BTreeMap::new();
    for (part, entry) in &file.parts {
        let placed = Placed::of(entry);
        for (pin, net) in &entry.pins {
            let Some(geom) = placed.symbol.pin(pin) else { continue };
            ends.entry(net.as_str()).or_default().push(End {
                pin: PinRef::new(part, pin),
                pos: placed.pos + geom.offset,
                side: geom.side,
                driver: geom.dir != PinDir::In,
                bottom: placed.pos.y + placed.symbol.size.y,
            });
        }
    }
    let mut routes = Vec::new();
    for (net, mut ends) in ends {
        if ends.len() < 2 {
            continue;
        }
        // Root: the first driver (outputs before inputs), stable by name.
        let root_index = ends.iter().position(|e| e.driver).unwrap_or(0);
        let root = ends.remove(root_index);
        let branches: Vec<Branch> = ends
            .into_iter()
            .map(|e| {
                let points = if is_backward(root.pos, root.side, e.pos, e.side) {
                    detour(root.pos, root.side, e.pos, e.side, root.bottom.max(e.bottom) + 2)
                } else {
                    path(root.pos, root.side, e.pos, e.side)
                };
                Branch { points, sink: e.pin }
            })
            .collect();
        let junctions = if branches.len() > 1 { vec![root.pos + root.side.normal()] } else { Vec::new() };
        routes.push(NetRoute { net: net.to_string(), root: root.pin, branches, junctions });
    }
    routes
}

/// Distance from point (x, y) to the segment a-b, in grid units.
pub fn distance_to_segment(x: f32, y: f32, a: GridPos, b: GridPos) -> f32 {
    let (ax, ay, bx, by) = (a.x as f32, a.y as f32, b.x as f32, b.y as f32);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 { 0.0 } else { (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0) };
    let (px, py) = (ax + t * dx, ay + t * dy);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(x: i32, y: i32) -> GridPos {
        GridPos::new(x, y)
    }

    #[test]
    fn straight_and_z_paths() {
        // Facing pins on the same row: a straight line.
        assert_eq!(path(g(0, 0), Side::Right, g(6, 0), Side::Left), vec![g(0, 0), g(6, 0)]);
        // Different rows: a Z through the middle.
        assert_eq!(path(g(0, 0), Side::Right, g(6, 4), Side::Left), vec![g(0, 0), g(3, 0), g(3, 4), g(6, 4)]);
        // Into a bottom pin: an L.
        assert_eq!(path(g(0, 0), Side::Right, g(5, 3), Side::Bottom), vec![g(0, 0), g(5, 0), g(5, 3)]);
    }

    #[test]
    fn every_segment_is_orthogonal() {
        let sides = [Side::Left, Side::Right, Side::Top, Side::Bottom];
        for &s1 in &sides {
            for &s2 in &sides {
                let p = path(g(-3, 2), s1, g(7, -5), s2);
                for w in p.windows(2) {
                    assert!(w[0].x == w[1].x || w[0].y == w[1].y, "{s1:?} {s2:?} {p:?}");
                }
                assert_eq!((p[0], *p.last().unwrap()), (g(-3, 2), g(7, -5)));
            }
        }
    }

    #[test]
    fn feedback_wires_go_around_underneath() {
        assert!(is_backward(g(10, 2), Side::Right, g(0, 2), Side::Left));
        assert!(!is_backward(g(0, 2), Side::Right, g(10, 2), Side::Left));
        assert_eq!(
            detour(g(10, 2), Side::Right, g(0, 2), Side::Left, 8),
            vec![g(10, 2), g(11, 2), g(11, 8), g(-1, 8), g(-1, 2), g(0, 2)]
        );
    }

    #[test]
    fn distance() {
        assert_eq!(distance_to_segment(2.0, 1.0, g(0, 0), g(4, 0)), 1.0);
        assert_eq!(distance_to_segment(7.0, 4.0, g(0, 0), g(4, 0)), 5.0);
    }
}
