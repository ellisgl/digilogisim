//! Sound generators: chips that a processor tells what tones to make.
//!
//! What a real one puts out is a voltage; here it is a number, for a
//! [`speaker`](crate::io::speaker) with as many bits.

mod ay8910;
mod sn76489;

pub use ay8910::{Ay, AyKind};
pub use sn76489::{Sn76489, Sn76489Kind};

use dls_core::{EvalContext, PinBits};

/// What the pin reads, open and unknown bits as 1: these chips pull their
/// inputs up.
fn read(ctx: &EvalContext<'_>, pin: usize) -> u64 {
    let value = ctx.input(pin);
    value.val_words()[0] | value.mask_words()[0]
}

/// [`read`] in two-state code.
#[inline(always)]
fn read_bits(io: &impl PinBits, pin: usize) -> u64 {
    io.input(pin) | io.floating(pin)
}
