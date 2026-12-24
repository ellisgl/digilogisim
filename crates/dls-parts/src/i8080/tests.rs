use super::*;
use dls_core::BitIo;

/// A board for the processor, run by its two-state code a quarter of a
/// clock period at a time: 64K of memory, the bytes sent to the output
/// ports, and an input port that gives its own number, inverted.
struct Board {
    cpu: I8080,
    mem: Vec<u8>,
    outputs: Vec<(u8, u8)>,
    ready: bool,
    hold: bool,
    int: bool,
    reset: bool,
    /// The bytes given to an interrupt's reads.
    jam: Vec<u8>,
    values: [u64; 14],
    floating: [u64; 14],
    out: [(u64, u64); 14],
    step: usize,
    /// Latched as a real board does, from the bus while SYNC is up.
    status: u8,
    /// Each machine cycle's status word and address.
    cycles: Vec<(u8, u16)>,
}

const NOP: u8 = 0x00;
const HLT: u8 = 0x76;
const EI: u8 = 0xfb;

impl Board {
    fn new(program: &[u8]) -> Board {
        let mut mem = vec![0; 0x10000];
        mem[..program.len()].copy_from_slice(program);
        Board {
            cpu: I8080::new(),
            mem,
            outputs: Vec::new(),
            ready: true,
            hold: false,
            int: false,
            reset: false,
            jam: Vec::new(),
            values: [0; 14],
            floating: [0; 14],
            out: [(0, 0); 14],
            step: 0,
            status: 0,
            cycles: Vec::new(),
        }
    }

    fn pin(&self, pin: usize) -> bool {
        self.out[pin].0 == 1
    }

    /// The address bus, if it is driven.
    fn address(&self) -> Option<u16> {
        (self.out[A].1 != 0).then_some(self.out[A].0 as u16)
    }

    fn data(&self) -> Option<u8> {
        (self.out[D].1 != 0).then_some(self.out[D].0 as u8)
    }

    /// A quarter of a clock period: φ1, a gap, φ2, a gap.
    fn tick(&mut self) {
        let phase = self.step % 4;
        self.values[PHI1] = (phase == 0) as u64;
        self.values[PHI2] = (phase == 2) as u64;
        self.values[READY] = self.ready as u64;
        self.values[HOLD] = self.hold as u64;
        self.values[INT] = self.int as u64;
        self.values[RESET] = self.reset as u64;
        (self.values[D], self.floating[D]) = match (self.data(), self.address()) {
            (Some(v), _) => (v as u64, 0),
            (None, Some(a)) if self.pin(DBIN) => {
                let byte = match self.status {
                    s if s & 0x01 != 0 => *self.jam.first().unwrap_or(&0xff),
                    s if s & 0x40 != 0 => !(a as u8),
                    s if s & 0x80 != 0 => self.mem[a as usize],
                    _ => 0xff,
                };
                (byte as u64, 0)
            }
            _ => (0, 0xff),
        };
        let (reading, writing) = (self.pin(DBIN), !self.pin(WR) && self.step > 0);
        let mut io = BitIo::new(0, false, &self.values, &self.floating, &mut self.out);
        if self.step == 0 {
            self.cpu.init_bits(&mut io);
        } else {
            self.cpu.eval_bits(&mut io);
        }
        if phase == 2 && self.pin(SYNC) {
            self.status = self.data().expect("the status word comes with SYNC");
            self.cycles.push((self.status, self.address().expect("and the address")));
        }
        if reading && !self.pin(DBIN) && self.status & 1 != 0 && !self.jam.is_empty() {
            self.jam.remove(0);
        }
        // A write ends as WR rises, the byte and the address still there.
        if writing && self.pin(WR) {
            let (a, v) = (self.address().unwrap(), self.data().unwrap());
            if self.status & 0x10 != 0 {
                assert_eq!(a >> 8, a & 0xff);
                self.outputs.push((a as u8, v));
            } else {
                self.mem[a as usize] = v;
            }
        }
        self.step += 1;
    }

    /// Runs `states` clock periods.
    fn run(&mut self, states: usize) -> &mut Board {
        for _ in 0..states * 4 {
            self.tick();
        }
        self
    }

