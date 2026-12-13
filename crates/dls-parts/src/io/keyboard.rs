//! An ASCII keyboard with a strobe, like the Apple I's or a terminal's
//! parallel keyboard.

use std::collections::VecDeque;

use dls_core::{Component, Delay, Device, EvalContext, Logic, NS, PinSpec, Value};

/// Keys typed but not yet taken. A real keyboard has no buffer; this one
/// keeps a few so fast typing (or pasting) is not lost.
const BUFFER: usize = 64;

/// From a key's code appearing to its strobe.
const STROBE_DELAY: dls_core::Time = 20 * NS;

/// An ASCII keyboard. Pins: `data` (8 bits, the key's code), `strobe` (1
/// while a key is waiting), `ack` (low while the keyboard is read; its
/// rising edge, the end of a read, takes the key: `strobe` falls, and the
/// next key, if any, follows). A key typed during a read shows once the
/// read is over, so that a read sees a key for all of it or not at all.
#[derive(Clone)]
pub struct Keyboard {
    keys: VecDeque<u8>,
    /// Letters as capitals (for machines without lower case).
    upper: bool,
    /// Bit 7 set on every code (as the Apple II's keyboard does).
    bit7: bool,
    showing: bool,
    prev_ack: Logic,
}

impl Keyboard {
    pub fn new(upper: bool, bit7: bool) -> Keyboard {
        Keyboard { keys: VecDeque::new(), upper, bit7, showing: false, prev_ack: Logic::X }
    }

    /// Types a key. Call [`dls_core::Simulator::wake`] for the part after.
    /// Returns false if the buffer is full.
    pub fn press(&mut self, code: u8) -> bool {
        if self.keys.len() >= BUFFER {
            return false;
        }
        let code = if self.upper { code.to_ascii_uppercase() } else { code };
        self.keys.push_back(if self.bit7 { code | 0x80 } else { code & 0x7f });
        true
    }

    /// Keys waiting, including the one on the outputs.
    pub fn pending(&self) -> usize {
        self.keys.len()
    }

    fn show(&mut self, ctx: &mut EvalContext<'_>) {
        if !self.showing
            && ctx.input(2).get(0) != Logic::Zero
            && let Some(&code) = self.keys.front()
        {
            self.showing = true;
            ctx.drive(0, Value::from_u64(8, code as u64));
            // The strobe follows once the data is steady.
            ctx.drive_after(1, Value::from_u64(1, 1), STROBE_DELAY);
        }
    }
}

impl Component for Keyboard {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "keyboard"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("data", 8), PinSpec::output("strobe", 1), PinSpec::input("ack", 1)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(10 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.prev_ack = ctx.input(2).get(0);
        ctx.drive_after(0, Value::zero(8), 0);
        ctx.drive_after(1, Value::zero(1), 0);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let ack = ctx.input(2).get(0);
        let taken = self.prev_ack == Logic::Zero && ack == Logic::One;
        self.prev_ack = ack;
        if taken && self.showing {
            self.showing = false;
            self.keys.pop_front();
            ctx.drive(1, Value::from_u64(1, 0));
        }
        self.show(ctx);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        Some(self)
    }
}

impl Device for Keyboard {
    fn takes_keys(&self) -> bool {
        true
    }

    /// Types the key; one typed while the buffer is full is lost.
    fn key(&mut self, code: u8) {
        self.press(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use dls_core::{Circuit, NullObserver, Simulator, US};

    #[test]
    fn keys_come_out_in_order_and_wait_for_ack() {
        let mut c = Circuit::new("kb");
        let (data, strobe, ack) =
            (c.add_net("data", 8).unwrap(), c.add_net("strobe", 1).unwrap(), c.add_net("ack", 1).unwrap());
        c.add_part(
            "kb",
            Box::new(Keyboard::new(true, false)),
            &[("data", data), ("strobe", strobe), ("ack", ack)],
        )
        .unwrap();
        c.add_part("ack_in", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", ack)]).unwrap();
        let mut sim = Simulator::new(c);
        let (kb, ack_in) = (sim.part("kb").unwrap(), sim.part("ack_in").unwrap());
        sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(sim.value(strobe).to_u64(), Some(0), "nothing typed");

        // Typed as on any part with keys, then as on a keyboard.
        assert_eq!(sim.devices(), [kb]);
        let device = sim.device(kb).unwrap();
        assert!(device.takes_keys() && device.picture().is_none());
        device.key(b'h');
        let keyboard = sim.component_mut(kb).unwrap().downcast_mut::<Keyboard>().unwrap();
        assert!(keyboard.press(b'i'));
        sim.wake(kb);
        sim.run_for(US, &mut NullObserver).unwrap();
        let mut typed = Vec::new();
        for _ in 0..2 {
            assert_eq!(sim.value(strobe).to_u64(), Some(1));
            typed.push(sim.value(data).to_u64().unwrap() as u8);
            sim.set_input(ack_in, Value::from_u64(1, 0)).unwrap();
            sim.run_for(US, &mut NullObserver).unwrap();
            sim.set_input(ack_in, Value::from_u64(1, 1)).unwrap();
            sim.run_for(US, &mut NullObserver).unwrap();
        }
        assert_eq!(typed, b"HI", "upper case");
        assert_eq!(sim.value(strobe).to_u64(), Some(0), "all taken");
    }

    /// A key typed while the keyboard is read waits for the read to end: a
    /// read that began without it does not take it.
    #[test]
    fn a_key_typed_during_a_read_waits_for_the_next() {
        let mut c = Circuit::new("kb");
        let (data, strobe, ack) =
            (c.add_net("data", 8).unwrap(), c.add_net("strobe", 1).unwrap(), c.add_net("ack", 1).unwrap());
        c.add_part(
            "kb",
            Box::new(Keyboard::new(false, false)),
            &[("data", data), ("strobe", strobe), ("ack", ack)],
        )
        .unwrap();
        c.add_part("ack_in", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", ack)]).unwrap();
        let mut sim = Simulator::new(c);
        let (kb, ack_in) = (sim.part("kb").unwrap(), sim.part("ack_in").unwrap());
        sim.run_for(US, &mut NullObserver).unwrap();
        // A read begins; a key is typed in the middle of it.
        sim.set_input(ack_in, Value::from_u64(1, 0)).unwrap();
        sim.run_for(US, &mut NullObserver).unwrap();
        sim.component_mut(kb).unwrap().downcast_mut::<Keyboard>().unwrap().press(b'k');
        sim.wake(kb);
        sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(sim.value(strobe).to_u64(), Some(0), "not during the read");
        // The read ends: the key shows, still waiting.
        sim.set_input(ack_in, Value::from_u64(1, 1)).unwrap();
        sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(sim.value(strobe).to_u64(), Some(1));
        assert_eq!(sim.value(data).to_u64(), Some(u64::from(b'k')));
        // The next read takes it.
        sim.set_input(ack_in, Value::from_u64(1, 0)).unwrap();
        sim.run_for(US, &mut NullObserver).unwrap();
        sim.set_input(ack_in, Value::from_u64(1, 1)).unwrap();
        sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(sim.value(strobe).to_u64(), Some(0), "taken");
    }
}
