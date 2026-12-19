use super::*;
use dls_core::BitIo;

/// A board for the processor, run by its two-state code a quarter of a
/// clock period at a time: 16K of memory, eight input ports, the bytes
/// written to the output ports, and the READY and INTERRUPT lines. An
/// instruction can be jammed into a T1I cycle in place of the memory's.
struct Board {
    cpu: I8008,
    mem: Vec<u8>,
    inputs: [u8; 8],
    outputs: Vec<(u8, u8)>,
    ready: bool,
    interrupt: bool,
    jam: Option<u8>,
    values: [u64; 7],
    floating: [u64; 7],
    out: [(u64, u64); 7],
    step: usize,
    lo: u8,
    hi: u8,
    /// The current cycle answers an interrupt.
    interrupted: bool,
    /// Each state, as it was in its middle.
    trace: Vec<State>,
    /// The flags an INP's T4 put on the bus.
    flags_out: Option<u8>,
}

fn state_of(code: u64) -> State {
    [State::Wait, State::T3, State::T1, State::Stopped, State::T2, State::T5, State::T1I, State::T4]
        [code as usize]
}

impl Board {
    fn new(program: &[u8]) -> Board {
        let mut mem = vec![0; 0x4000];
        mem[..program.len()].copy_from_slice(program);
        Board {
            cpu: I8008::new(),
            mem,
            inputs: [0; 8],
            outputs: Vec::new(),
            ready: true,
            interrupt: false,
            jam: None,
            values: [0; 7],
            floating: [0; 7],
            out: [(0, 0); 7],
            step: 0,
            lo: 0,
            hi: 0,
            interrupted: false,
            trace: Vec::new(),
            flags_out: None,
        }
    }

    fn state(&self) -> State {
        state_of(self.out[S].0 & 7)
    }

    fn addr(&self) -> usize {
        ((self.hi as usize & 0x3f) << 8) | self.lo as usize
    }

    /// What is on the bus: the processor's drive, or what the board puts
    /// there at T3.
    fn bus(&self) -> (u64, u64) {
        if self.out[D].1 != 0 {
            return (self.out[D].0, 0);
        }
        if self.state() != State::T3 {
            return (0, 0xff);
        }
        let byte = match self.hi >> 6 {
            0b00 | 0b10 if self.interrupted && self.jam.is_some() => self.jam.unwrap(),
            0b00 | 0b10 => self.mem[self.addr()],
            0b01 if (self.hi >> 4) & 3 == 0 => self.inputs[(self.hi >> 1) as usize & 7],
            _ => return (0, 0xff),
        };
        (byte as u64, 0)
    }

    /// A quarter of a clock period: φ1, a gap, φ2, a gap.
    fn tick(&mut self) {
        let phase = self.step % 4;
        self.values[PHI1] = (phase == 0) as u64;
        self.values[PHI2] = (phase == 2) as u64;
        self.values[READY] = self.ready as u64;
        self.values[INTERRUPT] = self.interrupt as u64;
        (self.values[D], self.floating[D]) = self.bus();
        let now = self.step as dls_core::Time * 500 * NS;
        let mut io = BitIo::new(now, false, &self.values, &self.floating, &mut self.out);
        if self.step == 0 {
            self.cpu.init_bits(&mut io);
        } else {
            self.cpu.eval_bits(&mut io);
        }
        let (driven, value) = (self.out[D].1 != 0, self.out[D].0 as u8);
        match self.state() {
            State::T1 if driven => (self.lo, self.interrupted) = (value, false),
            State::T1I if driven => (self.lo, self.interrupted) = (value, true),
            State::T2 if driven => self.hi = value,
            State::T3 if driven && self.hi >> 6 == 0b11 => {
                let at = self.addr();
                self.mem[at] = value;
            }
            State::T4 if driven && self.hi >> 6 == 0b01 => self.flags_out = Some(value),
            _ => {}
        }
        // An OUT's port takes the accumulator, sent at T1, at the end of
        // its T3.
        if self.step % 8 == 7 && self.state() == State::T3 && self.hi >> 6 == 0b01 && (self.hi >> 4) & 3 != 0
        {
            self.outputs.push(((self.hi >> 1) & 0x1f, self.lo));
        }
        if self.step % 8 == 5 {
            self.trace.push(self.state());
        }
        self.step += 1;
    }

