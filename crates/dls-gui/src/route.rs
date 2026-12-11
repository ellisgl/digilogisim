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
/// end. The middle run is halfway between the pins.
pub fn path(from: GridPos, from_side: Side, to: GridPos, to_side: Side) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    let mid = if from_side.is_horizontal() { (a.x + b.x).div_euclid(2) } else { (a.y + b.y).div_euclid(2) };
    path_via(from, from_side, to, to_side, mid)
}

/// Like [`path`], with the middle run at `mid`: an x position when both
/// pins face sideways, a y position when both face up or down (ignored
/// for L-shaped paths).
pub fn path_via(from: GridPos, from_side: Side, to: GridPos, to_side: Side, mid: i32) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    let corners = match (from_side.is_horizontal(), to_side.is_horizontal()) {
        (true, true) => vec![GridPos::new(mid, a.y), GridPos::new(mid, b.y)],
        (false, false) => vec![GridPos::new(a.x, mid), GridPos::new(b.x, mid)],
        (true, false) => vec![GridPos::new(b.x, a.y)],
        (false, true) => vec![GridPos::new(a.x, b.y)],
    };
    let mut pts = vec![from, a];
    pts.extend(corners);
    pts.push(b);
    pts.push(to);
    simplify(pts)
}

/// Part bodies, and wire runs already drawn, so later wires can avoid
/// running through parts or along other nets.
#[derive(Default)]
struct Occupancy {
    /// (x, y0, y1, net) with y0 <= y1.
    vertical: Vec<(i32, i32, i32, usize)>,
    /// (y, x0, x1, net) with x0 <= x1.
    horizontal: Vec<(i32, i32, i32, usize)>,
    /// Part bodies as (min, max) corners. Wires may not cross a body or run
    /// along its edges (where pins are). Routes only test the legs between
    /// the one-unit stubs, so a wire still reaches its own pins.
    bodies: Vec<(GridPos, GridPos)>,
}

impl Occupancy {
    fn add(&mut self, pts: &[GridPos], net: usize) {
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a.x == b.x {
                self.vertical.push((a.x, a.y.min(b.y), a.y.max(b.y), net));
            } else if a.y == b.y {
                self.horizontal.push((a.y, a.x.min(b.x), a.x.max(b.x), net));
            }
        }
    }

    /// True if a vertical run at x between y0 and y1 crosses no part body
    /// and runs along no other net.
    fn column_free(&self, x: i32, y0: i32, y1: i32, net: usize) -> bool {
        let (lo, hi) = (y0.min(y1), y0.max(y1));
        !self.vertical.iter().any(|&(vx, a, b, n)| n != net && vx == x && a.max(lo) <= b.min(hi))
            && !self.bodies.iter().any(|&(min, max)| min.x <= x && x <= max.x && lo <= max.y && hi >= min.y)
    }

    /// True if a horizontal run at y between x0 and x1 crosses no part
    /// body and runs along no other net.
    fn row_free(&self, y: i32, x0: i32, x1: i32, net: usize) -> bool {
        let (lo, hi) = (x0.min(x1), x0.max(x1));
        !self.horizontal.iter().any(|&(hy, a, b, n)| n != net && hy == y && a.max(lo) <= b.min(hi))
            && !self.bodies.iter().any(|&(min, max)| min.y <= y && y <= max.y && lo <= max.x && hi >= min.x)
    }
}

/// Candidates from `start` outward (start, +1, -1, +2, ...) within lo..=hi.
fn outward(start: i32, lo: i32, hi: i32) -> impl Iterator<Item = i32> {
    let span = (hi - lo).max(0);
    (0..=2 * span + 1)
        .map(move |i| if i % 2 == 1 { start + (i + 1) / 2 } else { start - i / 2 })
        .filter(move |&v| v >= lo && v <= hi)
}

/// An L-shaped path between a sideways pin and an up / down pin. If the
/// L's legs would run along another net, a dogleg through a free column
/// (or row) is used instead.
fn l_route(
    occupied: &Occupancy,
    net: usize,
    from: GridPos,
    from_side: Side,
    to: GridPos,
    to_side: Side,
) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    if from_side.is_horizontal() {
        // Across along a.y, then up / down along b.x.
        if occupied.row_free(a.y, a.x, b.x, net) && occupied.column_free(b.x, a.y, b.y, net) {
            return path(from, from_side, to, to_side);
        }
        let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
        if let Some(x) = outward((a.x + b.x).div_euclid(2), lo, hi)
            .find(|&x| occupied.column_free(x, a.y, b.y, net) && occupied.row_free(b.y, x, b.x, net))
        {
            return simplify(vec![from, a, GridPos::new(x, a.y), GridPos::new(x, b.y), b, to]);
        }
    } else {
        // Up / down along a.x, then across along b.y.
        if occupied.column_free(a.x, a.y, b.y, net) && occupied.row_free(b.y, a.x, b.x, net) {
            return path(from, from_side, to, to_side);
        }
        let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
        if let Some(y) = outward((a.y + b.y).div_euclid(2), lo, hi)
            .find(|&y| occupied.row_free(y, a.x, b.x, net) && occupied.column_free(b.x, y, b.y, net))
        {
            return simplify(vec![from, a, GridPos::new(a.x, y), GridPos::new(b.x, y), b, to]);
        }
    }
    path(from, from_side, to, to_side)
}