    /// Runs until a HLT; the states it took, the HLT's own seven apart.
    fn run_to_halt(&mut self) -> usize {
        // The first clock period's φ1 only sets the levels.
        for states in 0..1_000_000 {
            if self.cpu.state() == State::Halted {
                return states - 6;
            }
            self.run(1);
        }
        panic!("the program never halted");
    }

    fn core(&self) -> &Core {
        self.cpu.core()
    }
}

/// Runs `program` to its HLT.
fn exec(program: &[u8]) -> Board {
    let mut b = Board::new(program);
    b.run_to_halt();
    b
}

/// The states each instruction takes, in Intel's manual: the two numbers
/// of a conditional call or return are for not taken and taken.
fn manual_states(op: u8) -> (usize, usize) {
    let (y, z) = ((op >> 3) & 7, op & 7);
    let one = |n| (n, n);
    match op >> 6 {
        0 => one(match (z, y) {
            (0, _) | (7, _) => 4,
            (1, _) => 10,
            (2, 0..=3) => 7,
            (2, 4 | 5) => 16,
            (2, _) => 13,
            (3, _) => 5,
            (6, 6) | (4 | 5, 6) => 10,
            (6, _) => 7,
            _ => 5,
        }),
        1 => one(if op == HLT || y == 6 || z == 6 { 7 } else { 5 }),
        2 => one(if z == 6 { 7 } else { 4 }),
        _ => match (z, y) {
            (0, _) => (5, 11),
            (1, 5 | 7) => one(5),
            (1, _) | (2, _) => one(10),
            (3, 0..=3) => one(10),
            (3, 4) => one(18),
            (3, _) => one(4),
            (4, _) => (11, 17),
            (5, 0 | 2 | 4 | 6) => one(11),
            (5, _) => one(17),
            (6, _) => one(7),
            _ => one(11),
        },
    }
}

#[test]
fn every_instruction_takes_the_manuals_states() {
    // Not HLT, which ends the test, nor RST 0, which starts it again.
    for op in (0..=255u8).filter(|&op| op != HLT && op != 0xc7) {
        // PSW = 0002 first, so no condition's flag is up, then FFD7.
        for flags in [0x02, 0xd7] {
            // 0: LXI SP, stack; POP PSW; LXI H; the instruction at 7.
            // Its address bytes point to the HLT at 0040, or to a word of
            // the stack that does, and HL points there too.
            let mut program = vec![0x31, 0x00, 0x80, 0xf1, 0x21, 0x40, 0x00, op, 0x40, 0x00];
            program.extend([HLT; 0x80]);
            let mut b = Board::new(&program);
            b.mem[0x8000..0x8006].copy_from_slice(&[flags, 0x00, 0x40, 0x00, 0x40, 0x00]);
            // Shorter instructions have a HLT straight after them.
            let length = match op {
                0x01 | 0x11 | 0x21 | 0x31 | 0x22 | 0x2a | 0x32 | 0x3a | 0xc3 | 0xcb | 0xcd => 3,
                0xdd | 0xed | 0xfd => 3,
                _ if op >> 6 == 3 && matches!(op & 7, 2 | 4) => 3,
                0xd3 | 0xdb => 2,
                _ if matches!(op & 0xc7, 0x06 | 0xc6) => 2,
                _ => 1,
            };
            b.mem[7 + length..10].fill(HLT);
            let before = 10 + 10 + 10;
            let taken = {
                let mut core = Core::new();
                core.set_flags(flags);
                core.condition(op >> 3 & 7)
            };
            let states = b.run_to_halt() - before;
            let (not, yes) = manual_states(op);
            assert_eq!(states, if taken { yes } else { not }, "{op:02x} with flags {flags:02x}");
        }
    }
}