    /// Runs `states` states.
    fn run(&mut self, states: usize) {
        for _ in 0..states * 8 {
            self.tick();
        }
    }

    /// Starts the processor with an interrupt, jamming `jam` (or letting
    /// the memory's instruction at the program counter in), and runs
    /// until it stops again.
    fn start(&mut self, jam: Option<u8>) {
        self.jam = jam;
        self.run(2);
        self.interrupt = true;
        while self.state() != State::T1I {
            self.tick();
        }
        self.interrupt = false;
        self.run_to_stop();
    }

    fn run_to_stop(&mut self) {
        let mut guard = 0;
        loop {
            self.run(1);
            if self.trace.last() == Some(&State::Stopped) {
                break;
            }
            guard += 1;
            assert!(guard < 200_000, "the program never stopped");
        }
    }

    fn core(&self) -> &Core {
        self.cpu.core()
    }
}

/// Runs `program` from address 0 (started by jamming a LAA, a no-op) to
/// its HLT, and gives the processor.
fn exec(program: &[u8]) -> Board {
    let mut b = Board::new(program);
    b.start(Some(0xc0));
    b
}

/// The states `instruction` takes, put at 0 with `setup` before it.
fn states(setup: &[u8], instruction: &[u8]) -> usize {
    let mut program = setup.to_vec();
    program.extend_from_slice(instruction);
    program.push(0xff);
    let before = exec(&[setup, &[0xff]].concat()).trace.len();
    exec(&program).trace.len() - before
}

#[test]
fn power_comes_up_stopped_with_the_bus_free_until_an_interrupt() {
    let mut b = Board::new(&[0xc0, 0xff]);
    b.run(10);
    assert!(b.trace.iter().all(|&s| s == State::Stopped));
    assert_eq!(b.out[D].1, 0);
    b.interrupt = true;
    b.run(1);
    b.interrupt = false;
    b.run(3);
    // The interrupt starts a T1I cycle that sends address 0 but does not
    // step the program counter.
    let at = b.trace.iter().position(|&s| s == State::T1I).unwrap();
    assert_eq!(&b.trace[at..at + 3], &[State::T1I, State::T2, State::T3]);
    assert_eq!((b.lo, b.hi), (0, 0));
}

#[test]
fn a_t1i_cycle_runs_the_instruction_at_the_counter_again() {
    // Not jammed: the LBI at 0 runs in the T1I cycle and again after it.
    let mut b = Board::new(&[0x08, 0xff]);
    b.start(None);
    // INB twice.
    assert_eq!(b.core().regs[1], 2);
}

#[test]
fn every_instruction_takes_the_states_the_manual_gives() {
    let cases: &[(&str, &[u8], &[u8], usize)] = &[
        ("Lr1r2", &[], &[0xc8], 5),
        ("LrM", &[], &[0xc7], 8),
        ("LMr", &[0x36, 0x40], &[0xf8], 7),
        ("LrI", &[], &[0x0e, 0x12], 8),
        ("LMI", &[0x36, 0x40], &[0x3e, 0x12], 9),
        ("INr", &[], &[0x08], 5),
        ("DCr", &[], &[0x09], 5),
        ("ADr", &[], &[0x81], 5),
        ("ADM", &[], &[0x87], 8),
        ("ADI", &[], &[0x04, 0x01], 8),
        ("RLC", &[], &[0x02], 5),
        ("JMP", &[], &[0x44, 0x05, 0x00], 11),
        // The carry is clear: JFC jumps, JTC does not.
        ("JFc taken", &[], &[0x40, 0x05, 0x00], 11),
        ("JTc not", &[], &[0x60, 0x05, 0x00], 9),
        ("CFc not", &[], &[0x62, 0x05, 0x00], 9),
        ("RTc not", &[], &[0x2b], 3),
        ("INP", &[], &[0x41], 8),
        ("OUT", &[], &[0x51], 6),
    ];
    for &(name, setup, instruction, expected) in cases {
        assert_eq!(states(setup, instruction), expected, "{name}");
    }
    // CAL and RET, together: 11 + 5, and the HLT after the call's
    // return.
    // CAL 4, then the RET there: back to the HLT at 3.
    assert_eq!(states(&[], &[0x46, 0x04, 0x00, 0xff, 0x07]), 11 + 5, "CAL and RET");
}

