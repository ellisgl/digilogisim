//! 4-state logic values of arbitrary width.
//!
//! Every bit is one of `0`, `1`, `X` (unknown / contention) or `Z` (high
//! impedance). Bits are stored as two bit-planes so whole 64-bit words are
//! processed with plain bitwise operations:
//!
//! | mask | val | state |
//! |------|-----|-------|
//! | 0    | 0   | `0`   |
//! | 0    | 1   | `1`   |
//! | 1    | 0   | `Z`   |
//! | 1    | 1   | `X`   |
//!
//! Values up to 64 bits wide are stored inline (no heap allocation). Wider
//! values are stored on the heap. There is no maximum width other than
//! `u32::MAX`.
//!
//! Invariant: bits above `width` are zero in both planes, so derived
//! equality and hashing are exact.

use std::fmt;

/// The state of a single bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Logic {
    Zero,
    One,
    /// Unknown: uninitialized, contention, or the result of an operation on
    /// unknown inputs.
    X,
    /// High impedance: not driven.
    Z,
}

impl Logic {
    /// Parses `0`, `1`, `x`/`X` or `z`/`Z`.
    pub fn from_char(c: char) -> Option<Logic> {
        match c {
            '0' => Some(Logic::Zero),
            '1' => Some(Logic::One),
            'x' | 'X' => Some(Logic::X),
            'z' | 'Z' => Some(Logic::Z),
            _ => None,
        }
    }

    /// Upper-case character for display: `0`, `1`, `X`, `Z`.
    pub fn to_char(self) -> char {
        match self {
            Logic::Zero => '0',
            Logic::One => '1',
            Logic::X => 'X',
            Logic::Z => 'Z',
        }
    }

    /// True for `0` and `1`.
    pub fn is_known(self) -> bool {
        matches!(self, Logic::Zero | Logic::One)
    }

    /// The level as a bit of each of a [`Value`]'s two planes.
    #[inline]
    pub fn planes(self) -> (bool, bool) {
        match self {
            Logic::Zero => (false, false),
            Logic::One => (true, false),
            Logic::Z => (false, true),
            Logic::X => (true, true),
        }
    }

    /// The level whose [`Logic::planes`] these are.
    #[inline]
    pub fn from_planes(val: bool, mask: bool) -> Logic {
        match (val, mask) {
            (false, false) => Logic::Zero,
            (true, false) => Logic::One,
            (false, true) => Logic::Z,
            (true, true) => Logic::X,
        }
    }
}

impl From<bool> for Logic {
    fn from(b: bool) -> Logic {
        if b { Logic::One } else { Logic::Zero }
    }
}

impl fmt::Display for Logic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_char())
    }
}

/// A 4-state value of any width (at least 1 bit).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Value {
    width: u32,
    storage: Storage,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Storage {
    /// Width <= 64.
    Inline { val: u64, mask: u64 },
    /// Width > 64: `words` value words followed by `words` mask words.
    Heap(Box<[u64]>),
}

fn word_count(width: u32) -> usize {
    (width as usize).div_ceil(64)
}

/// Accumulates what the drivers of one net drive onto it, a driver at a
/// time and in any order.
///
/// Folding drivers pairwise would cost a `Value` to hold the running
/// result and a full four-state resolution per driver. This keeps three
/// bit planes instead — the bits some driver drives to a
/// known `1`, to a known `0`, and to `X` — so a driver costs three ORs,
/// and works the four states out once at the end.
#[derive(Clone)]
pub struct Resolver {
    width: u32,
    planes: Planes,
}

#[derive(Clone)]
enum Planes {
    /// Width <= 64.
    Inline { ones: u64, zeros: u64, xs: u64 },
    /// Width > 64: `words` of each plane, in the order above.
    Heap(Box<[u64]>),
}

impl Resolver {
    /// A resolver for a net of `width` bits, which no driver drives yet.
    pub fn new(width: u32) -> Resolver {
        assert!(width >= 1, "width must be at least 1");
        let planes = if width <= 64 {
            Planes::Inline { ones: 0, zeros: 0, xs: 0 }
        } else {
            Planes::Heap(vec![0; 3 * word_count(width)].into_boxed_slice())
        };
        Resolver { width, planes }
    }

    /// A resolver of up to 64 bits whose drivers have driven `ones`,
    /// `zeros` and `xs` between them: the bits some driver drives 1, 0 and
    /// `X`, as [`Resolver::planes`] gives them.
    #[inline]
    pub fn from_planes(width: u32, ones: u64, zeros: u64, xs: u64) -> Resolver {
        assert!((1..=64).contains(&width), "width must be 1 to 64");
        Resolver { width, planes: Planes::Inline { ones, zeros, xs } }
    }

    /// The bits some driver drives 1, 0 and `X`, for a resolver of up to
    /// 64 bits; `None` for a wider one.
    #[inline]
    pub fn planes(&self) -> Option<(u64, u64, u64)> {
        match self.planes {
            Planes::Inline { ones, zeros, xs } => Some((ones, zeros, xs)),
            Planes::Heap(_) => None,
        }
    }

    /// Adds a driver of the whole net.
    #[inline]
    pub fn add(&mut self, value: &Value) {
        self.add_at(value, 0);
    }

    /// Adds a driver of `value.width()` bits starting at bit `lo`. The bits
    /// it does not cover are left as it found them: this driver has let go
    /// of those.
    #[inline]
    pub fn add_at(&mut self, value: &Value, lo: u32) {
        assert!(
            lo + value.width <= self.width,
            "bits {lo}..{} out of range for width {}",
            lo + value.width,
            self.width
        );
        if let (Planes::Inline { ones, zeros, xs }, Storage::Inline { val, mask }) =
            (&mut self.planes, &value.storage)
        {
            // A `Value` keeps the bits above its width clear, so only the
            // known zeros, which are the bits of neither plane, need the
            // driver's own width masked back in.
            *ones |= (!mask & val) << lo;
            *zeros |= ((!mask & !val) & last_word_mask(value.width)) << lo;
            *xs |= (mask & val) << lo;
            return;
        }
        self.add_at_slow(value, lo);
    }

