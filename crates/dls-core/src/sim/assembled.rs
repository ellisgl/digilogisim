//! Derived nets made of several pieces, such as an address bus put together
//! from the pins of a few chips.
//!
//! Working such a net out from all its pieces takes a look at every net
//! they are of, and mostly only one has changed. So the value it will have
//! is kept at hand, and a source net that changes puts just its own pieces
//! in it ([`Assembled::put`]).

use super::*;

/// The assembled nets of up to 64 bits, made of nets of up to 64 bits.
#[derive(Default)]
pub(super) struct Assembled {
    /// Each net's place in `next`, or `NONE`.
    place: Vec<u32>,
    /// The planes (see [`Value`]) of the value each will have when it is
    /// next looked at. Between runs, that is the value it has.
    next: Vec<(u64, u64)>,
    /// For each of `Simulator::net_derived`, its place in `parts`, or
    /// `NONE`.
    of_derived: Vec<u32>,
    parts: Vec<Part>,
    pieces: Vec<Move>,
}

/// What one source gives to one assembled net.
struct Part {
    place: u32,
    /// The net's bits that are not of this source.
    others: u64,
    /// Range of `pieces`.
    pieces: (u32, u32),
}

/// Bits of a source from bit `from`, as many as `low` has, that go to a net
/// from bit `to`.
struct Move {
    from: u32,
    to: u32,
    low: u64,
}

impl Assembled {
    /// Finds the assembled nets among the derived ones: each has the range
    /// `sources` of `pieces`, and is in the range `derived` of
    /// `net_derived` of each net they are of.
    pub(super) fn new(
        widths: &[u32],
        sources: &[(u32, u32)],
        pieces: &[Piece],
        derived: &[(u32, u32)],
        net_derived: &[u32],
    ) -> Assembled {
        let mut all = Assembled {
            place: vec![NONE; widths.len()],
            of_derived: vec![NONE; net_derived.len()],
            ..Assembled::default()
        };
        let of = |net: usize| &pieces[sources[net].0 as usize..sources[net].1 as usize];
        for net in 0..widths.len() {
            let narrow = widths[net] <= 64 && of(net).iter().all(|p| widths[p.net as usize] <= 64);
            if of(net).len() > 1 && narrow {
                all.place[net] = all.next.len() as u32;
                all.next.push(planes(&Value::x(widths[net])));
            }
        }
        for (source, &(d0, d1)) in derived.iter().enumerate() {
            for j in d0 as usize..d1 as usize {
                let net = net_derived[j] as usize;
                if all.place[net] == NONE {
                    continue;
                }
                let start = all.pieces.len() as u32;
                let (mut to, mut others) = (0, !0);
                for p in of(net) {
                    if p.net as usize == source {
                        let low = !0 >> (64 - p.width);
                        others &= !(low << to);
                        all.pieces.push(Move { from: p.lo, to, low });
                    }
                    to += p.width;
                }
                all.of_derived[j] = all.parts.len() as u32;
                all.parts.push(Part {
                    place: all.place[net],
                    others,
                    pieces: (start, all.pieces.len() as u32),
                });
            }
        }
        all
    }

    /// A source has changed to `value`: puts its pieces in the net that is
    /// `net_derived[j]`, if that is an assembled one.
    #[inline(always)]
    pub(super) fn put(&mut self, j: usize, value: &Value) {
        if self.of_derived[j] != NONE {
            self.put_pieces(self.of_derived[j], planes(value));
        }
    }

    #[inline(never)]
    fn put_pieces(&mut self, part: u32, (val, mask): (u64, u64)) {
        let part = &self.parts[part as usize];
        let (mut v, mut m) = (0, 0);
        for p in &self.pieces[part.pieces.0 as usize..part.pieces.1 as usize] {
            v |= (val >> p.from & p.low) << p.to;
            m |= (mask >> p.from & p.low) << p.to;
        }
        let next = &mut self.next[part.place as usize];
        *next = (next.0 & part.others | v, next.1 & part.others | m);
    }

    /// The value net `n` now has, if it is an assembled one, of width
    /// `width`.
    #[inline(always)]
    pub(super) fn value(&self, n: usize, width: u32) -> Option<Value> {
        let (val, mask) = *self.next.get(self.place[n] as usize)?;
        Some(Value::from_planes_u64(width, val, mask))
    }

    /// Net `n` was given `value` in another way.
    pub(super) fn set(&mut self, n: usize, value: &Value) {
        if let Some(next) = self.next.get_mut(self.place[n] as usize) {
            *next = planes(value);
        }
    }

    /// `net_derived[a]` and `net_derived[b]` have changed places.
    pub(super) fn swap(&mut self, a: usize, b: usize) {
        self.of_derived.swap(a, b);
    }
}

#[inline(always)]
fn planes(value: &Value) -> (u64, u64) {
    value.to_planes_u64().expect("assembled nets are narrow, and of narrow nets")
}