#[test]
fn a_program_loops_and_calls() {
    // 5 + 4 + ... + 1 by a subroutine, stored and sent to a port.
    let b = exec(&[
        0x31, 0x00, 0x10, // LXI SP,1000
        0x06, 0x05, // MVI B,5
        0xaf, // XRA A
        0xcd, 0x10, 0x00, // CALL 0010
        0x32, 0x00, 0x20, // STA 2000
        0xd3, 0x42, // OUT 42
        HLT, 0x00, // 0010:
        0x80, // ADD B
        0x05, // DCR B
        0xc2, 0x10, 0x00, // JNZ 0010
        0xc9, // RET
    ]);
    assert_eq!(b.mem[0x2000], 15);
    assert_eq!(b.outputs, [(0x42, 15)]);
    assert_eq!(b.core().sp, 0x1000);
    assert_eq!(b.mem[0x0ffe..0x1000], [0x09, 0x00]);
}

#[test]
fn each_kind_of_cycle_has_its_status_word() {
    let b = exec(&[
        0x31, 0x00, 0x10, // LXI SP
        0xe5, // PUSH H
        0xe1, // POP H
        0x32, 0x34, 0x12, // STA 1234
        0xdb, 0x07, // IN 7
        0xd3, 0x08, // OUT 8
        HLT,
    ]);
    assert_eq!(
        b.cycles,
        [
            (0xa2, 0),
            (0x82, 1),
            (0x82, 2),
            (0xa2, 3),
            (0x04, 0x0fff),
            (0x04, 0x0ffe),
            (0xa2, 4),
            (0x86, 0x0ffe),
            (0x86, 0x0fff),
            (0xa2, 5),
            (0x82, 6),
            (0x82, 7),
            (0x00, 0x1234),
            (0xa2, 8),
            (0x82, 9),
            (0x42, 0x0707),
            (0xa2, 10),
            (0x82, 11),
            (0x10, 0x0808),
            (0xa2, 12),
            (0x8a, 13),
        ]
    );
    assert_eq!(b.core().a(), !7);
    assert_eq!(b.outputs, [(8, !7)]);
}