    /// Adds bits `from .. from + width` of `value` as a driver of the bits
    /// from `lo`: [`Resolver::add_at`] of that slice of it, without making
    /// the slice.
    #[inline]
    pub fn add_slice_at(&mut self, value: &Value, from: u32, width: u32, lo: u32) {
        if let (Planes::Inline { ones, zeros, xs }, Storage::Inline { val, mask }) =
            (&mut self.planes, &value.storage)
        {
            assert!(
                from + width <= value.width,
                "bits {from}..{} out of range for width {}",
                from + width,
                value.width
            );
            assert!(
                lo + width <= self.width,
                "bits {lo}..{} out of range for width {}",
                lo + width,
                self.width
            );
            let m = last_word_mask(width);
            let (val, mask) = ((val >> from) & m, (mask >> from) & m);
            *ones |= (!mask & val) << lo;
            *zeros |= (!mask & !val & m) << lo;
            *xs |= (mask & val) << lo;
            return;
        }
        self.add_at(&value.slice(from, width), lo);
    }

    /// Forgets every driver of bits `lo .. lo + width`, leaving them as
    /// no driver drives them. The bits outside that range are untouched,
    /// so one field of a bus can be worked out again on its own.
    pub fn clear_range(&mut self, lo: u32, width: u32) {
        assert!(lo + width <= self.width, "bits {lo}..{} out of range for width {}", lo + width, self.width);
        if width == 0 {
            return;
        }
        if let Planes::Inline { ones, zeros, xs } = &mut self.planes {
            let keep = !(last_word_mask(width) << lo);
            *ones &= keep;
            *zeros &= keep;
            *xs &= keep;
            return;
        }
        let n = word_count(self.width);
        let planes = self.plane_words();
        for i in 0..n {
            let base = i as u32 * 64;
            let (from, to) = (lo.saturating_sub(base).min(64), (lo + width).saturating_sub(base).min(64));
            if from >= to {
                continue;
            }
            let span = if to - from == 64 { !0 } else { ((1u64 << (to - from)) - 1) << from };
            for plane in 0..3 {
                planes[plane * n + i] &= !span;
            }
        }
    }

    /// `add_at` where either side needs more than one word.
    fn add_at_slow(&mut self, value: &Value, lo: u32) {
        let (vals, masks) = (value.val_words(), value.mask_words());
        let lm = last_word_mask(value.width);
        let n = word_count(self.width);
        let (ones, rest) = self.plane_words().split_at_mut(n);
        let (zeros, xs) = rest.split_at_mut(n);
        let (w, b) = ((lo / 64) as usize, lo % 64);
        for i in 0..vals.len() {
            let (v, m) = (vals[i], masks[i]);
            let last = if i + 1 == vals.len() { lm } else { !0 };
            let parts = [!m & v, !m & !v & last, m & v];
            for (plane, part) in [&mut *ones, &mut *zeros, &mut *xs].into_iter().zip(parts) {
                plane[w + i] |= part << b;
                if b != 0 && w + i + 1 < plane.len() {
                    plane[w + i + 1] |= part >> (64 - b);
                }
            }
        }
    }

    fn plane_words(&mut self) -> &mut [u64] {
        match &mut self.planes {
            // Only reached through `add_at_slow`, which the inline case
            // never takes: a one-word net is a one-word driver.
            Planes::Inline { .. } => unreachable!("a net of 64 bits or fewer has inline planes"),
            Planes::Heap(b) => b,
        }
    }

    /// The bits where one driver was on `0` and another on `1`: `1` there
    /// and `0` elsewhere.
    pub fn clashes(&self) -> Value {
        match &self.planes {
            Planes::Inline { ones, zeros, .. } => Value::from_planes_u64(self.width, ones & zeros, 0),
            Planes::Heap(words) => {
                let n = word_count(self.width);
                let clashes: Vec<u64> = (0..n).map(|i| words[i] & words[n + i]).collect();
                Value::from_words(self.width, &clashes)
            }
        }
    }

    /// The net's value and whether any bit had one driver on `0` and
    /// another on `1`. Bits no driver drove come out `Z`.
    pub fn finish(&self) -> (Value, bool) {
        if let Planes::Inline { ones, zeros, xs } = self.planes {
            let lm = last_word_mask(self.width);
            let (val, mask) = combine(ones, zeros, xs, lm);
            return (Value { width: self.width, storage: Storage::Inline { val, mask } }, ones & zeros != 0);
        }
        let n = word_count(self.width);
        let words = match &self.planes {
            Planes::Inline { .. } => unreachable!(),
            Planes::Heap(b) => b,
        };
        let (ones, zeros, xs) = (&words[..n], &words[n..2 * n], &words[2 * n..]);
        let mut out = Value::z(self.width);
        let mut contention = false;
        let (vals, masks) = out.planes_mut();
        for i in 0..n {
            let lm = if i + 1 == n { last_word_mask(self.width) } else { !0 };
            (vals[i], masks[i]) = combine(ones[i], zeros[i], xs[i], lm);
            contention |= ones[i] & zeros[i] != 0;
        }
        (out, contention)
    }
}

/// One word of three driver planes turned back into a value plane and an
/// unknown plane: `X` where a driver drove `X` or two disagreed, `Z` where
/// none drove, and the agreed value elsewhere.
#[inline]
fn combine(ones: u64, zeros: u64, xs: u64, lm: u64) -> (u64, u64) {
    let x = xs | (ones & zeros);
    let z = !(ones | zeros | xs);
    ((ones | x) & lm, (x | z) & lm)
}

/// Mask of the valid bits in the last word.
#[inline]
fn last_word_mask(width: u32) -> u64 {
    match width % 64 {
        0 => !0,
        r => (1u64 << r) - 1,
    }
}

/// The 64 bits of a little-endian word array starting at bit `at`
/// (missing bits read as 0).
fn word_at(words: &[u64], at: u32) -> u64 {
    let (w, b) = ((at / 64) as usize, at % 64);
    let lo = words.get(w).copied().unwrap_or(0) >> b;
    let hi = if b == 0 { 0 } else { words.get(w + 1).copied().unwrap_or(0) << (64 - b) };
    lo | hi
}