#[test]
fn the_state_lines_and_cycle_codes_go_out_as_the_manual_says() {
    // LMI at 0x0120 by H and L, then HLT.
    let mut b = Board::new(&[0x2e, 0x01, 0x36, 0x20, 0x3e, 0x5a, 0xff]);
    b.start(Some(0xc0));
    assert_eq!(b.mem[0x0120], 0x5a);
    // The last instruction cycles before the HLT: PCI, PCR, PCW, with
    // no T4 or T5.
    let n = b.trace.len();
    let tail = &b.trace[n - 13..];
    use State::*;
    assert_eq!(tail, &[T1, T2, T3, T1, T2, T3, T1, T2, T3, T1, T2, T3, Stopped]);
}

#[test]
fn ready_low_holds_the_processor_in_wait_states() {
    let mut b = Board::new(&[0xc8, 0xff]);
    b.ready = false;
    b.run(2);
    b.interrupt = true;
    b.run(1);
    b.interrupt = false;
    b.run(8);
    let waits = b.trace.iter().filter(|&&s| s == State::Wait).count();
    assert!(waits >= 6, "{:?}", b.trace);
    assert_eq!(b.out[D].1, 0, "the bus floats while it waits");
    b.ready = true;
    b.run_to_stop();
}

#[test]
fn the_alu_sets_the_flags_and_the_carry_as_the_manual_says() {
    // LAI 0x80; ADI 0x80: 0, carry, zero, even parity.
    let c = exec(&[0x06, 0x80, 0x04, 0x80, 0xff]);
    let core = c.core();
    assert_eq!(core.regs[0], 0);
    assert!(core.carry && core.zero && core.parity && !core.sign);
    // LAI 3; SUI 5: 0xfe and a borrow, sign.
    let core = exec(&[0x06, 0x03, 0x14, 0x05, 0xff]).core().clone();
    assert_eq!(core.regs[0], 0xfe);
    assert!(core.carry && core.sign && !core.zero);
    // With the carry set (from the above), ACI and SBI take it in.
    let core = exec(&[0x06, 0x03, 0x14, 0x05, 0x06, 0x10, 0x0c, 0x01, 0xff]).core().clone();
    assert_eq!(core.regs[0], 0x12);
    let core = exec(&[0x06, 0x03, 0x14, 0x05, 0x06, 0x10, 0x1c, 0x01, 0xff]).core().clone();
    assert_eq!(core.regs[0], 0x0e);
    // NDI clears the carry; CPI leaves A and sets the flags.
    let core = exec(&[0x06, 0x03, 0x14, 0x05, 0x24, 0x0f, 0xff]).core().clone();
    assert_eq!((core.regs[0], core.carry), (0x0e, false));
    let core = exec(&[0x06, 0x42, 0x3c, 0x42, 0xff]).core().clone();
    assert_eq!((core.regs[0], core.zero, core.carry), (0x42, true, false));
    let core = exec(&[0x06, 0x42, 0x3c, 0x43, 0xff]).core().clone();
    assert_eq!((core.zero, core.carry), (false, true));
    // XRA clears A; ORI.
    let core = exec(&[0x06, 0x42, 0xa8, 0x34, 0x81, 0xff]).core().clone();
    assert_eq!(core.regs[0], 0x81);
    assert!(core.sign && core.parity);
}

