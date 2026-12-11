//! What each kind of gate computes, from the nets of a [`State`]: shared
//! by generated code and the interpreter, and matching the simulator's
//! gates bit for bit.

use dls_core::{Logic, Value};

use crate::State;

/// How a gate combines its inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    And,
    Or,
    Xor,
}

/// AND / OR / XOR of the inputs, inverted with `invert`. One input that
/// is not inverted is a buffer: `Z` becomes `X`.
#[inline]
pub fn gate(s: &State, combine: Combine, invert: bool, inputs: &[u32], width: u32) -> Value {
    let mut acc = s.net(inputs[0] as usize).clone();
    for &n in &inputs[1..] {
        let v = s.net(n as usize);
        match combine {
            Combine::And => acc.and_assign(v),
            Combine::Or => acc.or_assign(v),
            Combine::Xor => acc.xor_assign(v),
        }
    }
    if invert {
        acc.not()
    } else {
        if inputs.len() == 1 {
            acc.and_assign(&Value::ones(width));
        }
        acc
    }
}

#[inline]
pub fn not(s: &State, input: u32) -> Value {
    s.net(input as usize).not()
}

/// `Z` and `X` become `X`.
#[inline]
pub fn buffer(s: &State, input: u32, width: u32) -> Value {
    let mut v = s.net(input as usize).clone();
    v.and_assign(&Value::ones(width));
    v
}

/// `input` while `enable` is 1, `Z` while it is 0, `X` otherwise.
#[inline]
pub fn tri_state(s: &State, input: u32, enable: u32, width: u32) -> Value {
    match s.net(enable as usize).get(0) {
        Logic::One => buffer(s, input, width),
        Logic::Zero => Value::z(width),
        _ => Value::x(width),
    }
}

/// The input `select` picks; `X` for an unknown select.
#[inline]
pub fn mux(s: &State, inputs: &[u32], select: u32, width: u32) -> Value {
    match s.net(select as usize).to_u64() {
        Some(i) => buffer(s, inputs[i as usize], width),
        None => Value::x(width),
    }
}

/// Bits `lo .. lo + width` of `input`.
#[inline]
pub fn field(s: &State, input: u32, lo: u32, width: u32) -> Value {
    s.net(input as usize).slice(lo, width)
}

/// The inputs side by side, the first least significant.
#[inline]
pub fn merge(s: &State, inputs: &[u32], width: u32) -> Value {
    let mut out = Value::zero(width);
    let mut lo = 0;
    for &n in inputs {
        let v = s.net(n as usize);
        out.splice(lo, v);
        lo += v.width();
    }
    out
}