/// True if `p` lies on the polyline.
fn on_polyline(p: GridPos, pts: &[GridPos]) -> bool {
    pts.windows(2).any(|w| {
        let (a, b) = (w[0], w[1]);
        (a.x == b.x && p.x == a.x && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y))
            || (a.y == b.y && p.y == a.y && p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x))
    })
}

/// Points where branches of one net split: interior corners of one
/// branch that lie on another branch.
fn junctions(branches: &[Branch], root: GridPos) -> Vec<GridPos> {
    let mut out = Vec::new();
    for (i, b) in branches.iter().enumerate() {
        for &v in &b.points[1..b.points.len().saturating_sub(1)] {
            if v != root
                && !out.contains(&v)
                && branches.iter().enumerate().any(|(j, o)| j != i && on_polyline(v, &o.points))
            {
                out.push(v);
            }
        }
    }
    out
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

/// A detour below the parts (see [`detour`]) whose vertical legs and row
/// are free of other nets and of part bodies: tries rows from `base` down,
/// and for each, exit and entry columns stepping away from the pins.
/// Falls back to the plain detour at `base`.
fn free_detour(
    occupied: &Occupancy,
    net: usize,
    (from, from_side): (GridPos, Side),
    (to, to_side): (GridPos, Side),
    rows: impl Iterator<Item = i32>,
    base: i32,
) -> Vec<GridPos> {
    let a = from + from_side.normal();
    let b = to + to_side.normal();
    let column = |start: GridPos, dir: i32, y: i32| {
        (0..8).map(|i| start.x + dir * i).find(|&x| {
            occupied.column_free(x, start.y, y, net) && occupied.row_free(start.y, start.x, x, net)
        })
    };
    for y in rows {
        if let Some(xa) = column(a, from_side.normal().x, y)
            && let Some(xb) = column(b, to_side.normal().x, y)
            && occupied.row_free(y, xa, xb, net)
        {
            return simplify(vec![
                from,
                a,
                GridPos::new(xa, a.y),
                GridPos::new(xa, y),
                GridPos::new(xb, y),
                GridPos::new(xb, b.y),
                b,
                to,
            ]);
        }
    }
    detour(from, from_side, to, to_side, base)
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
    let mut occupied = Occupancy::default();
    for entry in file.parts.values() {
        let placed = Placed::of(entry);
        occupied.bodies.push((placed.pos, placed.pos + placed.symbol.size));
    }
    for (net_index, (net, mut ends)) in ends.into_iter().enumerate() {
        if ends.len() < 2 {
            continue;
        }
        // Root: the first driver (outputs before inputs), stable by name.
        let root_index = ends.iter().position(|e| e.driver).unwrap_or(0);
        let root = ends.remove(root_index);
        // Branches of one net share their trunk column / detour row.
        let mut trunk: Option<i32> = None;
        let mut detour_row: Option<i32> = None;
        let mut branches = Vec::with_capacity(ends.len());
        for e in ends {
            let a = root.pos + root.side.normal();
            let b = e.pos + e.side.normal();
            // Route under everything between the two pins, on free rows
            // and columns. Branches of one net try their shared row first.
            let base = root.bottom.max(e.bottom) + 2;
            let under = |occupied: &Occupancy, first: Option<i32>| {
                let rows = first.filter(|&y| y >= base).into_iter().chain(base..base + 40);
                free_detour(occupied, net_index, (root.pos, root.side), (e.pos, e.side), rows, base)
            };
            let points = if is_backward(root.pos, root.side, e.pos, e.side) {
                let points = under(&occupied, detour_row);
                detour_row = points.iter().map(|p| p.y).max();
                points
            } else if root.side.is_horizontal() && e.side.is_horizontal() && a.y != b.y {
                // A Z: across, a vertical trunk, across. All three legs must
                // be clear; branches of one net share the trunk.
                let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
                let clear = |x: i32| {
                    occupied.column_free(x, a.y, b.y, net_index)
                        && occupied.row_free(a.y, a.x, x, net_index)
                        && occupied.row_free(b.y, x, b.x, net_index)
                };
                let chosen = trunk
                    .filter(|&x| x >= lo && x <= hi && clear(x))
                    .or_else(|| outward((a.x + b.x).div_euclid(2), lo, hi).find(|&x| clear(x)));
                match chosen {
                    Some(x) => {
                        trunk = Some(x);
                        path_via(root.pos, root.side, e.pos, e.side, x)
                    }
                    None => under(&occupied, None),
                }
            } else if !root.side.is_horizontal() && !e.side.is_horizontal() && a.x != b.x {
                let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
                let y = outward((a.y + b.y).div_euclid(2), lo, hi)
                    .find(|&y| {
                        occupied.row_free(y, a.x, b.x, net_index)
                            && occupied.column_free(a.x, a.y, y, net_index)
                            && occupied.column_free(b.x, y, b.y, net_index)
                    })
                    .unwrap_or((a.y + b.y).div_euclid(2));
                path_via(root.pos, root.side, e.pos, e.side, y)
            } else if root.side.is_horizontal() != e.side.is_horizontal() {
                l_route(&occupied, net_index, root.pos, root.side, e.pos, e.side)
            } else {
                path(root.pos, root.side, e.pos, e.side)
            };
            occupied.add(&points, net_index);
            branches.push(Branch { points, sink: e.pin });
        }
        let junctions = junctions(&branches, root.pos);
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
    fn nets_get_separate_trunks() {
        use dls_format::{CircuitFile, PartEntry, PartKind};
        // Two switches stacked on the left, two 2-input gates on the right,
        // each switch feeding both gates: the classic half adder layout.
        let mut f = CircuitFile::new("t");
        f.nets.insert("a".into(), 1);
        f.nets.insert("b".into(), 1);
        let mut part = |name: &str, kind: PartKind, pos: (i32, i32), pins: &[(&str, &str)]| {
            let mut e = PartEntry::new(kind);
            e.pos = Some(pos);
            e.pins = pins.iter().map(|(p, n)| (p.to_string(), n.to_string())).collect();
            f.parts.insert(name.into(), e);
        };
        let switch = || PartKind::Input { width: 1, initial: None };
        part("in_a", switch(), (0, 0), &[("out", "a")]);
        part("in_b", switch(), (0, 6), &[("out", "b")]);
        part("and", PartKind::And { inputs: 2, width: 1 }, (12, 0), &[("in0", "a"), ("in1", "b")]);
        part("xor", PartKind::Xor { inputs: 2, width: 1 }, (12, 8), &[("in0", "a"), ("in1", "b")]);
        let routes = route_all(&f);
        let mut occupancy = Occupancy::default();
        for (i, r) in routes.iter().enumerate() {
            for b in &r.branches {
                for w in b.points.windows(2) {
                    if w[0].x == w[1].x {
                        assert!(
                            occupancy.column_free(w[0].x, w[0].y, w[1].y, i),
                            "net {} overlaps another",
                            r.net
                        );
                    }
                }
                occupancy.add(&b.points, i);
            }
        }
        // Each net splits once, at its trunk.
        for r in &routes {
            assert_eq!(r.junctions.len(), 1, "{}: {:?}", r.net, r.junctions);
        }
    }

    #[test]
    fn l_routes_dogleg_around_other_nets() {
        // Another net already runs up column 10 from y=10 to y=3.
        let mut occ = Occupancy::default();
        occ.add(&[g(10, 10), g(10, 3)], 0);
        // A right-facing pin at (0, 8) into a bottom pin at (10, 2): the
        // direct L would run up column 10 too.
        let p = l_route(&occ, 1, g(0, 8), Side::Right, g(10, 2), Side::Bottom);
        // Every leg but the fixed one-unit stub into the pin avoids it.
        for w in p[..p.len() - 1].windows(2) {
            if w[0].x == w[1].x {
                assert!(occ.column_free(w[0].x, w[0].y, w[1].y, 1), "{p:?}");
            }
        }
        assert_eq!((p[0], *p.last().unwrap()), (g(0, 8), g(10, 2)));
    }

    #[test]
    fn wires_avoid_part_bodies() {
        let mut occ = Occupancy::default();
        occ.bodies.push((g(5, 0), g(9, 4)));
        assert!(!occ.column_free(7, -2, 6, 0), "through the body");
        assert!(!occ.column_free(5, -2, 6, 0), "along the left edge, where pins are");
        assert!(occ.column_free(4, -2, 6, 0), "one unit away");
        assert!(!occ.row_free(4, 0, 12, 0), "along the bottom edge");
        assert!(occ.row_free(5, 0, 12, 0));
        assert!(occ.row_free(2, 10, 12, 0), "beside it");
    }

    #[test]
    fn detours_take_separate_columns() {
        // Another net already runs down the column just right of the pin.
        let mut occ = Occupancy::default();
        occ.add(&[g(11, 0), g(11, 20)], 0);
        let p = free_detour(&occ, 1, (g(10, 2), Side::Right), (g(0, 2), Side::Left), 8..20, 8);
        for w in p.windows(2) {
            if w[0].x == w[1].x && w[0].y != w[1].y {
                assert!(occ.column_free(w[0].x, w[0].y, w[1].y, 1), "{p:?}");
            }
        }
        assert_eq!((p[0], *p.last().unwrap()), (g(10, 2), g(0, 2)));
    }

    #[test]
    fn outward_order() {
        assert_eq!(outward(5, 3, 8).collect::<Vec<_>>(), vec![5, 6, 4, 7, 3, 8]);
    }

    #[test]
    fn distance() {
        assert_eq!(distance_to_segment(2.0, 1.0, g(0, 0), g(4, 0)), 1.0);
        assert_eq!(distance_to_segment(7.0, 4.0, g(0, 0), g(4, 0)), 5.0);
    }
}
