use super::*;
use dls_core::BitIo;

/// A board for the processor, run by its two-state code half a clock
/// period at a time: 64K of memory, the bytes sent to the output ports,
/// and an input port that gives the lower half of its address, inverted.
struct Board {
    cpu: Z80,
    mem: Vec<u8>,
    outputs: Vec<(u16, u8)>,
    /// The control inputs, as levels.
    wait: bool,
    busrq: bool,
    int: bool,
    nmi: bool,
    reset: bool,
    /// The byte given to an interrupt's answer.
    vector: u8,
    /// What every input port reads, if not its address inverted.
    port: Option<u8>,
    values: [u64; 16],
    floating: [u64; 16],
    out: [(u64, u64); 16],
    step: usize,
    /// Each opcode fetch, read, write, input, output and answer to an
    /// interrupt: its letter (F, R, W, I, O or A) and address.
    cycles: Vec<(char, u16)>,
    /// The addresses of the refreshes.
    refreshes: Vec<u16>,
}

const HLT: u8 = 0x76;
const EI: u8 = 0xfb;

impl Board {
    fn new(program: &[u8]) -> Board {
        let mut mem = vec![0; 0x10000];
        mem[..program.len()].copy_from_slice(program);
        Board {
            cpu: Z80::new(),
            mem,
            outputs: Vec::new(),
            wait: true,
            busrq: true,
            int: true,
            nmi: true,
            reset: true,
            vector: 0xff,
            port: None,
            values: [0; 16],
            floating: [0; 16],
            out: [(0, 0); 16],
            step: 0,
            cycles: Vec::new(),
            refreshes: Vec::new(),
        }
    }

    /// Whether active-low output `pin` is driven, and low.
    fn low(&self, pin: usize) -> bool {
        self.out[pin] == (0, 1)
    }

    fn address(&self) -> Option<u16> {
        (self.out[A].1 != 0).then_some(self.out[A].0 as u16)
    }

    fn data(&self) -> Option<u8> {
        (self.out[D].1 != 0).then_some(self.out[D].0 as u8)
    }

    /// Half a clock period; the first of them, and every other, has the
    /// clock low.
    fn tick(&mut self) {
        self.values[CLK] = (self.step % 2) as u64;
        for (pin, level) in
            [(WAIT, self.wait), (BUSRQ, self.busrq), (INT, self.int), (NMI, self.nmi), (RESET, self.reset)]
        {
            self.values[pin] = level as u64;
        }
        let asked = (self.low(MREQ) || self.low(IORQ)) && self.low(RD) || self.low(IORQ) && self.low(M1);
        (self.values[D], self.floating[D]) = match (self.data(), self.address()) {
            (Some(v), _) => (v as u64, 0),
            (None, Some(_)) if self.low(M1) && self.low(IORQ) => (self.vector as u64, 0),
            (None, Some(a)) if asked && self.low(MREQ) => (self.mem[a as usize] as u64, 0),
            (None, Some(a)) if asked => (self.port.unwrap_or(!a as u8) as u64, 0),
            _ => (0, 0xff),
        };
        let before = self.out;
        let mut io = BitIo::new(0, false, &self.values, &self.floating, &mut self.out);
        if self.step == 0 {
            self.cpu.init_bits(&mut io);
        } else {
            self.cpu.eval_bits(&mut io);
        }
        let was = |pin: usize| before[pin] == (0, 1);
        let fell = |b: &Board, pin| b.low(pin) && !was(pin);
        if let Some(a) = self.address() {
            if fell(self, MREQ) && self.low(RFSH) {
                assert!(!self.low(RD));
                self.refreshes.push(a);
            } else if fell(self, RD) {
                let fetch = if self.low(M1) { 'F' } else { 'R' };
                self.cycles.push((if self.low(IORQ) { 'I' } else { fetch }, a));
            } else if fell(self, WR) {
                self.cycles.push((if self.low(IORQ) { 'O' } else { 'W' }, a));
            } else if fell(self, IORQ) {
                assert!(self.low(M1));
                self.cycles.push(('A', a));
            }
        }
        // A write ends as WR rises, the byte and the address still there.
        if was(WR) && !self.low(WR) {
            let (a, v) = (self.address().unwrap(), self.data().unwrap());
            if was(IORQ) {
                self.outputs.push((a, v));
            } else {
                self.mem[a as usize] = v;
            }
        }
        self.step += 1;
    }

