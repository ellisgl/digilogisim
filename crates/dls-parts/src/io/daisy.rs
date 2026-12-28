//! The interrupts of the Z80's own peripheral chips: a daisy chain for
//! priority, a vector in answer to an acknowledge, and the end of a service
//! seen by watching for RETI go by on the bus.

use super::bus::{Pins, high};

/// Where the control lines are among a chip's pins.
#[derive(Clone, Copy)]
pub(crate) struct Lines {
    pub d: usize,
    pub m1_n: usize,
    pub iorq_n: usize,
    pub rd_n: usize,
    pub iei: usize,
}

/// The first byte of an instruction of two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prefix {
    None,
    /// `ED`: `4D` makes it RETI.
    Ed,
    /// `CB`, after which neither byte means that.
    Cb,
}

/// The interrupt logic of a chip with a few sources, the first (bit 0) of
/// the highest priority.
#[derive(Clone)]
pub(crate) struct Daisy {
    /// Sources that have asked since M1 went low: they wait until it is
    /// over, so that the chain is still during an acknowledge.
    asked: u8,
    pending: u8,
    in_service: u8,
    prefix: Prefix,
    /// The levels of the last evaluation.
    m1: bool,
    fetching: bool,
    /// The source whose vector is on the bus.
    answering: Option<u8>,
    /// Something was read or acknowledged during this M1.
    busy: bool,
}

/// What happened in an evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    /// M1 came and went with neither a read nor an acknowledge: the PIO's
    /// reset.
    pub lone_m1: bool,
}

impl Daisy {
    pub(crate) fn new() -> Daisy {
        Daisy {
            asked: 0,
            pending: 0,
            in_service: 0,
            prefix: Prefix::None,
            m1: false,
            fetching: false,
            answering: None,
            busy: true,
        }
    }

    /// Source `n` asks for service.
    pub(crate) fn ask(&mut self, n: u8) {
        self.asked |= 1 << n;
    }

    /// Takes back what `n` asked for.
    pub(crate) fn withdraw(&mut self, n: u8) {
        self.asked &= !(1 << n);
        self.pending &= !(1 << n);
    }

    /// The source to serve next, of those `enabled`: none while one of its
    /// priority or a higher one is served.
    fn next(&self, enabled: u8) -> Option<u8> {
        let waiting = (self.pending & enabled).trailing_zeros();
        (waiting < 8 && waiting < self.in_service.trailing_zeros()).then_some(waiting as u8)
    }

    /// Follows the bus. `enabled`: the sources that may interrupt.
    #[inline(always)]
    pub(crate) fn follow(&mut self, ctx: &impl Pins, lines: Lines, enabled: u8) -> Heard {
        let on = |pin| !high(ctx, pin, true);
        let (m1, iorq, rd, iei) =
            (on(lines.m1_n), on(lines.iorq_n), on(lines.rd_n), high(ctx, lines.iei, true));
        let mut heard = Heard::default();
        // An opcode has been fetched: it is still there as the read ends.
        let fetching = m1 && rd && !iorq;
        if std::mem::replace(&mut self.fetching, fetching) && !fetching {
            let opcode = ctx.pulled_up(lines.d) as u8;
            let was = std::mem::replace(
                &mut self.prefix,
                match opcode {
                    0xed => Prefix::Ed,
                    0xcb => Prefix::Cb,
                    _ => Prefix::None,
                },
            );
            match (was, opcode) {
                (Prefix::Ed, 0x4d) if iei => self.in_service &= self.in_service.wrapping_sub(1),
                _ => {}
            }
            if was != Prefix::None {
                self.prefix = Prefix::None;
            }
        }
        // An acknowledge: whose it is, is settled as it begins.
        let acknowledge = m1 && iorq;
        match (self.answering, acknowledge) {
            (None, true) if iei && !(self.m1 && self.busy) => self.answering = self.next(enabled),
            (Some(n), false) => {
                self.pending &= !(1 << n);
                self.in_service |= 1 << n;
                self.answering = None;
            }
            _ => {}
        }
        if m1 {
            self.busy = self.m1 && self.busy || rd || iorq;
        } else {
            heard.lone_m1 = self.m1 && !self.busy;
            self.pending |= std::mem::take(&mut self.asked);
        }
        self.m1 = m1;
        heard
    }

    /// The source whose vector is to be on the bus.
    pub(crate) fn answering(&self) -> Option<u8> {
        self.answering
    }

    /// Whether to ask the processor for an interrupt.
    pub(crate) fn asks(&self, ctx: &impl Pins, lines: Lines, enabled: u8) -> bool {
        high(ctx, lines.iei, true) && self.answering.is_none() && self.next(enabled).is_some()
    }

    /// The enable for the next chip of the chain. A chip that only waits
    /// lets a RETI through to the one that is served.
    pub(crate) fn enables_next(&self, ctx: &impl Pins, lines: Lines, enabled: u8) -> bool {
        let waits = self.next(enabled).is_some() && self.prefix != Prefix::Ed;
        high(ctx, lines.iei, true) && self.in_service == 0 && !waits
    }
}
