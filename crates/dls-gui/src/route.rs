//! Wire drawing: each net is drawn as branches from its driver pin to
//! every other pin on it. A branch drawn by hand goes through its points;
//! the rest are routed automatically, orthogonally, around parts and the
//! wires already drawn.

use std::collections::BTreeMap;

use dls_format::{CircuitFile, Corners};

use crate::model::PinRef;
use crate::symbol::{GridPos, Placed, Side};

/// One drawn connection from a net's root pin to one other pin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// The pin this branch ends at. Deleting the branch disconnects it.
    pub sink: PinRef,
    /// Polyline from the root pin to the sink pin.
    pub points: Vec<GridPos>,
    /// Drawn by hand, through points in the file.
    pub drawn: bool,
    pub corners: Corners,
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

/// A connected pin.
pub(crate) struct End {
    pub pin: PinRef,
    pub pos: GridPos,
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

impl Occupancy {
    /// True if the path's legs between its end stubs cross no part body
    /// and run along no other net.
    fn is_clean(&self, pts: &[GridPos], net: usize) -> bool {
        if pts.len() < 2 {
            return true;
        }
        // Trim one unit at each end: the stubs touch the parts' own edges.
        let toward =
            |a: GridPos, b: GridPos| GridPos::new(a.x + (b.x - a.x).signum(), a.y + (b.y - a.y).signum());
        let mut legs = pts.to_vec();
        let last = legs.len() - 1;
        legs[0] = toward(pts[0], pts[1]);
        legs[last] = toward(pts[last], pts[last - 1]);
        legs.windows(2).all(|w| {
            let (a, b) = (w[0], w[1]);
            if a.x == b.x { self.column_free(a.x, a.y, b.y, net) } else { self.row_free(a.y, a.x, b.x, net) }
        })
    }
}

/// Grid search for a path around part bodies and other nets' wires, for
/// when the usual shapes do not fit.
struct Search {
    min: GridPos,
    w: i32,
    h: i32,
    /// Points inside or on the edge of a part body.
    blocked: Vec<bool>,
    /// Owner of each unit edge to the right / downward of a point: a net
    /// index, NONE, or MANY.
    right: Vec<u32>,
    down: Vec<u32>,
}

const NONE: u32 = u32::MAX;
const MANY: u32 = u32::MAX - 1;
/// Grid points beyond the parts the search may use.
const MARGIN: i32 = 12;
/// Most points the search may visit for one wire.
const MAX_VISITS: usize = 400_000;

impl Search {
    fn new(file_bodies: &[(GridPos, GridPos)], pins: impl Iterator<Item = GridPos>) -> Search {
        let mut lo = GridPos::new(i32::MAX, i32::MAX);
        let mut hi = GridPos::new(i32::MIN, i32::MIN);
        let mut grow = |p: GridPos| {
            lo = GridPos::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = GridPos::new(hi.x.max(p.x), hi.y.max(p.y));
        };
        for &(a, b) in file_bodies {
            grow(a);
            grow(b);
        }
        pins.for_each(&mut grow);
        if lo.x > hi.x {
            lo = GridPos::new(0, 0);
            hi = lo;
        }
        let min = GridPos::new(lo.x - MARGIN, lo.y - MARGIN);
        let (w, h) = (hi.x - lo.x + 2 * MARGIN + 1, hi.y - lo.y + 2 * MARGIN + 1);
        let n = (w * h) as usize;
        let mut search =
            Search { min, w, h, blocked: vec![false; n], right: vec![NONE; n], down: vec![NONE; n] };
        for &(a, b) in file_bodies {
            for y in a.y..=b.y {
                for x in a.x..=b.x {
                    if let Some(i) = search.index(GridPos::new(x, y)) {
                        search.blocked[i] = true;
                    }
                }
            }
        }
        search
    }

    fn index(&self, p: GridPos) -> Option<usize> {
        let (x, y) = (p.x - self.min.x, p.y - self.min.y);
        (x >= 0 && y >= 0 && x < self.w && y < self.h).then(|| (y * self.w + x) as usize)
    }

    /// Records a drawn path's unit edges as `net`'s.
    fn add(&mut self, pts: &[GridPos], net: usize) {
        for seg in pts.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            if a.x != b.x && a.y != b.y {
                continue; // a slanting run of a wire drawn by hand
            }
            let (step, n) = if a.x == b.x {
                (GridPos::new(0, (b.y - a.y).signum()), (b.y - a.y).abs())
            } else {
                (GridPos::new((b.x - a.x).signum(), 0), (b.x - a.x).abs())
            };
            let mut p = a;
            for _ in 0..n {
                let q = p + step;
                // The edge is stored at its top / left end.
                let (at, horizontal) = (GridPos::new(p.x.min(q.x), p.y.min(q.y)), step.y == 0);
                if let Some(i) = self.index(at) {
                    let owner = if horizontal { &mut self.right[i] } else { &mut self.down[i] };
                    *owner = match *owner {
                        NONE => net as u32,
                        o if o == net as u32 => o,
                        _ => MANY,
                    };
                }
                p = q;
            }
        }
    }