    /// Runs `states` clock periods.
    fn run(&mut self, states: usize) -> &mut Board {
        for _ in 0..states * 2 {
            self.tick();
        }
        self
    }

    /// Runs until a HALT; the T states it took from the start, the HALT's
    /// own apart.
    fn run_to_halt(&mut self) -> usize {
        for states in 0..100_000usize {
            // Its first T state ends the HALT's fetch.
            if self.cpu.is_halted() {
                // The two T states after a reset, the HALT's four, and the
                // one that shows it has ended.
                return states.saturating_sub(7);
            }
            self.run(1);
        }
        panic!("the program never halted");
    }

    fn core(&self) -> &Core {
        self.cpu.core()
    }
}

/// Runs `program` to its HALT.
fn exec(program: &[u8]) -> Board {
    let mut b = Board::new(program);
    b.run_to_halt();
    b
}

/// The T states of instructions of each kind, from Zilog's manual.
#[test]
fn instructions_take_the_manuals_states() {
    for (code, states) in [
        (&[0x00][..], 4),
        (&[0x01, 0x34, 0x12], 10),
        (&[0x02], 7),
        (&[0x03], 6),
        (&[0x04], 4),
        (&[0x06, 0x01], 7),
        (&[0x09], 11),
        (&[0x10, 0x00], 13),
        (&[0x18, 0x00], 12),
        (&[0x20, 0x00], 7),
        (&[0x28, 0x00], 12),
        (&[0x22, 0x00, 0x90], 16),
        (&[0x32, 0x00, 0x90], 13),
        (&[0x34], 11),
        (&[0x36, 0x01], 10),
        (&[0x7e], 7),
        (&[0x86], 7),
        (&[0xc0], 5),
        (&[0xc5], 11),
        (&[0xc4, 0x00, 0x00], 10),
        (&[0xd3, 0x00], 11),
        (&[0xdb, 0x00], 11),
        (&[0xe3], 19),
        (&[0xf9], 6),
        (&[0xcb, 0x00], 8),
        (&[0xcb, 0x06], 15),
        (&[0xcb, 0x46], 12),
        (&[0xdd, 0x09], 15),
        (&[0xdd, 0x23], 10),
        (&[0xdd, 0x34, 0x01], 23),
        (&[0xdd, 0x36, 0x01, 0x02], 19),
        (&[0xdd, 0x7e, 0x01], 19),
        (&[0xdd, 0xcb, 0x01, 0x06], 23),
        (&[0xfd, 0xcb, 0x01, 0x46], 20),
        (&[0xdd, 0xe3], 23),
        (&[0xed, 0x40], 12),
        (&[0xed, 0x41], 12),
        (&[0xed, 0x42], 15),
        (&[0xed, 0x43, 0x00, 0x90], 20),
        (&[0xed, 0x44], 8),
        (&[0xed, 0x46], 8),
        (&[0xed, 0x57], 9),
        (&[0xed, 0x67], 18),
        (&[0xed, 0xa0], 16),
        (&[0xed, 0xa1], 16),
        (&[0xed, 0xa2], 16),
        (&[0xed, 0xa3], 16),
    ] {
        // LD SP,8000 first; the flags start as ones, the registers as 0.
        let mut program = vec![0x31, 0x00, 0x80, 0x21, 0x00, 0x90];
        program.extend(code);
        program.push(HLT);
        let mut b = Board::new(&program);
        assert_eq!(b.run_to_halt() - 20, states, "{code:02x?}");
    }
    // LDIR takes 21 for each byte but the last. LD BC,3; LDIR.
    assert_eq!(Board::new(&[0x01, 0x03, 0x00, 0xed, 0xb0, HLT]).run_to_halt(), 10 + 21 + 21 + 16);
}

#[test]
fn a_program_loops_and_calls() {
    // 5 + 4 + ... + 1 by a subroutine, stored and sent to a port.
    let b = exec(&[
        0x31, 0x00, 0x10, // LD SP,1000
        0x06, 0x05, // LD B,5
        0xaf, // XOR A
        0xcd, 0x10, 0x00, // CALL 0010
        0x32, 0x00, 0x20, // LD (2000),A
        0xd3, 0x42, // OUT (42),A
        HLT, 0x00, // 0010:
        0x80, // ADD A,B
        0x10, 0xfd, // DJNZ 0010
        0xc9, // RET
    ]);
    assert_eq!(b.mem[0x2000], 15);
    assert_eq!(b.outputs, [(0x0f42, 15)]);
    assert_eq!(b.core().sp, 0x1000);
    assert_eq!(b.mem[0x0ffe..0x1000], [0x09, 0x00]);
}