#[test]
fn dad_leaves_the_bus_alone_for_two_cycles() {
    let mut b = Board::new(&[0x21, 0x01, 0x80, 0x29, HLT]); // LXI H,8001; DAD H
    b.run_to_halt();
    assert_eq!((b.core().hl(), b.core().carry), (2, true));
    assert_eq!(b.cycles.iter().map(|c| c.1).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
}

#[test]
fn xthl_swaps_with_the_stack() {
    let b = exec(&[0x31, 0x00, 0x10, 0x21, 0x34, 0x12, 0xe5, 0x21, 0x78, 0x56, 0xe3, HLT]);
    assert_eq!(b.core().hl(), 0x1234);
    assert_eq!(b.mem[0x0ffe..0x1000], [0x78, 0x56]);
    assert_eq!(b.core().sp, 0x0ffe);
}

/// READY at 0 puts in wait states, WAIT up, with DBIN held for a read
/// and WR for a write.
#[test]
fn ready_holds_a_cycle_in_wait_states() {
    let mut b = Board::new(&[0x32, 0x00, 0x20, HLT]); // STA 2000
    b.ready = false;
    b.run(8);
    assert_eq!(b.cpu.state(), State::Tw);
    assert!(b.pin(WAIT) && b.pin(DBIN) && b.pin(WR));
    assert_eq!(b.cycles, [(0xa2, 0)]);
    b.ready = true;
    // The rest of the fetch and two more reads.
    while b.cycles.len() < 4 {
        b.tick();
    }
    b.ready = false;
    b.run(5);
    assert_eq!(b.cpu.state(), State::Tw);
    assert!(b.pin(WAIT) && !b.pin(DBIN) && !b.pin(WR));
    assert_eq!((b.address(), b.data()), (Some(0x2000), Some(0)));
    b.mem[0x2000] = 9;
    b.ready = true;
    b.run_to_halt();
    assert_eq!(b.mem[0x2000], 0);
}

/// HOLD floats the buses in a read's T3 but only after a write's, and the
/// program goes on as if nothing had happened.
#[test]
fn hold_gives_the_buses_away() {
    let program = [0x3e, 0x5a, 0x32, 0x00, 0x20, 0x3c, 0x32, 0x01, 0x20, HLT];
    for start in 4..160 {
        let mut b = Board::new(&program);
        for _ in 0..start {
            b.tick();
        }
        b.hold = true;
        let mut guard = 0;
        while !b.pin(HLDA) {
            b.tick();
            guard += 1;
            assert!(guard < 40, "no HLDA from step {start}");
            assert!(!b.pin(HLDA) || b.pin(WR), "a write is over first");
        }
        b.run(1);
        assert_eq!((b.address(), b.data()), (None, None), "from step {start}");
        b.run(10);
        assert!(b.pin(HLDA) && !b.pin(DBIN) && b.pin(WR) && !b.pin(SYNC));
        b.hold = false;
        b.run(2);
        assert!(!b.pin(HLDA));
        b.run_to_halt_from_here();
        assert_eq!(b.mem[0x2000..0x2002], [0x5a, 0x5b], "from step {start}");
        assert_eq!(b.cpu.state(), State::Halted);
    }
}

impl Board {
    fn run_to_halt_from_here(&mut self) {
        for _ in 0..1000 {
            if self.cpu.state() == State::Halted {
                return;
            }
            self.run(1);
        }
        panic!("the program never halted");
    }
}

#[test]
fn a_halt_waits_with_the_buses_floating() {
    let mut b = exec(&[HLT]);
    b.run(3);
    assert!(b.pin(WAIT) && !b.pin(DBIN));
    assert_eq!((b.address(), b.data()), (None, None));
    // Interrupts are not enabled.
    b.int = true;
    b.run(20);
    assert_eq!(b.cpu.state(), State::Halted);
}

/// An interrupt ends a halt: its status word says both, INTE falls, and
/// the RST pushes the address after the HLT.
#[test]
fn an_interrupt_ends_a_halt() {
    let mut program = vec![0x31, 0x00, 0x10, EI, HLT, 0x04, HLT]; // INR B
    program.resize(0x38, NOP);
    program.extend([0x0c, 0xc9]); // 0038: INR C; RET
    let mut b = exec(&program);
    assert!(b.pin(INTE));
    b.cycles.clear();
    b.jam = vec![0xff];
    b.int = true;
    while !b.pin(SYNC) {
        b.tick();
    }
    assert!(!b.pin(INTE));
    b.int = false;
    b.run_to_halt_from_here();
    assert_eq!(b.cycles[..4], [(0x2b, 5), (0x04, 0x0fff), (0x04, 0x0ffe), (0xa2, 0x38)]);
    assert_eq!((b.core().regs[0], b.core().regs[1]), (1, 1));
}

/// A CALL can be jammed too: the program counter steps for none of its
/// bytes, and memory is not asked for them.
#[test]
fn an_interrupt_can_jam_a_call() {
    let mut b = Board::new(&[0x31, 0x00, 0x10, EI, NOP, NOP, 0x04, HLT]);
    b.mem[0x1234] = 0xc9;
    b.jam = vec![0xcd, 0x34, 0x12];
    b.int = true;
    while b.core().ie || b.cycles.len() < 5 {
        b.tick();
    }
    // Let go once the third byte is in.
    while !b.jam.is_empty() {
        b.tick();
    }
    b.int = false;
    b.run_to_halt_from_here();
    assert_eq!(b.cycles[5..8], [(0x23, 5), (0x03, 5), (0x03, 5)]);
    assert_eq!(b.mem[0x0ffe..0x1000], [0x05, 0x00]);
    assert_eq!(b.core().regs[0], 1);
}

/// The instruction after an EI always runs, so EI; RET leaves the stack
/// as it was before the next interrupt.
#[test]
fn an_interrupt_waits_an_instruction_after_ei() {
    let mut b = Board::new(&[0x31, 0x00, 0x10, EI, 0x04, 0x04, HLT]);
    b.mem[0x38] = HLT;
    b.jam = vec![0xff];
    b.int = true;
    b.run_to_halt_from_here();
    assert_eq!(b.core().regs[0], 1);
    assert_eq!(b.mem[0x0ffe], 5);
}

#[test]
fn reset_starts_from_zero_and_keeps_the_registers() {
    let mut b = exec(&[0x3e, 0x77, EI, HLT]);
    b.reset = true;
    b.run(3);
    assert_eq!((b.address(), b.data()), (None, None));
    assert!(!b.pin(WAIT) && !b.pin(INTE));
    assert_eq!(b.core().a(), 0x77);
    b.mem[0] = 0x47; // MOV B,A
    b.mem[1] = HLT;
    b.reset = false;
    b.cycles.clear();
    b.run_to_halt_from_here();
    b.run(1);
    assert_eq!(b.cycles[0], (0xa2, 0));
    assert_eq!(b.core().regs[0], 0x77);
    assert!(!b.core().ie);
}

#[test]
fn daa_adds_every_pair_of_decimals() {
    let bcd = |n: u32| (n / 10 * 16 + n % 10) as u8;
    for (x, y) in (0..100).flat_map(|x| (0..100).map(move |y| (x, y))) {
        let mut c = Core::new();
        c.set_a(bcd(x));
        c.alu(0, bcd(y));
        c.accumulator(4);
        assert_eq!((c.a(), c.carry), (bcd((x + y) % 100), x + y > 99), "{x} + {y}");
    }
}

/// The processor in the simulator and by its two-state code alike, given
/// random buses and control inputs.
#[test]
fn the_two_state_code_matches_the_simulation() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut four, mut two) = (I8080::new(), I8080::new());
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
            // A HLT is let go of by the interrupts, so make some EIs.
            if random() % 10 == 0 {
                (values[D], floating[D]) = (EI as u64, 0);
            }
            values[READY] = (random() % 6 != 0) as u64;
            floating[READY] = (random() % 9 == 0) as u64;
            values[HOLD] = random().is_multiple_of(20) as u64;
            values[INT] = random().is_multiple_of(4) as u64;
            floating[INT] = (random() % 11 == 0) as u64;
            values[RESET] = random().is_multiple_of(300) as u64;
        });
    assert!(compared > 100_000, "{compared}");
    assert!(driven > 10_000, "{driven}");
}