    /// The owner of the unit edge from `p` one step along `d`.
    fn edge(&self, p: GridPos, d: GridPos) -> u32 {
        let at = GridPos::new(p.x.min(p.x + d.x), p.y.min(p.y + d.y));
        match self.index(at) {
            Some(i) if d.y == 0 => self.right[i],
            Some(i) => self.down[i],
            None => NONE,
        }
    }

    /// The cheapest path from pin `from` to pin `to`, leaving and entering
    /// along the pins' sides, or None if the search gives up.
    fn route(
        &self,
        net: usize,
        from: GridPos,
        from_side: Side,
        to: GridPos,
        to_side: Side,
    ) -> Option<Vec<GridPos>> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        const DIRS: [GridPos; 4] =
            [GridPos::new(1, 0), GridPos::new(0, 1), GridPos::new(-1, 0), GridPos::new(0, -1)];
        let start = from + from_side.normal();
        let goal = to + to_side.normal();
        let arrive = GridPos::new(-to_side.normal().x, -to_side.normal().y);
        let dir_of = |d: GridPos| DIRS.iter().position(|&e| e == d).unwrap();
        let start_dir = dir_of(from_side.normal());
        let start_i = self.index(start)?;
        self.index(goal)?;
        let n = self.blocked.len();
        let mut best = vec![u32::MAX; n * 4];
        let mut prev = vec![u32::MAX; n * 4];
        let mut heap = BinaryHeap::new();
        let heuristic = |p: GridPos| ((p.x - goal.x).abs() + (p.y - goal.y).abs()) as u32 * 2;
        let state = start_i * 4 + start_dir;
        best[state] = 0;
        heap.push(Reverse((heuristic(start), 0u32, state)));
        let mut visits = 0;
        while let Some(Reverse((_, cost, state))) = heap.pop() {
            if cost > best[state] {
                continue;
            }
            let (i, dir) = (state / 4, state % 4);
            let p = GridPos::new(self.min.x + (i as i32 % self.w), self.min.y + (i as i32 / self.w));
            if p == goal && (p == start || DIRS[dir] == arrive) {
                // Walk back to the start.
                let mut cells = vec![p];
                let mut s = state;
                while prev[s] != u32::MAX {
                    s = prev[s] as usize;
                    let i = s / 4;
                    cells.push(GridPos::new(
                        self.min.x + (i as i32 % self.w),
                        self.min.y + (i as i32 / self.w),
                    ));
                }
                cells.reverse();
                let mut pts = vec![from];
                pts.extend(cells);
                pts.push(to);
                return Some(simplify(pts));
            }
            visits += 1;
            if visits > MAX_VISITS {
                return None;
            }
            for (nd, &d) in DIRS.iter().enumerate() {
                if nd == (dir + 2) % 4 {
                    continue; // no turning back
                }
                let q = p + d;
                let Some(j) = self.index(q) else { continue };
                if self.blocked[j] && q != goal {
                    continue;
                }
                let owner = self.edge(p, d);
                let mut step = 2;
                if owner == net as u32 {
                    step = 1; // share the net's own wire
                } else if owner != NONE {
                    step += 40; // along another net's wire
                }
                if nd != dir {
                    step += 6;
                }
                // Crossing another net's wire at q.
                let across = [DIRS[(nd + 1) % 4], DIRS[(nd + 3) % 4]];
                if across.iter().any(|&a| {
                    let o = self.edge(q, a);
                    o != NONE && o != net as u32
                }) {
                    step += 3;
                }
                let next = j * 4 + nd;
                let c = cost + step;
                if c < best[next] {
                    best[next] = c;
                    prev[next] = state as u32;
                    heap.push(Reverse((c + heuristic(q), c, next)));
                }
            }
        }
        None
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
        let cross = (b.x - a.x) as i64 * (p.y - a.y) as i64 - (b.y - a.y) as i64 * (p.x - a.x) as i64;
        cross == 0 && p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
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

/// The connected pins of every net in the file.
pub(crate) fn net_ends(file: &CircuitFile) -> BTreeMap<&str, Vec<End>> {
    let mut ends: BTreeMap<&str, Vec<End>> = BTreeMap::new();
    let flows = file.tap_flows();
    for (part, entry) in &file.parts {
        let placed = Placed::of(entry);
        for (pin, net) in &entry.pins {
            let Some(geom) = placed.symbol.pin(pin) else { continue };
            ends.entry(net.as_str()).or_default().push(End {
                pin: PinRef::new(part, pin),
                pos: placed.pos + geom.offset,
                side: geom.side,
                driver: crate::model::pin_drives(&flows, part, pin, geom.dir),
                bottom: placed.pos.y + placed.symbol.size.y,
            });
        }
    }
    ends
}

/// Which of a net's pins its wires start at: the first driver (outputs
/// before inputs), stable by name.
pub(crate) fn root_of(ends: &[End]) -> usize {
    ends.iter().position(|e| e.driver).unwrap_or(0)
}

/// Routes every net in the file.
pub fn route_all(file: &CircuitFile) -> Vec<NetRoute> {
    let ends = net_ends(file);
    let mut routes = Vec::new();
    let mut occupied = Occupancy::default();
    for entry in file.parts.values() {
        let placed = Placed::of(entry);
        occupied.bodies.push((placed.pos, placed.pos + placed.symbol.size));
    }
    let mut search = Search::new(&occupied.bodies, ends.values().flatten().map(|e| e.pos));
    // Wires drawn by hand first, so the others go around them.
    let mut drawn: BTreeMap<PinRef, Vec<GridPos>> = BTreeMap::new();
    for (net_index, ends) in ends.values().enumerate() {
        if ends.len() < 2 {
            continue;
        }
        let root = &ends[root_of(ends)];
        for e in ends.iter().filter(|e| e.pin != root.pin) {
            let Some(via) = file.wires.get(&e.pin.to_string()).and_then(|w| w.via.as_ref()) else { continue };
            let mut points = vec![root.pos];
            points.extend(via.iter().map(|&(x, y)| GridPos::new(x, y)));
            points.push(e.pos);
            let points = simplify(points);
            occupied.add(&points, net_index);
            search.add(&points, net_index);
            drawn.insert(e.pin.clone(), points);
        }
    }
    for (net_index, (net, mut ends)) in ends.into_iter().enumerate() {
        if ends.len() < 2 {
            continue;
        }
        let root = ends.remove(root_of(&ends));
        // Branches of one net share their trunk column / detour row.
        let mut trunk: Option<i32> = None;
        let mut detour_row: Option<i32> = None;
        let mut branches = Vec::with_capacity(ends.len());
        for e in ends {
            let wire = file.wires.get(&e.pin.to_string());
            let corners = wire.map_or(Corners::Square, |w| w.corners);
            if let Some(points) = drawn.remove(&e.pin) {
                branches.push(Branch { points, sink: e.pin, drawn: true, corners });
                continue;
            }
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
            // When the usual shapes run through a part or along another
            // net, search the grid for a way around.
            let points = if occupied.is_clean(&points, net_index) {
                points
            } else {
                search.route(net_index, root.pos, root.side, e.pos, e.side).unwrap_or(points)
            };
            occupied.add(&points, net_index);
            search.add(&points, net_index);
            branches.push(Branch { points, sink: e.pin, drawn: false, corners });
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
    fn wires_drawn_by_hand_go_through_their_points() {
        let text = r#"Circuit(format_version: 3, name: "w", nets: { "a": 1 }, parts: {
            "sw": (kind: Input(width: 1), pins: { "out": "a" }, pos: (0, 0)),
            "led": (kind: Led, pins: { "in": "a" }, pos: (20, 0)),
            "led2": (kind: Led, pins: { "in": "a" }, pos: (20, 10)),
        }, wires: { "led.in": (via: [(8, 6), (12, 6)], corners: Bevel) })"#;
        let file = CircuitFile::from_ron(text).unwrap();
        let routes = route_all(&file);
        let branches = &routes[0].branches;
        let drawn = branches.iter().find(|b| b.sink.part == "led").unwrap();
        let root = branches[0].points[0];
        assert_eq!(drawn.points, vec![root, g(8, 6), g(12, 6), drawn.points[3]]);
        assert!(drawn.drawn);
        assert_eq!(drawn.corners, Corners::Bevel);
        let auto = branches.iter().find(|b| b.sink.part == "led2").unwrap();
        assert!(!auto.drawn);
        assert_eq!(auto.corners, Corners::Square);
        // A point on a slanting run is on the wire.
        assert!(on_polyline(g(10, 6), &drawn.points));
        assert!(on_polyline(g(2, 3), &[g(0, 1), g(4, 5)]));
        assert!(!on_polyline(g(2, 4), &[g(0, 1), g(4, 5)]));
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

    #[test]
    fn wires_find_a_way_around_parts_in_the_way() {
        use dls_format::{CircuitFile, PartEntry, PartKind};
        let mut file = CircuitFile::new("around");
        file.nets.insert("n".into(), 1);
        let mut add = |name: &str, kind: PartKind, pos: (i32, i32), pin: Option<&str>| {
            let mut e = PartEntry::new(kind);
            e.pos = Some(pos);
            if let Some(pin) = pin {
                e.pins.insert(pin.into(), "n".into());
            }
            file.parts.insert(name.into(), e);
        };
        add("src", PartKind::Input { width: 1, initial: None }, (0, 0), Some("out"));
        add("dst", PartKind::Led, (20, 0), Some("in"));
        // A register squarely across the straight line between them.
        add("block", PartKind::Register { width: 1, initial: None }, (9, -2), None);
        let routes = route_all(&file);
        let pts = &routes[0].branches[0].points;
        assert_eq!((pts[0], *pts.last().unwrap()), (g(3, 1), g(20, 1)));
        let body = Placed::of(&file.parts["block"]);
        let (lo, hi) = (body.pos, body.pos + body.symbol.size);
        for w in pts.windows(2) {
            assert!(w[0].x == w[1].x || w[0].y == w[1].y, "{pts:?}");
            let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
            let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
            assert!(x1 < lo.x || x0 > hi.x || y1 < lo.y || y0 > hi.y, "{w:?} crosses the register: {pts:?}");
        }
    }
}