#[test]
fn each_kind_of_cycle_has_its_signals() {
    let b = exec(&[
        0x3e, 0x12, // LD A,12
        0x32, 0x34, 0x12, // LD (1234),A
        0xdb, 0x07, // IN A,(7)
        0xd3, 0x08, // OUT (8),A
        0xdd, 0xcb, 0x05, 0xc6, // SET 0,(IX+5)
        HLT,
    ]);
    assert_eq!(
        b.cycles[..17],
        [
            ('F', 0),
            ('R', 1),
            ('F', 2),
            ('R', 3),
            ('R', 4),
            ('W', 0x1234),
            ('F', 5),
            ('R', 6),
            ('I', 0x1207),
            ('F', 7),
            ('R', 8),
            ('O', 0xf808),
            ('F', 9),
            ('F', 10),
            // The DD CB's displacement and opcode are plain reads.
            ('R', 11),
            ('R', 12),
            ('R', 5),
        ]
    );
    // One refresh for each fetch, R counting up.
    assert_eq!(b.refreshes[..6], [0, 1, 2, 3, 4, 5]);
}

/// The levels of a fetch's signals in each half of its T states, as the
/// manual draws them.
#[test]
fn a_fetch_has_the_manuals_waveform() {
    let mut b = Board::new(&[0x00; 4]);
    // The clock's first low half, and the two T states after a reset.
    b.tick();
    b.run(2);
    let mut seen = Vec::new();
    for _ in 0..8 {
        b.tick();
        let levels: String =
            [M1, MREQ, RD, RFSH].iter().map(|&pin| if b.low(pin) { '_' } else { '-' }).collect();
        seen.push(levels);
    }
    assert_eq!(seen, ["_---", "___-", "___-", "___-", "---_", "-_-_", "-_-_", "---_"]);
}

/// WAIT at 0 puts in wait states, with what the cycle asks for held.
#[test]
fn wait_holds_a_cycle_in_wait_states() {
    let mut b = Board::new(&[0x32, 0x00, 0x20, HLT]); // LD (2000),A
    b.wait = false;
    b.run(12);
    assert!(b.low(M1) && b.low(MREQ) && b.low(RD));
    assert_eq!(b.cycles, [('F', 0)]);
    b.wait = true;
    while b.cycles.len() < 3 {
        b.tick();
    }
    b.run(2);
    b.wait = false;
    b.run(9);
    assert!(b.low(MREQ) && b.low(WR));
    assert_eq!((b.address(), b.data()), (Some(0x2000), Some(0xff)));
    assert_eq!(b.mem[0x2000], 0);
    b.wait = true;
    b.run_to_halt();
    assert_eq!(b.mem[0x2000], 0xff);
}

/// BUSRQ floats the buses between machine cycles, and the program goes on
/// as if nothing had happened.
#[test]
fn busrq_gives_the_buses_away() {
    let program = [0x3e, 0x5a, 0x32, 0x00, 0x20, 0x3c, 0x32, 0x01, 0x20, HLT];
    for start in 4..100 {
        let mut b = Board::new(&program);
        for _ in 0..start {
            b.tick();
        }
        b.busrq = false;
        for _ in 0..20 {
            if !b.low(BUSAK) {
                b.tick();
            }
        }
        assert!(b.low(BUSAK), "from step {start}");
        b.run(10);
        assert_eq!((b.address(), b.data()), (None, None), "from step {start}");
        assert!([MREQ, IORQ, RD, WR].iter().all(|&pin| b.out[pin].1 == 0));
        b.busrq = true;
        b.run(2);
        assert!(!b.low(BUSAK));
        b.run_to_halt();
        assert_eq!(b.mem[0x2000..0x2002], [0x5a, 0x5b], "from step {start}");
    }
}

/// A halt goes on fetching, and refreshing memory, at the same address.
#[test]
fn a_halt_fetches_and_refreshes() {
    let mut b = exec(&[HLT, 0x04]);
    b.run(2);
    assert!(b.low(HALT));
    b.refreshes.clear();
    b.cycles.clear();
    b.run(40);
    assert_eq!(b.cycles, [('F', 1); 10]);
    assert!(b.refreshes.windows(2).all(|w| w[1] == w[0] + 1));
    // Interrupts are not enabled.
    b.int = false;
    b.run(20);
    assert!(b.low(HALT));
    assert_eq!(b.core().regs[0], 0);
}

