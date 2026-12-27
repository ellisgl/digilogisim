//! Where imported parts go on the schematic.

use dls_format::PartEntry;
use dls_format::symbol::{GridPos, Side, symbol_of};

/// One of our parts, to be put where another simulator had one.
#[derive(Debug)]
pub struct Piece {
    pub entry: PartEntry,
    /// Our pins, with where the pins they stand for were. In grid units of
    /// ours, at the smallest scale.
    pub pins: Vec<(String, (f32, f32))>,
}

/// How much wider and higher than at the smallest scale a circuit may be
/// drawn, to make room for parts of ours that are bigger than what they
/// replace.
const STRETCHES: [(f32, f32); 10] = [
    (1.0, 1.0),
    (1.25, 1.0),
    (1.5, 1.0),
    (2.0, 1.0),
    (2.5, 1.0),
    (1.5, 1.5),
    (2.0, 1.5),
    (2.0, 2.0),
    (2.5, 2.5),
    (3.0, 3.0),
];

/// Places the pieces, each so that its pins are where the old ones were as
/// well as can be, and returns how much the circuit had to be stretched
/// across and down for them not to lie on each other.
pub fn place(pieces: &mut [Piece]) -> (f32, f32) {
    let mut best = (usize::MAX, STRETCHES[0]);
    for stretch in STRETCHES {
        put(pieces, stretch);
        let clashes = overlaps(pieces);
        if clashes < best.0 {
            best = (clashes, stretch);
        }
        if clashes == 0 {
            break;
        }
    }
    put(pieces, best.1);
    best.1
}

fn put(pieces: &mut [Piece], stretch: (f32, f32)) {
    for piece in pieces {
        let symbol = symbol_of(&piece.entry);
        let pairs: Vec<(GridPos, (f32, f32))> = piece
            .pins
            .iter()
            .filter_map(|(name, at)| Some((symbol.pin(name)?.offset, (at.0 * stretch.0, at.1 * stretch.1))))
            .collect();
        if pairs.is_empty() {
            continue;
        }
        let sideways =
            piece.pins.iter().filter_map(|(n, _)| symbol.pin(n)).filter(|p| p.side.is_horizontal());
        let level = sideways.count() * 2 >= pairs.len();
        let x: Vec<f32> = pairs.iter().map(|(o, at)| at.0 - o.x as f32).collect();
        let y: Vec<f32> = pairs.iter().map(|(o, at)| at.1 - o.y as f32).collect();
        // Along the pins' rows, as many of them straight as possible; the
        // other way, in the middle of where the part was.
        let (px, py) = if level { (middle(&x), most(&y)) } else { (most(&x), middle(&y)) };
        piece.entry.pos = Some((px, py));
    }
}

/// The whole number nearest to halfway between the ends.
fn middle(offsets: &[f32]) -> i32 {
    let (low, high) = offsets.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    ((low + high) / 2.0).round() as i32
}

/// The offset most pins agree on, or of several, the one nearest to the
/// middle.
fn most(offsets: &[f32]) -> i32 {
    let mid = middle(offsets);
    let whole: Vec<i32> = offsets.iter().map(|v| v.round() as i32).collect();
    let count = |v: i32| whole.iter().filter(|&&w| w == v).count();
    whole.iter().copied().max_by_key(|&v| (count(v), -(v - mid).abs(), -v)).unwrap_or(mid)
}

/// How many pairs of parts lie on each other, or have no room for a wire
/// between them.
fn overlaps(pieces: &[Piece]) -> usize {
    let boxes: Vec<(i32, i32, i32, i32)> = pieces
        .iter()
        .filter_map(|p| {
            let (x, y) = p.entry.pos?;
            let symbol = symbol_of(&p.entry);
            // Wires need room in front of pins.
            let on = |side: Side| i32::from(symbol.pins.iter().any(|p| p.side == side));
            let s = symbol.size;
            Some((
                x - on(Side::Left),
                y - on(Side::Top),
                x + s.x + on(Side::Right),
                y + s.y + on(Side::Bottom),
            ))
        })
        .collect();
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by_key(|&i| boxes[i].0);
    let mut n = 0;
    for (k, &i) in order.iter().enumerate() {
        let a = boxes[i];
        for &j in &order[k + 1..] {
            let b = boxes[j];
            if b.0 >= a.2 {
                break;
            }
            n += usize::from(a.1 < b.3 && b.1 < a.3);
        }
    }
    n
}