#[test]
fn increment_and_decrement_leave_the_carry() {
    // LAI 0xff; ADI 1 sets the carry; LBI 0xff; INB: 0 and zero, the carry
    // still set; DCB back to 0xff.
    let core = exec(&[0x06, 0xff, 0x04, 0x01, 0x0e, 0xff, 0x08, 0xff]).core().clone();
    assert_eq!(core.regs[1], 0);
    assert!(core.zero && core.carry);
    let core = exec(&[0x0e, 0x00, 0x09, 0xff]).core().clone();
    assert_eq!(core.regs[1], 0xff);
    assert!(core.sign && !core.carry);
}

#[test]
fn the_rotates_move_only_the_carry() {
    let rot = |a: u8, carry: bool, op: u8| {
        // Set or clear the carry with an add first.
        let set = if carry { [0x06, 0xff, 0x04, 0x01] } else { [0x06, 0x00, 0x04, 0x00] };
        let mut p = set.to_vec();
        p.extend_from_slice(&[0x06, a, op, 0xff]);
        let core = exec(&p).core().clone();
        (core.regs[0], core.carry)
    };
    assert_eq!(rot(0x81, false, 0x02), (0x03, true), "RLC");
    assert_eq!(rot(0x81, false, 0x0a), (0xc0, true), "RRC");
    assert_eq!(rot(0x81, false, 0x12), (0x02, true), "RAL");
    assert_eq!(rot(0x40, true, 0x12), (0x81, false), "RAL with the carry");
    assert_eq!(rot(0x02, true, 0x1a), (0x81, false), "RAR with the carry");
}

#[test]
fn memory_is_read_and_written_through_h_and_l() {
    // LHI 0x3f, LLI 0xfe; LMI 0x77; LBM; INB; LMB; HLT.
    let b = exec(&[0x2e, 0x3f, 0x36, 0xfe, 0x3e, 0x77, 0xcf, 0x08, 0xf9, 0xff]);
    assert_eq!(b.mem[0x3ffe], 0x78);
    assert_eq!(b.core().regs[1], 0x78);
}

#[test]
fn calls_and_returns_nest_seven_deep() {
    // At 0x10 + 8n: CAL the next, unless the last, which sets B and
    // returns; each returns after.
    let mut p = vec![0u8; 0x60];
    p[0..4].copy_from_slice(&[0x46, 0x10, 0x00, 0xff]);
    for n in 0..6 {
        let at = 0x10 + 8 * n;
        let next = at + 8;
        p[at..at + 4].copy_from_slice(&[0x46, next as u8, 0x00, 0x07]);
    }
    p[0x40..0x43].copy_from_slice(&[0x0e, 0x99, 0x07]);
    let b = exec(&p);
    assert_eq!(b.core().regs[1], 0x99);
    assert_eq!(b.core().pc(), 4, "back at the HLT after it");
}