/// LD SP,1000; IM `mode`; EI; HALT; INC B; HALT, and at `at`, INC C; EI;
/// RETI.
fn interrupted(mode: u8, at: usize) -> Board {
    let im = [0x46, 0x56, 0x5e][mode as usize];
    let mut b = Board::new(&[0x31, 0x00, 0x10, 0xed, im, EI, HLT, 0x04, HLT]);
    b.mem[at..at + 4].copy_from_slice(&[0x0c, EI, 0xed, 0x4d]);
    b.run_to_halt();
    b.run(8);
    assert!(b.low(HALT));
    b.cycles.clear();
    b
}

/// Runs from an interrupt's answer to the first fetch at `to`: the T
/// states between.
fn answer(b: &mut Board, to: u16) -> usize {
    b.int = false;
    let mut ticks = 0;
    let mut from = 0;
    while b.cycles.last() != Some(&('F', to)) {
        b.tick();
        ticks += 1;
        if b.low(M1) && b.low(IORQ) && from == 0 {
            // IORQ comes in the third T state, half a clock in.
            from = ticks - 5;
            b.int = true;
        }
        assert!(ticks < 200);
    }
    // MREQ comes half a clock into the fetch.
    (ticks - 1 - from) / 2
}

#[test]
fn an_interrupt_in_mode_1_ends_a_halt() {
    let mut b = interrupted(1, 0x38);
    assert_eq!(answer(&mut b, 0x38), 13);
    assert!(!b.low(HALT));
    b.run_to_halt();
    let from = b.cycles.iter().position(|c| c.0 == 'A').unwrap();
    assert_eq!(b.cycles[from..from + 4], [('A', 7), ('W', 0x0fff), ('W', 0x0ffe), ('F', 0x38)]);
    assert_eq!((b.core().regs[0], b.core().regs[1]), (1, 1));
}

#[test]
fn an_interrupt_in_mode_0_runs_what_it_is_given() {
    let mut b = interrupted(0, 0x28);
    b.vector = 0xef; // RST 28
    assert_eq!(answer(&mut b, 0x28), 13);
    b.run_to_halt();
    assert_eq!((b.core().regs[0], b.core().regs[1]), (1, 1));
}

#[test]
fn an_interrupt_in_mode_2_goes_by_the_table() {
    let mut b = interrupted(2, 0x3456);
    b.mem[0x0042] = 0x56;
    b.mem[0x0043] = 0x34;
    b.vector = 0x42;
    assert_eq!(answer(&mut b, 0x3456), 19);
    b.run_to_halt();
    assert_eq!((b.core().regs[0], b.core().regs[1]), (1, 1));
}

/// An NMI needs only its edge, interrupts enabled or not; RETN brings the
/// interrupt enable back.
#[test]
fn an_nmi_goes_to_0066() {
    let mut b = Board::new(&[0x31, 0x00, 0x10, EI, HLT, 0x04, HLT]);
    b.mem[0x66..0x69].copy_from_slice(&[0x0c, 0xed, 0x45]);
    b.run_to_halt();
    // It stays low, which asks for no more.
    b.nmi = false;
    b.cycles.clear();
    while b.cycles.last() != Some(&('F', 0x66)) {
        b.tick();
    }
    assert!(!b.core().iff1 && b.core().iff2);
    b.run_to_halt();
    assert!(b.core().iff1);
    assert_eq!((b.core().regs[0], b.core().regs[1]), (1, 1));
}

/// The instruction after an EI always runs, so EI; RET leaves the stack
/// as it was before the next interrupt.
#[test]
fn an_interrupt_waits_an_instruction_after_ei() {
    let mut b = Board::new(&[0x31, 0x00, 0x10, 0xed, 0x56, EI, 0x04, 0x04, HLT]);
    b.mem[0x38] = HLT;
    b.int = false;
    b.run_to_halt();
    assert_eq!(b.core().regs[0], 1);
    assert_eq!(b.mem[0x0ffe], 7);
}