/// Error from [`Value::parse`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseValueError {
    #[error("empty value")]
    Empty,
    #[error("invalid digit {digit:?} in {text:?}")]
    InvalidDigit { text: String, digit: char },
    #[error("{text:?} does not fit in {width} bit(s)")]
    TooWide { text: String, width: u32 },
    #[error("width must be at least 1")]
    ZeroWidth,
}

impl Value {
    /// All-zero planes (every bit `0`).
    fn raw(width: u32) -> Value {
        assert!(width >= 1, "value width must be at least 1");
        let storage = if width <= 64 {
            Storage::Inline { val: 0, mask: 0 }
        } else {
            Storage::Heap(vec![0; 2 * word_count(width)].into_boxed_slice())
        };
        Value { width, storage }
    }

    /// A value with every bit set to `bit`.
    #[inline]
    pub fn filled(width: u32, bit: Logic) -> Value {
        if width <= 64 {
            assert!(width >= 1, "value width must be at least 1");
            let (v, m) = bit.planes();
            let lm = last_word_mask(width);
            let val = if v { lm } else { 0 };
            let mask = if m { lm } else { 0 };
            return Value { width, storage: Storage::Inline { val, mask } };
        }
        let mut out = Value::raw(width);
        let (v, m) = bit.planes();
        let (vals, masks) = out.planes_mut();
        vals.fill(if v { !0 } else { 0 });
        masks.fill(if m { !0 } else { 0 });
        out.normalize();
        out
    }

    #[inline]
    pub fn zero(width: u32) -> Value {
        Value::raw(width)
    }

    #[inline]
    pub fn ones(width: u32) -> Value {
        Value::filled(width, Logic::One)
    }

    #[inline]
    pub fn x(width: u32) -> Value {
        Value::filled(width, Logic::X)
    }

    #[inline]
    pub fn z(width: u32) -> Value {
        Value::filled(width, Logic::Z)
    }

    /// A value of `width` bits, at most 64, from its two planes (see the
    /// type's description); bits above `width` are ignored.
    #[inline]
    pub fn from_planes_u64(width: u32, val: u64, mask: u64) -> Value {
        debug_assert!(width <= 64);
        let lm = last_word_mask(width);
        Value { width, storage: Storage::Inline { val: val & lm, mask: mask & lm } }
    }

    /// Makes this value a copy of `other`, field by field: a value just
    /// written that way is still on its way to memory, and copying it whole
    /// would have to wait for it.
    #[inline]
    pub fn copy_from(&mut self, other: &Value) {
        match (&mut self.storage, &other.storage) {
            (Storage::Inline { val, mask }, Storage::Inline { val: v, mask: m }) => {
                *val = *v;
                *mask = *m;
                self.width = other.width;
            }
            // Into the words it has, if they are as many.
            (Storage::Heap(words), Storage::Heap(from)) if words.len() == from.len() => {
                words.copy_from_slice(from);
                self.width = other.width;
            }
            _ => *self = other.clone(),
        }
    }

    /// The two planes of a value of at most 64 bits, `(val, mask)` (see
    /// the type's description); `None` for a wider one.
    #[inline]
    pub fn to_planes_u64(&self) -> Option<(u64, u64)> {
        match self.storage {
            Storage::Inline { val, mask } => Some((val, mask)),
            Storage::Heap(_) => None,
        }
    }

    /// A value of `width` bits from its two planes as little-endian
    /// words (see the type's description). Missing words are zero; bits
    /// beyond `width` are dropped.
    pub fn from_plane_words(width: u32, val: &[u64], mask: &[u64]) -> Value {
        let mut out = Value::raw(width);
        let (vals, masks) = out.planes_mut();
        let n = vals.len().min(val.len());
        vals[..n].copy_from_slice(&val[..n]);
        let n = masks.len().min(mask.len());
        masks[..n].copy_from_slice(&mask[..n]);
        out.normalize();
        out
    }

    /// A single-bit value.
    #[inline]
    pub fn bit(bit: Logic) -> Value {
        Value::filled(1, bit)
    }

    /// A fully known value from the low bits of `v`; higher bits are dropped.
    #[inline]
    pub fn from_u64(width: u32, v: u64) -> Value {
        if width <= 64 {
            assert!(width >= 1, "value width must be at least 1");
            return Value { width, storage: Storage::Inline { val: v & last_word_mask(width), mask: 0 } };
        }
        let mut out = Value::raw(width);
        out.planes_mut().0[0] = v;
        out.normalize();
        out
    }