/// Runs the CP/M programs named in `DLS_8080_TESTS` (paths, with `:`
/// between them), such as the 8080 exerciser, machine cycle by machine
/// cycle without the pins, and prints what they print. They are other
/// people's work, so they are not kept here. In a release build:
///
/// `DLS_8080_TESTS=8080EXM.COM cargo test --release -p dls-parts i8080 -- --ignored --nocapture`
#[test]
#[ignore = "needs programs that are not in the repository"]
fn cpm_test_programs_pass() {
    let paths = std::env::var("DLS_8080_TESTS").expect("DLS_8080_TESTS names the programs");
    for path in paths.split(':') {
        let program = std::fs::read(path).unwrap();
        let mut mem = vec![0u8; 0x10000];
        mem[0x100..0x100 + program.len()].copy_from_slice(&program);
        // The entry at 5 returns; its address is also the memory's top.
        mem[5..8].copy_from_slice(&[0xc3, 0x00, 0xf0]);
        mem[0xf000] = 0xc9;
        let mut cpu = I8080::new();
        cpu.core.pc = 0x100;
        cpu.fetch(false);
        let (mut text, mut states) = (String::new(), 0u64);
        loop {
            if cpu.cycle == Cycle::Fetch {
                match cpu.addr {
                    0 => break,
                    5 if cpu.core.regs[1] == 2 => text.push(cpu.core.regs[3] as char),
                    5 if cpu.core.regs[1] == 9 => {
                        let from = cpu.core.pair(1) as usize;
                        text.extend(mem[from..].iter().take_while(|&&c| c != b'$').map(|&c| c as char));
                    }
                    _ => {}
                }
            }
            assert_ne!(cpu.cycle, Cycle::Halt, "{path} halted:\n{text}");
            if cpu.cycle.writes() {
                mem[cpu.addr as usize] = cpu.data;
            } else if cpu.cycle.reads() {
                cpu.data = mem[cpu.addr as usize];
                if cpu.cycle == Cycle::Fetch {
                    cpu.ir = cpu.data;
                }
            }
            states += cpu.states() as u64;
            if !cpu.next_cycle() {
                cpu.fetch(false);
            }
        }
        println!("{path}: {states} states\n{text}");
        let upper = text.to_uppercase();
        assert!(!upper.contains("ERROR") || upper.contains("NO ERROR"), "{path}");
        assert!(!upper.contains("FAIL"), "{path}");
    }
}