#[test]
fn reset_starts_from_zero() {
    let mut b = exec(&[0x06, 0x77, EI, HLT]);
    b.reset = false;
    b.run(3);
    assert_eq!((b.address(), b.data()), (None, None));
    assert!(![M1, MREQ, IORQ, RD, WR, RFSH, HALT, BUSAK].iter().any(|&pin| b.low(pin)));
    b.reset = true;
    b.cycles.clear();
    b.mem[0] = 0x04; // INC B
    b.mem[1] = HLT;
    b.run_to_halt();
    assert_eq!(b.cycles[0], ('F', 0));
    assert_eq!(b.core().regs[0], 0x78);
    assert!(!b.core().iff1);
}

#[test]
fn daa_adds_and_subtracts_every_pair_of_decimals() {
    let bcd = |n: u32| (n / 10 * 16 + n % 10) as u8;
    for (x, y) in (0..100).flat_map(|x| (0..100).map(move |y| (x, y))) {
        for (op, result, carry) in [(0, (x + y) % 100, x + y > 99), (2, (x + 100 - y) % 100, x < y)] {
            let mut c = Core::new();
            c.set_a(bcd(x));
            c.alu(op, bcd(y));
            c.accumulator(4);
            assert_eq!((c.a(), c.f & core::C != 0), (bcd(result), carry), "{x}, {y}, op {op}");
        }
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
    let (mut four, mut two) = (Z80::new(), Z80::new());
    let mut driven = 0;
    let compared =
        crate::bench::check_two_state(&mut four, &mut two, 80_000, 0, |step, values, floating, out| {
            driven += (out[D].1 != 0) as u32;
            // The inputs change while the clock does not.
            if step % 2 == 0 {
                values[CLK] ^= 1;
                return;
            }
            (values[D], floating[D]) = (random() & 0xff, if random() % 8 == 0 { 0xff } else { 0 });
            values[WAIT] = (random() % 6 != 0) as u64;
            floating[WAIT] = (random() % 9 == 0) as u64;
            values[BUSRQ] = (random() % 20 != 0) as u64;
            values[INT] = (random() % 4 != 0) as u64;
            floating[INT] = (random() % 11 == 0) as u64;
            values[NMI] = (random() % 30 != 0) as u64;
            values[RESET] = (random() % 300 != 0) as u64;
        });
    assert!(compared > 100_000, "{compared}");
    assert!(driven > 5_000, "{driven}");
}

/// Runs the CP/M programs named in `DLS_Z80_TESTS` (paths, with `:`
/// between them), such as ZEXDOC and ZEXALL, machine cycle by machine
/// cycle without the pins, and prints what they print. They are other
/// people's work, so they are not kept here. In a release build:
///
/// `DLS_Z80_TESTS=zexall.com cargo test --release -p dls-parts z80 -- --ignored --nocapture`
#[test]
#[ignore = "needs programs that are not in the repository"]
fn cpm_test_programs_pass() {
    let paths = std::env::var("DLS_Z80_TESTS").expect("DLS_Z80_TESTS names the programs");
    std::thread::scope(|s| {
        for path in paths.split(':') {
            s.spawn(move || run_cpm(path));
        }
    });
}

fn run_cpm(path: &str) {
    let program = std::fs::read(path).unwrap();
    let mut mem = vec![0u8; 0x10000];
    mem[0x100..0x100 + program.len()].copy_from_slice(&program);
    // The entry at 5 returns; its address is also the memory's top.
    mem[5..8].copy_from_slice(&[0xc3, 0x00, 0xf0]);
    mem[0xf000] = 0xc9;
    let mut cpu = Z80::new();
    cpu.core.pc = 0x100;
    cpu.begin(Task::Instruction);
    cpu.fetch();
    let (mut text, mut states) = (String::new(), 0u64);
    loop {
        if cpu.cycle == Cycle::Fetch && cpu.prefix == Prefix::None {
            match cpu.addr {
                0 => break,
                5 if cpu.core.regs[1] == 2 => text.push(cpu.core.regs[3] as char),
                5 if cpu.core.regs[1] == 9 => {
                    let from = cpu.core.de() as usize;
                    text.extend(mem[from..].iter().take_while(|&&c| c != b'$').map(|&c| c as char));
                }
                _ => {}
            }
        }
        assert!(!cpu.halted, "{path} halted:\n{text}");
        match cpu.cycle {
            Cycle::Fetch => {
                cpu.data = mem[cpu.addr as usize];
                cpu.opcode();
                cpu.core.refresh();
            }
            Cycle::Read => cpu.data = mem[cpu.addr as usize],
            Cycle::Write => mem[cpu.addr as usize] = cpu.data,
            _ => {}
        }
        states += (cpu.len + cpu.cycle.waits()) as u64;
        cpu.end_cycle();
    }
    println!("{path}: {states} T states\n{text}");
    let upper = text.to_uppercase();
    assert!(upper.contains("TESTS COMPLETE"), "{path}");
    assert!(!upper.contains("ERROR"), "{path}");
}

/// The EGL80 example's ROM on the processor alone, with 16K of memory and
/// no picture: its keys go straight into the queue it keeps for them.
struct Egl80(Board);

impl Egl80 {
    // Where the ROM (examples/egl80/rom.asm) keeps the place of the
    // last key typed, BREAK, that place at BREAK, the queue of keys and the
    // picture's text.
    const KIN: usize = 0x400f;
    const BRK: usize = 0x4011;
    const KBRK: usize = 0x40a7;
    const KQ: usize = 0x40a8;
    const DFILE: usize = 0x40c4;

    fn new() -> Egl80 {
        let rom = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/egl80/rom.bin");
        let mut m = Egl80(Board::new(&std::fs::read(rom).unwrap()));
        m.0.port = Some(0x1f); // no key held, and no sound
        m.wait(400_000);
        m
    }

    /// Types `text` while a tape turns when the ROM wants it to, playing
    /// `sound`, the times at which its level changes. Gives what the ROM
    /// recorded, the same way, once it has stopped the tape.
    fn with_tape(&mut self, text: &str, sound: &[usize]) -> Vec<usize> {
        const STEP: usize = 8;
        self.0.outputs.clear();
        self.typed(text);
        let (mut recorded, mut level, mut time, mut next) = (Vec::new(), false, 0, 0);
        while self.0.outputs.last().is_some_and(|&(_, v)| v & 8 != 0) || time == 0 {
            while sound.get(next).is_some_and(|&t| t <= time) {
                next += 1;
            }
            self.0.port = Some(if next % 2 == 1 { 0x9f } else { 0x1f });
            self.0.cycles.clear();
            self.0.run(STEP);
            time += STEP;
            if self.0.outputs.last().is_some_and(|&(_, v)| (v & 4 != 0) != level) {
                level = !level;
                recorded.push(time);
            }
            assert!(time < 40_000_000, "the tape still turns");
        }
        self.0.port = Some(0x1f);
        self.wait(400_000);
        recorded
    }

    /// Runs until the ROM waits for a key, or for `states` at most.
    fn wait(&mut self, states: usize) {
        for _ in 0..states / 500 {
            self.0.cycles.clear();
            self.0.run(500);
            if self.0.cycles.iter().filter(|c| **c == ('R', Self::KIN as u16)).count() > 3 {
                break;
            }
        }
    }

    /// Types `text`, each key as the one before it is taken, a `|` being
    /// BREAK; and waits for the answer, though not for ever.
    fn typed(&mut self, text: &str) -> &mut Egl80 {
        for c in text.bytes() {
            let b = &mut self.0;
            if c == b'|' {
                b.mem[Self::KBRK] = b.mem[Self::KIN];
                b.mem[Self::BRK] = 3;
            } else {
                let next = (b.mem[Self::KIN] + 1) % 16;
                b.mem[Self::KQ + next as usize] = if c == b'\n' { 13 } else { c };
                b.mem[Self::KIN] = next;
            }
            self.wait(300_000);
        }
        self
    }

    /// The last `n` lines of the picture above the cursor's.
    fn last(&self, n: usize) -> Vec<String> {
        let mut rows = self.0.mem[Self::DFILE..].split(|&b| b == HLT);
        let mut shown: Vec<String> = Vec::new();
        for row in rows.by_ref().take(24) {
            let row: String = row.iter().map(|b| ((b & 0x3f) + b' ') as char).collect();
            shown.push(row.trim_end().into());
        }
        while shown.last().is_some_and(|r| r.is_empty()) {
            shown.pop();
        }
        shown.split_off(shown.len() - n)
    }
}

#[test]
fn the_egl80_does_sums() {
    let mut m = Egl80::new();
    assert_eq!(m.last(3), ["EGL80 BASIC", "16149 BYTES FREE", "READY"]);
    for (sum, answer) in [
        ("2+3*4", "14"),
        ("(2+3)*4-1", "19"),
        ("-7/2", "-3"),
        ("17%5", "2"),
        ("3<4 AND 5>=6", "0"),
        ("ABS(-9)", "9"),
    ] {
        m.typed(&format!("PRINT {sum}\n"));
        assert_eq!(m.last(2), [answer, "READY"], "{sum}");
    }
}

/// SAVE and LOAD: a name picks a program, or none the next one; a tape that
/// stops short or is damaged is an error, and leaves no program.
#[test]
fn the_egl80_keeps_programs_on_tape() {
    let mut m = Egl80::new();
    m.typed("10 PRINT 6*7\n");
    let one = m.with_tape("SAVE \"ONE\"\n", &[]);
    assert_eq!(m.last(2), ["SAVE \"ONE\"", "READY"]);
    m.typed("NEW\n10 PRINT 1\n20 REM ANOTHER\n");
    let two = m.with_tape("SAVE \"TWO\"\n", &[]);

    // Both on one tape, with a pause between them.
    let after = one.last().unwrap() + 400_000;
    let tape: Vec<usize> = one.iter().copied().chain(two.iter().map(|t| t + after)).collect();
    m.typed("NEW\n");
    m.with_tape("LOAD \"TWO\"\n", &tape);
    m.typed("LIST\n");
    assert_eq!(m.last(8)[..3], ["LOAD \"TWO\"", "ONE", "TWO"], "the names it finds");
    assert_eq!(m.last(3), ["10 PRINT 1", "20 REM ANOTHER", "READY"]);
    m.with_tape("LOAD\n", &tape);
    m.typed("RUN\n");
    assert_eq!(m.last(2), ["42", "READY"]);

    let mut bad = two.clone();
    bad.truncate(two.len() - 60);
    m.with_tape("LOAD\n", &bad);
    assert_eq!(m.last(2), ["TAPE ERROR", "READY"]);
    m.typed("LIST\n");
    assert_eq!(m.last(2), ["LIST", "READY"]);
    m.typed("SAVE \"\"X\n");
    assert_eq!(m.last(2), ["SYNTAX ERROR", "READY"]);
}

#[test]
fn the_egl80_runs_programs() {
    let mut m = Egl80::new();
    // The lines are put in order.
    m.typed("20 PRINT N*N;\" \";\n10 FOR N=1 TO 5\n30 NEXT N\n40 GOSUB 100\n50 GOTO 50\n");
    m.typed("100 IF N>5 THEN PRINT \"DONE\"\n110 RETURN\nRUN\n");
    assert_eq!(m.last(1), ["1 4 9 16 25 DONE"]);
    m.typed("|");
    assert_eq!(m.last(3), ["1 4 9 16 25 DONE", "BREAK IN 50", "READY"]);
    // A number alone takes its line out.
    m.typed("50\n40\nLIST\n");
    let left = [
        "10 FOR N=1 TO 5",
        "20 PRINT N*N;\" \";",
        "30 NEXT N",
        "100 IF N>5 THEN PRINT \"DONE\"",
        "110 RETURN",
    ];
    assert_eq!(m.last(6)[..5], left);
    m.typed("NEW\n10 INPUT X\n20 POKE 24576,X\n30 PRINT PEEK(24576)+1\nRUN\n41\n");
    assert_eq!(m.last(3), ["? 41", "42", "READY"]);
}

/// The programs in `docs/guide/basic-egl80.md` print what it says. One is
/// a `basic` block, and the `text` block after it what `RUN` shows, with
/// what is typed to an `INPUT` after its question mark.
#[test]
fn the_egl80_manual_is_right() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/basic-egl80.md");
    let manual = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let programs: Vec<&str> = manual.split("```basic\n").skip(1).collect();
    assert!(programs.len() > 5);
    for text in programs {
        let (program, rest) = text.split_once("```").unwrap();
        let output = rest.split_once("```text\n").unwrap().1.split_once("\n```").unwrap().0;
        let mut m = Egl80::new();
        m.typed(program).typed("CLS\nRUN\n");
        for answer in output.lines().filter_map(|l| Some(l.split_once("? ")?.1)) {
            m.typed(&format!("{answer}\n"));
        }
        m.wait(4_000_000);
        let shown = m.last(output.lines().count() + 2);
        let output: Vec<&str> = output.lines().collect();
        assert_eq!(
            (shown[0].as_str(), shown.last().unwrap().as_str()),
            ("RUN", "READY"),
            "{program}{shown:?}"
        );
        assert_eq!(shown[1..=output.len()], output, "{program}");
    }
}