    /// A fully known value from little-endian 64-bit words. Missing words
    /// are zero; bits beyond `width` are dropped.
    pub fn from_words(width: u32, words: &[u64]) -> Value {
        let mut out = Value::raw(width);
        let vals = out.planes_mut().0;
        let n = vals.len().min(words.len());
        vals[..n].copy_from_slice(&words[..n]);
        out.normalize();
        out
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The value plane, little-endian words.
    #[inline]
    pub fn val_words(&self) -> &[u64] {
        match &self.storage {
            Storage::Inline { val, .. } => std::slice::from_ref(val),
            Storage::Heap(b) => &b[..b.len() / 2],
        }
    }

    /// The mask plane, little-endian words.
    #[inline]
    pub fn mask_words(&self) -> &[u64] {
        match &self.storage {
            Storage::Inline { mask, .. } => std::slice::from_ref(mask),
            Storage::Heap(b) => &b[b.len() / 2..],
        }
    }

    #[inline]
    fn planes_mut(&mut self) -> (&mut [u64], &mut [u64]) {
        match &mut self.storage {
            Storage::Inline { val, mask } => (std::slice::from_mut(val), std::slice::from_mut(mask)),
            Storage::Heap(b) => {
                let n = b.len() / 2;
                b.split_at_mut(n)
            }
        }
    }

    /// Restores the invariant that bits above `width` are zero.
    #[inline]
    fn normalize(&mut self) {
        let lm = last_word_mask(self.width);
        let (vals, masks) = self.planes_mut();
        let last = vals.len() - 1;
        vals[last] &= lm;
        masks[last] &= lm;
    }

    /// The state of bit `index` (0 = least significant).
    #[inline]
    pub fn get(&self, index: u32) -> Logic {
        assert!(index < self.width, "bit {index} out of range for width {}", self.width);
        if let Storage::Inline { val, mask } = self.storage {
            return Logic::from_planes((val >> index) & 1 == 1, (mask >> index) & 1 == 1);
        }
        let (w, b) = ((index / 64) as usize, index % 64);
        let v = (self.val_words()[w] >> b) & 1 == 1;
        let m = (self.mask_words()[w] >> b) & 1 == 1;
        Logic::from_planes(v, m)
    }

    /// Sets bit `index` (0 = least significant).
    pub fn set(&mut self, index: u32, bit: Logic) {
        assert!(index < self.width, "bit {index} out of range for width {}", self.width);
        let (w, b) = ((index / 64) as usize, index % 64);
        let (v, m) = bit.planes();
        let (vals, masks) = self.planes_mut();
        vals[w] = (vals[w] & !(1 << b)) | ((v as u64) << b);
        masks[w] = (masks[w] & !(1 << b)) | ((m as u64) << b);
    }

    /// True when no bit is `X` or `Z`.
    #[inline]
    pub fn is_known(&self) -> bool {
        if let Storage::Inline { mask, .. } = self.storage {
            return mask == 0;
        }
        self.mask_words().iter().all(|&m| m == 0)
    }

    /// True when any bit is `0` or `1`.
    pub fn has_known(&self) -> bool {
        let last = self.mask_words().len() - 1;
        let lm = last_word_mask(self.width);
        self.mask_words().iter().enumerate().any(|(i, &m)| !m & if i == last { lm } else { !0 } != 0)
    }

    /// True when any bit is `Z`.
    pub fn has_z(&self) -> bool {
        self.val_words().iter().zip(self.mask_words()).any(|(&v, &m)| m & !v != 0)
    }

    /// Bits `lo .. lo + width` as a new value.
    #[inline]
    pub fn slice(&self, lo: u32, width: u32) -> Value {
        assert!(lo + width <= self.width, "bits {lo}..{} out of range for width {}", lo + width, self.width);
        if let Storage::Inline { val, mask } = self.storage {
            let lm = last_word_mask(width);
            return Value {
                width,
                storage: Storage::Inline { val: (val >> lo) & lm, mask: (mask >> lo) & lm },
            };
        }
        let mut out = Value::raw(width);
        let (sv, sm) = (self.val_words(), self.mask_words());
        let (vals, masks) = out.planes_mut();
        for i in 0..vals.len() {
            let at = lo + 64 * i as u32;
            vals[i] = word_at(sv, at);
            masks[i] = word_at(sm, at);
        }
        out.normalize();
        out
    }

    /// This value as bits `lo ..` of a value of `width` bits whose other
    /// bits are `Z`.
    #[inline]
    pub fn placed(&self, lo: u32, width: u32) -> Value {
        assert!(lo + self.width <= width, "bits {lo}..{} out of range for width {width}", lo + self.width);
        if width <= 64
            && let Storage::Inline { val, mask } = self.storage
        {
            let rest = last_word_mask(width) & !(last_word_mask(self.width) << lo);
            return Value { width, storage: Storage::Inline { val: val << lo, mask: mask << lo | rest } };
        }
        let mut out = Value::z(width);
        out.splice(lo, self);
        out
    }

    /// Overwrites bits `lo .. lo + part.width()` with `part`.
    pub fn splice(&mut self, lo: u32, part: &Value) {
        assert!(
            lo + part.width <= self.width,
            "bits {lo}..{} out of range for width {}",
            lo + part.width,
            self.width
        );
        let (pv, pm) = (part.val_words(), part.mask_words());
        let (vals, masks) = self.planes_mut();
        let mut done = 0;
        while done < part.width {
            let at = lo + done;
            let (w, b) = ((at / 64) as usize, at % 64);
            let n = (64 - b).min(part.width - done);
            let field = if n == 64 { !0 } else { ((1u64 << n) - 1) << b };
            vals[w] = (vals[w] & !field) | ((word_at(pv, done) << b) & field);
            masks[w] = (masks[w] & !field) | ((word_at(pm, done) << b) & field);
            done += n;
        }
    }

    /// Compares two fully known values as unsigned integers. `None` if
    /// either has an `X` or `Z` bit.
    pub fn cmp_unsigned(&self, other: &Value) -> Option<std::cmp::Ordering> {
        assert_eq!(self.width, other.width, "width mismatch");
        if !self.is_known() || !other.is_known() {
            return None;
        }
        Some(self.val_words().iter().rev().cmp(other.val_words().iter().rev()))
    }

    /// The value as an integer, if every bit is known and it fits in 64 bits.
    #[inline]
    pub fn to_u64(&self) -> Option<u64> {
        if let Storage::Inline { val, mask } = self.storage {
            return (mask == 0).then_some(val);
        }
        if !self.is_known() || self.val_words()[1..].iter().any(|&w| w != 0) {
            return None;
        }
        Some(self.val_words()[0])
    }

    #[inline]
    fn zip_assign(&mut self, other: &Value, f: impl FnMut(u64, u64, u64, u64) -> (u64, u64)) {
        assert_eq!(self.width, other.width, "width mismatch");
        if let (Storage::Inline { val, mask }, Storage::Inline { val: ov, mask: om }) =
            (&mut self.storage, &other.storage)
        {
            let mut f = f;
            let lm = last_word_mask(self.width);
            let (v, m) = f(*val, *mask, *ov, *om);
            (*val, *mask) = (v & lm, m & lm);
            return;
        }
        self.zip_assign_words(other, f);
    }

    /// [`Value::zip_assign`] for values wider than a word.
    #[inline(never)]
    fn zip_assign_words(&mut self, other: &Value, mut f: impl FnMut(u64, u64, u64, u64) -> (u64, u64)) {
        let (ov, om) = (other.val_words(), other.mask_words());
        let (vals, masks) = self.planes_mut();
        for i in 0..vals.len() {
            let (v, m) = f(vals[i], masks[i], ov[i], om[i]);
            vals[i] = v;
            masks[i] = m;
        }
        self.normalize();
    }

    /// The bits in which `other` differs from this value, in level or in
    /// being known, for values of up to 64 bits; all bits for wider ones.
    #[inline]
    pub fn changed_bits(&self, other: &Value) -> u64 {
        match (&self.storage, &other.storage) {
            (Storage::Inline { val, mask }, Storage::Inline { val: ov, mask: om }) => {
                (val ^ ov) | (mask ^ om)
            }
            _ => !0,
        }
    }

    /// The bits that are 0 in this value and 1 or `Z` in `next`, for values
    /// of up to 64 bits; none for wider ones.
    #[inline]
    pub fn risen_bits(&self, next: &Value) -> u64 {
        match (&self.storage, &next.storage) {
            (Storage::Inline { val, mask }, Storage::Inline { val: nv, mask: nm }) => {
                !(val | mask) & (nv ^ nm)
            }
            _ => 0,
        }
    }

    /// Bitwise NOT. `X` and `Z` become `X`.
    #[inline]
    pub fn not(&self) -> Value {
        if let Storage::Inline { val, mask } = self.storage {
            let lm = last_word_mask(self.width);
            return Value { width: self.width, storage: Storage::Inline { val: (!val | mask) & lm, mask } };
        }
        let mut out = self.clone();
        let (vals, masks) = out.planes_mut();
        for i in 0..vals.len() {
            vals[i] = !vals[i] | masks[i];
        }
        out.normalize();
        out
    }

    /// Bitwise AND. A known `0` on either side gives `0`; otherwise any `X`
    /// or `Z` gives `X`.
    #[inline]
    pub fn and_assign(&mut self, other: &Value) {
        self.zip_assign(other, |va, ma, vb, mb| {
            let zero = (!ma & !va) | (!mb & !vb);
            let one = (!ma & va) & (!mb & vb);
            let m = !(zero | one);
            (one | m, m)
        });
    }

    /// Bitwise OR. A known `1` on either side gives `1`; otherwise any `X`
    /// or `Z` gives `X`.
    #[inline]
    pub fn or_assign(&mut self, other: &Value) {
        self.zip_assign(other, |va, ma, vb, mb| {
            let one = (!ma & va) | (!mb & vb);
            let zero = (!ma & !va) & (!mb & !vb);
            let m = !(zero | one);
            (one | m, m)
        });
    }

    /// Bitwise XOR. Any `X` or `Z` gives `X`.
    #[inline]
    pub fn xor_assign(&mut self, other: &Value) {
        self.zip_assign(other, |va, ma, vb, mb| {
            let m = ma | mb;
            ((va ^ vb) | m, m)
        });
    }

    /// Replaces every `Z` bit with the corresponding bit of `weak` (used for
    /// pull-up / pull-down resistors).
    #[inline]
    pub fn fill_z_from(&mut self, weak: &Value) {
        self.zip_assign(weak, |v, m, wv, wm| {
            let z = m & !v;
            ((v & !z) | (wv & z), (m & !z) | (wm & z))
        });
    }

    /// Adds two values with a carry-in. Returns `(sum, carry_out)`. If any
    /// input bit is not known, both results are all `X`.
    pub fn add(&self, other: &Value, carry_in: Logic) -> (Value, Logic) {
        assert_eq!(self.width, other.width, "width mismatch");
        if !self.is_known() || !other.is_known() || !carry_in.is_known() {
            return (Value::x(self.width), Logic::X);
        }
        let mut out = Value::raw(self.width);
        let mut carry = (carry_in == Logic::One) as u64;
        {
            let (a, b) = (self.val_words(), other.val_words());
            let vals = out.planes_mut().0;
            for i in 0..vals.len() {
                let s = a[i] as u128 + b[i] as u128 + carry as u128;
                vals[i] = s as u64;
                carry = (s >> 64) as u64;
            }
            let r = self.width % 64;
            if r != 0 {
                carry = (vals[vals.len() - 1] >> r) & 1;
            }
        }
        out.normalize();
        (out, Logic::from(carry == 1))
    }

    /// Parses a value of the given width.
    ///
    /// Accepted forms (underscores are ignored):
    /// * `X` / `Z`: every bit unknown / high impedance
    /// * `0b0101x`: binary, digits `0 1 x z`
    /// * `0xF0`: hexadecimal; a digit `x` or `z` sets all four bits
    /// * `42`: decimal
    ///
    /// Short binary and hex values are extended to `width`: with `0`, or with
    /// `x` / `z` if the leading digit is `x` / `z` (as in Verilog).
    pub fn parse(text: &str, width: u32) -> Result<Value, ParseValueError> {
        if width == 0 {
            return Err(ParseValueError::ZeroWidth);
        }
        let s: String = text.trim().chars().filter(|&c| c != '_').collect();
        if s.is_empty() {
            return Err(ParseValueError::Empty);
        }
        let too_wide = || ParseValueError::TooWide { text: text.to_string(), width };
        let bad = |digit| ParseValueError::InvalidDigit { text: text.to_string(), digit };

        if s.len() == 1
            && let Some(l @ (Logic::X | Logic::Z)) = Logic::from_char(s.chars().next().unwrap())
        {
            return Ok(Value::filled(width, l));
        }

        let lower = s.to_ascii_lowercase();
        let (digits, bits_per_digit) = if let Some(d) = lower.strip_prefix("0b") {
            (d, 1)
        } else if let Some(d) = lower.strip_prefix("0x") {
            (d, 4)
        } else {
            // Decimal.
            let n: u128 =
                s.parse().map_err(|_| bad(s.chars().find(|c| !c.is_ascii_digit()).unwrap_or('?')))?;
            let fits = width >= 128 || n >> width == 0;
            if !fits {
                return Err(too_wide());
            }
            return Ok(Value::from_words(width, &[n as u64, (n >> 64) as u64]));
        };
        if digits.is_empty() {
            return Err(ParseValueError::Empty);
        }

        // Build bit list, least significant first.
        let mut bits: Vec<Logic> = Vec::with_capacity(digits.len() * bits_per_digit);
        for c in digits.chars().rev() {
            if bits_per_digit == 1 {
                bits.push(Logic::from_char(c).ok_or_else(|| bad(c))?);
            } else if let Some(d) = c.to_digit(16) {
                for i in 0..4 {
                    bits.push(Logic::from((d >> i) & 1 == 1));
                }
            } else {
                let l = Logic::from_char(c).filter(|l| !l.is_known()).ok_or_else(|| bad(c))?;
                bits.extend([l; 4]);
            }
        }
        let fill = match bits.last() {
            Some(l @ (Logic::X | Logic::Z)) => *l,
            _ => Logic::Zero,
        };
        // Anything beyond `width` must be a zero (or the fill) to fit.
        if bits.len() > width as usize && bits[width as usize..].iter().any(|&b| b != fill) {
            return Err(too_wide());
        }
        let mut out = Value::filled(width, fill);
        for (i, &b) in bits.iter().take(width as usize).enumerate() {
            out.set(i as u32, b);
        }
        Ok(out)
    }

    /// Binary digits, most significant first, lower-case `x` / `z` (the
    /// form VCD files use).
    pub fn to_binary_string(&self) -> String {
        (0..self.width).rev().map(|i| self.get(i).to_char().to_ascii_lowercase()).collect()
    }
}

impl fmt::Display for Value {
    /// One bit: `0`, `1`, `X`, `Z`. Fully known and wider than 8 bits:
    /// hexadecimal (`0x1F`). Otherwise binary (`0b01X1`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.width == 1 {
            return write!(f, "{}", self.get(0));
        }
        if self.width > 8 && self.is_known() {
            let words = self.val_words();
            let digits = (self.width as usize).div_ceil(4);
            write!(f, "0x")?;
            for d in (0..digits).rev() {
                let nib = (words[d / 16] >> ((d % 16) * 4)) & 0xF;
                write!(f, "{nib:X}")?;
            }
            return Ok(());
        }
        write!(f, "0b")?;
        for i in (0..self.width).rev() {
            write!(f, "{}", self.get(i))?;
        }
        Ok(())
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Value({}'{})", self.width, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Logic::*;

    const ALL: [Logic; 4] = [Zero, One, X, Z];

    fn b(l: Logic) -> Value {
        Value::bit(l)
    }

    #[test]
    fn get_set_roundtrip_all_states() {
        for width in [1, 7, 64, 65, 130, 2048] {
            let mut v = Value::zero(width);
            for i in 0..width {
                v.set(i, ALL[i as usize % 4]);
            }
            for i in 0..width {
                assert_eq!(v.get(i), ALL[i as usize % 4], "width {width} bit {i}");
            }
        }
    }

    #[test]
    fn values_come_back_from_their_plane_words() {
        for width in [1, 7, 64, 65, 130] {
            let mut v = Value::zero(width);
            for i in 0..width {
                v.set(i, ALL[(i as usize * 7) % 4]);
            }
            assert_eq!(Value::from_plane_words(width, v.val_words(), v.mask_words()), v, "width {width}");
        }
        assert_eq!(Value::from_plane_words(3, &[!0], &[0b100]), Value::parse("0bx11", 3).unwrap());
    }

    #[test]
    fn not_truth_table() {
        assert_eq!(b(Zero).not(), b(One));
        assert_eq!(b(One).not(), b(Zero));
        assert_eq!(b(X).not(), b(X));
        assert_eq!(b(Z).not(), b(X));
    }

    fn op(f: fn(&mut Value, &Value), a: Logic, c: Logic) -> Logic {
        let mut v = b(a);
        f(&mut v, &b(c));
        v.get(0)
    }

    #[test]
    fn and_or_xor_truth_tables() {
        for &a in &ALL {
            for &c in &ALL {
                let and = op(Value::and_assign, a, c);
                let or = op(Value::or_assign, a, c);
                let xor = op(Value::xor_assign, a, c);
                let expect_and = match (a, c) {
                    (Zero, _) | (_, Zero) => Zero,
                    (One, One) => One,
                    _ => X,
                };
                let expect_or = match (a, c) {
                    (One, _) | (_, One) => One,
                    (Zero, Zero) => Zero,
                    _ => X,
                };
                let expect_xor =
                    if a.is_known() && c.is_known() { Logic::from((a == One) != (c == One)) } else { X };
                assert_eq!(and, expect_and, "{a} AND {c}");
                assert_eq!(or, expect_or, "{a} OR {c}");
                assert_eq!(xor, expect_xor, "{a} XOR {c}");
            }
        }
    }

    /// What a net does with one bit of any number of drivers: a driver at
    /// `Z` leaves the bit to the rest, drivers that agree on a known value
    /// carry it, and anything else is `X`.
    fn resolved_bit(drivers: &[Logic]) -> Logic {
        let mut seen = None;
        for &d in drivers {
            match (d, seen) {
                (Z, _) => {}
                (X, _) => return X,
                (o, None) => seen = Some(o),
                (o, Some(p)) if o == p => {}
                _ => return X,
            }
        }
        seen.unwrap_or(Z)
    }

    /// Whether any bit has one driver holding `0` while another holds `1`.
    fn any_clash(bits: impl Iterator<Item = [Logic; 3]>) -> bool {
        bits.into_iter().any(|s| s.contains(&Zero) && s.contains(&One))
    }

    #[test]
    fn resolver_follows_the_rule_bit_for_bit() {
        // Three drivers of three bits, in every combination of states, in
        // an order that is not the order they were added in.
        let of = |n: usize| {
            let mut v = Value::z(3);
            for i in 0..3 {
                v.set(i, ALL[n >> (2 * i) & 3]);
            }
            v
        };
        for a in 0..64usize {
            for b in 0..64usize {
                for c in 0..64usize {
                    let (x, y, z) = (of(a), of(b), of(c));
                    let mut acc = Resolver::new(3);
                    for v in [&z, &x, &y] {
                        acc.add(v);
                    }
                    let (got, contention) = acc.finish();
                    let states = |i: u32| [x.get(i), y.get(i), z.get(i)];
                    for i in 0..3 {
                        assert_eq!(got.get(i), resolved_bit(&states(i)), "{x} {y} {z}, bit {i}");
                    }
                    assert_eq!(contention, any_clash((0..3).map(states)), "{x} {y} {z}");
                }
            }
        }
    }

    #[test]
    fn resolver_places_drivers_wider_than_a_word() {
        // Two drivers of a 130-bit net, each covering part of it, some
        // pairs of offsets overlapping and some not.
        let a = Value::parse("0bx01z01x1", 8).unwrap();
        let b = Value::parse("0b1x0z1z01", 8).unwrap();
        // A driver's state at bit `i` of the net: `Z` where it does not
        // reach, since a driver has let go of the bits it does not cover.
        let at = |v: &Value, lo: u32, i: u32| {
            if (lo..lo + v.width()).contains(&i) { v.get(i - lo) } else { Z }
        };
        for (lo_a, lo_b) in [(0, 8), (0, 4), (60, 68), (61, 64), (122, 0), (64, 65)] {
            let mut acc = Resolver::new(130);
            acc.add_at(&a, lo_a);
            acc.add_at(&b, lo_b);
            let (got, contention) = acc.finish();
            let states = |i: u32| [at(&a, lo_a, i), at(&b, lo_b, i), Z];
            for i in 0..130 {
                assert_eq!(got.get(i), resolved_bit(&states(i)), "at {lo_a} and {lo_b}, bit {i}");
            }
            assert_eq!(contention, any_clash((0..130).map(states)), "at {lo_a} and {lo_b}");
        }
    }

    #[test]
    fn resolver_forgets_just_the_bits_it_is_asked_to() {
        // Clearing a range must leave the same planes as never having
        // added those bits at all.
        let a = Value::parse("0bx01z01x1", 8).unwrap();
        let b = Value::parse("0b1x0z1z01", 8).unwrap();
        for width in [8, 16, 70, 130] {
            let pairs = [(0, 0), (0, width - 8), (width / 2 - 4, width / 2 - 4), (width - 8, 0)];
            for (lo_a, lo_b) in pairs {
                for (clear, span) in [(lo_a, 8), (lo_b, 8), (0, width), (lo_a, 4), (lo_a + 4, 4)] {
                    let mut got = Resolver::new(width);
                    got.add_at(&a, lo_a);
                    got.add_at(&b, lo_b);
                    got.clear_range(clear, span);
                    // The same drivers, with the cleared bits of each left out.
                    let mut want = Resolver::new(width);
                    for (v, lo) in [(&a, lo_a), (&b, lo_b)] {
                        let mut kept = v.clone();
                        for i in 0..v.width() {
                            if (clear..clear + span).contains(&(lo + i)) {
                                kept.set(i, Z);
                            }
                        }
                        want.add_at(&kept, lo);
                    }
                    assert_eq!(
                        got.finish(),
                        want.finish(),
                        "width {width}, at {lo_a}/{lo_b}, cleared {clear}..{}",
                        clear + span
                    );
                }
            }
        }
    }

    #[test]
    fn copy_from_makes_a_copy_whatever_the_widths() {
        let widths = [1, 8, 64, 65, 100, 128, 200];
        for a in widths {
            for b in widths {
                let mut v = Value::x(a);
                let from = Value::zero(b).not();
                v.copy_from(&from);
                assert_eq!(v, from, "{b} bits into {a}");
            }
        }
    }

    #[test]
    fn changed_bits_names_each_bit_that_changed_level_or_knowing() {
        let a = Value::from_u64(8, 0b1010_0101);
        assert_eq!(a.changed_bits(&a), 0);
        assert_eq!(a.changed_bits(&Value::from_u64(8, 0b1010_0110)), 0b11);
        // Z to X keeps a bit unknown but changes it all the same.
        assert_eq!(Value::z(8).changed_bits(&Value::x(8)), 0xff);
        assert_eq!(Value::zero(8).changed_bits(&Value::z(8)), 0xff);
        // A value wider than a word names every bit.
        assert_eq!(Value::zero(65).changed_bits(&Value::zero(65)), !0);
    }

    #[test]
    fn resolver_leaves_a_net_no_one_drives_floating() {
        for width in [1, 7, 64, 65, 200] {
            assert_eq!(Resolver::new(width).finish(), (Value::z(width), false));
        }
    }

    #[test]
    fn resolver_adds_part_of_a_driver_as_that_part() {
        let a = Value::parse("0bx01z01x1", 8).unwrap();
        let mut wide = Value::z(70);
        for i in 0..70 {
            wide.set(i, ALL[(i * 7 % 4) as usize]);
        }
        for (value, width) in [(&a, 8), (&a, 16), (&a, 130), (&wide, 70), (&wide, 140)] {
            let all = value.width();
            for (from, span, lo) in [(0, 1, 0), (2, 3, width - 3), (0, all, 0), (all - 4, 4, 1)] {
                let mut got = Resolver::new(width);
                got.add_slice_at(value, from, span, lo);
                let mut want = Resolver::new(width);
                want.add_at(&value.slice(from, span), lo);
                assert_eq!(got.finish(), want.finish(), "bits {from}+{span} of {value} at {lo} of {width}");
            }
        }
    }

    #[test]
    fn resolver_names_the_bits_drivers_fight_over() {
        // One on 0 and the other on 1 at bits 1, 3 and 4; at bit 0 one
        // drives X, and at bit 2 one lets go.
        let a = Value::parse("0b01z1x", 5).unwrap();
        let b = Value::parse("0b10101", 5).unwrap();
        for (width, lo) in [(5, 0), (70, 64), (130, 3)] {
            let mut r = Resolver::new(width);
            r.add_at(&a, lo);
            r.add_at(&b, lo);
            let mut want = Value::zero(width);
            for i in [1, 3, 4] {
                want.set(lo + i, One);
            }
            assert_eq!(r.clashes(), want, "width {width}");
        }
    }

    #[test]
    fn has_known_finds_a_0_or_1() {
        for width in [1, 5, 64, 65, 130] {
            assert!(!Value::z(width).has_known() && !Value::x(width).has_known(), "width {width}");
            assert!(Value::zero(width).has_known() && Value::ones(width).has_known(), "width {width}");
            let mut v = Value::z(width);
            v.set(width - 1, Zero);
            assert!(v.has_known(), "width {width}");
        }
    }

    #[test]
    fn fill_z_from_weak() {
        let mut v = Value::parse("0b01xz", 4).unwrap();
        v.fill_z_from(&Value::ones(4));
        assert_eq!(v, Value::parse("0b01x1", 4).unwrap());
    }

    #[test]
    fn wide_ops_do_not_leak_above_width() {
        let v = Value::zero(70).not();
        assert_eq!(v, Value::ones(70));
        assert_eq!(v.val_words()[1], (1 << 6) - 1);
    }

    #[test]
    fn add_small_and_wide() {
        let (s, c) = Value::from_u64(8, 200).add(&Value::from_u64(8, 100), Zero);
        assert_eq!((s.to_u64(), c), (Some(44), One));

        // 2048-bit: all ones + 1 = 0 with carry out.
        let (s, c) = Value::ones(2048).add(&Value::zero(2048), One);
        assert_eq!((s, c), (Value::zero(2048), One));

        // 100-bit carry across the word boundary.
        let a = Value::from_words(100, &[u64::MAX, 0]);
        let (s, c) = a.add(&Value::from_u64(100, 1), Zero);
        assert_eq!((s.val_words(), c), (&[0u64, 1][..], Zero));

        let (s, c) = Value::from_u64(4, 1).add(&Value::x(4), Zero);
        assert_eq!((s, c), (Value::x(4), X));
    }

    #[test]
    fn parse_forms() {
        assert_eq!(Value::parse("0b1010", 4).unwrap().to_u64(), Some(10));
        assert_eq!(Value::parse("0xff", 8).unwrap().to_u64(), Some(255));
        assert_eq!(Value::parse("1_000", 16).unwrap().to_u64(), Some(1000));
        assert_eq!(Value::parse("X", 3).unwrap(), Value::x(3));
        assert_eq!(Value::parse("0b1", 4).unwrap().to_u64(), Some(1));
        assert_eq!(Value::parse("0bz1", 4).unwrap().to_binary_string(), "zzz1");
        assert_eq!(Value::parse("0x1x", 8).unwrap().to_binary_string(), "0001xxxx");
        assert_eq!(Value::parse("0b0001", 2).unwrap().to_u64(), Some(1));
        assert!(matches!(Value::parse("0x100", 8), Err(ParseValueError::TooWide { .. })));
        assert!(matches!(Value::parse("256", 8), Err(ParseValueError::TooWide { .. })));
        assert!(matches!(Value::parse("0b12", 8), Err(ParseValueError::InvalidDigit { .. })));
        let wide = Value::parse(&format!("0x1{}", "0".repeat(511)), 2048).unwrap();
        assert_eq!(wide.get(2044), One);
    }

    #[test]
    fn display() {
        assert_eq!(b(Z).to_string(), "Z");
        assert_eq!(Value::from_u64(4, 5).to_string(), "0b0101");
        assert_eq!(Value::from_u64(16, 0xBEEF).to_string(), "0xBEEF");
        assert_eq!(Value::from_u64(12, 0xABC).to_string(), "0xABC");
        assert_eq!(Value::parse("0b1x", 10).unwrap().to_string(), "0b000000001X");
    }

    #[test]
    fn small_values_are_inline() {
        assert!(matches!(Value::ones(64).storage, Storage::Inline { .. }));
        assert!(matches!(Value::ones(65).storage, Storage::Heap(_)));
        assert_eq!(std::mem::size_of::<Value>(), 32);
    }

    #[test]
    fn slice_and_splice() {
        let v = Value::parse("0b1z0x_1010", 8).unwrap();
        assert_eq!(v.slice(0, 4), Value::parse("0b1010", 4).unwrap());
        assert_eq!(v.slice(4, 4).to_binary_string(), "1z0x");
        assert_eq!(v.slice(3, 3).to_binary_string(), "0x1");

        let mut w = Value::zero(8);
        w.splice(2, &Value::parse("0bz1x", 3).unwrap());
        assert_eq!(w.to_binary_string(), "000z1x00");

        // Across word boundaries, wider than 64 bits.
        let mut big = Value::zero(200);
        let part = Value::from_words(100, &[0xdead_beef_0123_4567, 0xf_ffff_ffff]);
        big.splice(60, &part);
        assert_eq!(big.slice(60, 100), part);
        assert_eq!(big.slice(0, 60), Value::zero(60));
        assert_eq!(big.slice(160, 40), Value::zero(40));
        assert_eq!(big.slice(64, 64).to_u64(), Some(0xfdea_dbee_f012_3456));
    }

    #[test]
    fn placed_among_z() {
        let v = Value::parse("0b1x0", 3).unwrap();
        assert_eq!(v.placed(2, 8).to_binary_string(), "zzz1x0zz");
        assert_eq!(v.placed(0, 3), v);
        assert_eq!(Value::zero(64).placed(0, 64), Value::zero(64));
        // Wider than 64 bits.
        let wide = v.placed(98, 104);
        assert_eq!(
            (wide.slice(98, 3), wide.slice(0, 98), wide.slice(101, 3)),
            (v, Value::z(98), Value::z(3))
        );
    }

    #[test]
    fn unsigned_compare() {
        use std::cmp::Ordering::*;
        let n = |v| Value::from_u64(8, v);
        assert_eq!(n(3).cmp_unsigned(&n(200)), Some(Less));
        assert_eq!(n(7).cmp_unsigned(&n(7)), Some(Equal));
        let big = |hi, lo| Value::from_words(100, &[lo, hi]);
        assert_eq!(big(1, 0).cmp_unsigned(&big(0, u64::MAX)), Some(Greater));
        assert_eq!(n(1).cmp_unsigned(&Value::x(8)), None);
    }
}