#[test]
fn conditional_jumps_calls_and_returns_test_the_flags() {
    // LAI 0; ORA (zero); JTZ 0x0010; HLT. At 0x10: LBI 1; HLT.
    let mut p = vec![0u8; 0x20];
    p[..7].copy_from_slice(&[0x06, 0x00, 0xb0, 0x68, 0x10, 0x00, 0xff]);
    p[0x10..0x13].copy_from_slice(&[0x0e, 0x01, 0xff]);
    assert_eq!(exec(&p).core().regs[1], 1);
    // JFZ does not jump.
    p[3] = 0x48;
    assert_eq!(exec(&p).core().regs[1], 0);
    // CTS (sign) to 0x10 with A = 0x80: calls; the RTS there returns.
    let mut p = vec![0u8; 0x20];
    p[..8].copy_from_slice(&[0x06, 0x80, 0xb0, 0x72, 0x10, 0x00, 0x10, 0xff]);
    p[0x10..0x14].copy_from_slice(&[0x0e, 0x01, 0x33, 0xff]);
    let b = exec(&p);
    assert_eq!(b.core().regs[1], 1);
    assert_eq!(b.core().regs[2], 1, "INC C, after the call, ran");
    assert_eq!(b.core().pc(), 8);
    // RST 2 goes to 0x10.
    let mut p = vec![0u8; 0x20];
    p[0] = 0x15;
    p[0x10..0x13].copy_from_slice(&[0x0e, 0x07, 0xff]);
    assert_eq!(exec(&p).core().regs[1], 7);
}

#[test]
fn inp_and_out_use_the_ports_the_instruction_names() {
    // INP 3; OUT 9 (0x53); INP 7 at T4 shows the flags.
    let mut b = Board::new(&[0x47, 0x53, 0x06, 0x00, 0xb0, 0x4f, 0xff]);
    b.inputs[3] = 0xa5;
    b.inputs[7] = 0x3c;
    b.start(Some(0xc0));
    assert_eq!(b.outputs, [(9, 0xa5)]);
    assert_eq!(b.core().regs[0], 0x3c);
    // The flags at the last INP's T4: zero and even parity.
    assert_eq!(b.flags_out, Some(0xf0 | 0b0110));
}

#[test]
fn an_interrupt_can_jam_a_restart_and_the_routine_returns() {
    // A loop at 0: INB; JMP 0. The interrupt jams RST 1 (0x0d); at 8 the
    // routine sets C and returns.
    let mut p = vec![0u8; 0x10];
    p[..4].copy_from_slice(&[0x08, 0x44, 0x00, 0x00]);
    p[8..11].copy_from_slice(&[0x16, 0x42, 0x07]);
    let mut b = Board::new(&p);
    b.jam = Some(0xc0);
    b.interrupt = true;
    b.run(3);
    b.interrupt = false;
    b.run(200);
    assert_eq!(b.core().regs[2], 0);
    b.jam = Some(0x0d);
    b.interrupt = true;
    while b.state() != State::T1I {
        b.tick();
    }
    b.interrupt = false;
    b.run(100);
    assert_eq!(b.core().regs[2], 0x42);
    // Still looping: the count goes on.
    let count = b.core().regs[1];
    b.run(100);
    assert_ne!(b.core().regs[1], count);
}

#[test]
fn halt_and_its_other_codes_stop_the_processor() {
    for halt in [0x00, 0x01, 0xff] {
        let b = exec(&[0x08, halt, 0x08, 0xff]);
        assert_eq!(b.core().regs[1], 1, "{halt:#x}");
    }
}

/// The processor in the simulator and by its two-state code alike, given
/// random buses, READY and INTERRUPT.
#[test]
fn the_two_state_code_matches_the_simulation() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut four, mut two) = (I8008::new(), I8008::new());
    let mut driven = 0;
    let compared =
        crate::bench::check_two_state(&mut four, &mut two, 80_000, 0, |step, values, floating, out| {
            let phase = step % 4;
            values[PHI1] = (phase == 0) as u64;
            values[PHI2] = (phase == 2) as u64;
            driven += (out[D].1 != 0) as u32;
            if phase != 1 {
                return;
            }
            (values[D], floating[D]) = (random() & 0xff, if random() % 8 == 0 { 0xff } else { 0 });
            values[READY] = (random() % 6 != 0) as u64;
            floating[READY] = (random() % 9 == 0) as u64;
            values[INTERRUPT] = random().is_multiple_of(40) as u64;
            floating[INTERRUPT] = (random() % 11 == 0) as u64;
        });
    assert!(compared > 100_000, "{compared}");
    assert!(driven > 10_000, "{driven}");
}
