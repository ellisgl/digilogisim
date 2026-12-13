use super::core::*;
use super::*;
use crate::{Clock, Not, Ram};
use dls_core::{Circuit, NullObserver, Simulator, US};

/// 64 KiB of memory that records every access.
struct Memory {
    bytes: Vec<u8>,
    trace: Vec<Access>,
}

impl Memory {
    /// Memory with `program` at `org` and the reset vector pointing at it.
    fn with_program(org: u16, program: &[u8]) -> Memory {
        let mut bytes = vec![0; 0x10000];
        bytes[org as usize..org as usize + program.len()].copy_from_slice(program);
        bytes[0xfffc] = org as u8;
        bytes[0xfffd] = (org >> 8) as u8;
        Memory { bytes, trace: Vec::new() }
    }
}

impl Bus for Memory {
    fn access(&mut self, access: Access) -> u8 {
        self.trace.push(access);
        match access {
            Access::Fetch(a) | Access::Read(a) => self.bytes[a as usize],
            Access::Write(a, v) => {
                self.bytes[a as usize] = v;
                0
            }
        }
    }
}

/// Resets, then runs until the program reaches an instruction that jumps
/// to itself (`JMP *`), or `limit` instructions. Returns the core.
fn run(mem: &mut Memory, limit: usize) -> Core {
    let mut core = Core::new();
    core.step(mem); // reset
    for _ in 0..limit {
        let pc = core.pc;
        if mem.bytes[pc as usize] == 0x4c
            && mem.bytes[pc as usize + 1] == pc as u8
            && mem.bytes[pc as usize + 2] == (pc >> 8) as u8
        {
            return core;
        }
        core.step(mem);
    }
    panic!("program did not finish in {limit} instructions (pc {:04x})", core.pc);
}

/// Cycles taken by one instruction at 0x0200, with operands chosen so no
/// page is crossed. After reset only I is set, so BPL, BVC, BCC and BNE
/// branch (to the same page) and the other branches do not.
fn cycles(opcode: u8) -> usize {
    cycles_on(Core::new(), opcode)
}

fn cycles_on(mut core: Core, opcode: u8) -> usize {
    let mut mem = Memory::with_program(0x0200, &[opcode, 0x10, 0x03]);
    core.step(&mut mem);
    mem.trace.clear();
    core.step(&mut mem);
    mem.trace.len()
}

#[test]
fn documented_opcodes_take_the_datasheet_cycles() {
    // (opcode, cycles), from the MOS programming manual.
    #[rustfmt::skip]
    let table: &[(u8, usize)] = &[
        (0x69, 2), (0x65, 3), (0x75, 4), (0x6d, 4), (0x7d, 4), (0x79, 4), (0x61, 6), (0x71, 5),
        (0x29, 2), (0x25, 3), (0x35, 4), (0x2d, 4), (0x3d, 4), (0x39, 4), (0x21, 6), (0x31, 5),
        (0x0a, 2), (0x06, 5), (0x16, 6), (0x0e, 6), (0x1e, 7),
        (0x24, 3), (0x2c, 4),
        (0x10, 3), (0x30, 2), (0x50, 3), (0x70, 2), (0x90, 3), (0xb0, 2), (0xd0, 3), (0xf0, 2),
        (0x00, 7),
        (0x18, 2), (0xd8, 2), (0x58, 2), (0xb8, 2),
        (0xc9, 2), (0xc5, 3), (0xd5, 4), (0xcd, 4), (0xdd, 4), (0xd9, 4), (0xc1, 6), (0xd1, 5),
        (0xe0, 2), (0xe4, 3), (0xec, 4), (0xc0, 2), (0xc4, 3), (0xcc, 4),
        (0xc6, 5), (0xd6, 6), (0xce, 6), (0xde, 7), (0xca, 2), (0x88, 2),
        (0x49, 2), (0x45, 3), (0x55, 4), (0x4d, 4), (0x5d, 4), (0x59, 4), (0x41, 6), (0x51, 5),
        (0xe6, 5), (0xf6, 6), (0xee, 6), (0xfe, 7), (0xe8, 2), (0xc8, 2),
        (0x4c, 3), (0x6c, 5), (0x20, 6),
        (0xa9, 2), (0xa5, 3), (0xb5, 4), (0xad, 4), (0xbd, 4), (0xb9, 4), (0xa1, 6), (0xb1, 5),
        (0xa2, 2), (0xa6, 3), (0xb6, 4), (0xae, 4), (0xbe, 4),
        (0xa0, 2), (0xa4, 3), (0xb4, 4), (0xac, 4), (0xbc, 4),
        (0x4a, 2), (0x46, 5), (0x56, 6), (0x4e, 6), (0x5e, 7),
        (0xea, 2),
        (0x09, 2), (0x05, 3), (0x15, 4), (0x0d, 4), (0x1d, 4), (0x19, 4), (0x01, 6), (0x11, 5),
        (0x48, 3), (0x08, 3), (0x68, 4), (0x28, 4),
        (0x2a, 2), (0x26, 5), (0x36, 6), (0x2e, 6), (0x3e, 7),
        (0x6a, 2), (0x66, 5), (0x76, 6), (0x6e, 6), (0x7e, 7),
        (0x40, 6), (0x60, 6),
        (0xe9, 2), (0xe5, 3), (0xf5, 4), (0xed, 4), (0xfd, 4), (0xf9, 4), (0xe1, 6), (0xf1, 5),
        (0x38, 2), (0xf8, 2), (0x78, 2),
        (0x85, 3), (0x95, 4), (0x8d, 4), (0x9d, 5), (0x99, 5), (0x81, 6), (0x91, 6),
        (0x86, 3), (0x96, 4), (0x8e, 4), (0x84, 3), (0x94, 4), (0x8c, 4),
        (0xaa, 2), (0xa8, 2), (0xba, 2), (0x8a, 2), (0x9a, 2), (0x98, 2),
    ];
    let wrong: Vec<String> = table
        .iter()
        .filter(|&&(op, n)| cycles(op) != n)
        .map(|&(op, n)| format!("{op:02x}: {} not {n}", cycles(op)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn page_crossings_and_taken_branches_add_cycles() {
    // LDA $02f0,X with X = $20 crosses into page 3.
    let mut mem = Memory::with_program(0x0200, &[0xa2, 0x20, 0xbd, 0xf0, 0x02]);
    mem.bytes[0x0310] = 0x42;
    let mut core = Core::new();
    core.step(&mut mem);
    core.step(&mut mem);
    mem.trace.clear();
    core.step(&mut mem);
    assert_eq!(core.a, 0x42);
    assert_eq!(
        mem.trace,
        [
            Access::Fetch(0x202),
            Access::Read(0x203),
            Access::Read(0x204),
            Access::Read(0x0210),
            Access::Read(0x0310)
        ],
        "dummy read before the carry"
    );
    // A taken branch to the same page is 3 cycles; across a page, 4.
    for (offset, n) in [(0x02u8, 3), (0x10, 4)] {
        let mut mem = Memory::with_program(0x02f0, &[0xd0, offset]);
        let mut core = Core::new();
        core.step(&mut mem);
        mem.trace.clear();
        core.step(&mut mem);
        assert_eq!(mem.trace.len(), n, "offset {offset:02x}");
    }
}

#[test]
fn reset_and_interrupt_sequences() {
    let mut mem = Memory::with_program(0x1234, &[]);
    let mut core = Core::new();
    core.step(&mut mem);
    assert_eq!(core.pc, 0x1234);
    assert_eq!(core.s, 0xfa, "reset decrements S three times");
    assert_eq!(mem.trace.len(), 7);
    assert!(mem.trace.iter().all(|a| !matches!(a, Access::Write(..))), "reset does not write");

    // BRK pushes the address after its padding byte, with B set.
    let mut mem = Memory::with_program(0x0300, &[0x00, 0xff]);
    mem.bytes[0xfffe] = 0x00;
    mem.bytes[0xffff] = 0x04;
    let mut core = Core::new();
    core.step(&mut mem);
    core.step(&mut mem);
    assert_eq!(core.pc, 0x0400);
    assert_eq!(&mem.bytes[0x1f8..0x1fb], [0x30 | FLAG_I, 0x02, 0x03], "P, PCL, PCH");
    // RTI returns there.
    mem.bytes[0x0400] = 0x40;
    core.step(&mut mem);
    assert_eq!(core.pc, 0x0302);

    // An IRQ is taken only with I clear, and pushes B clear.
    let mut mem = Memory::with_program(0x0300, &[0x58, 0xea, 0xea]);
    mem.bytes[0xffff] = 0x05;
    let mut core = Core::new();
    core.step(&mut mem);
    core.irq = true;
    core.step(&mut mem); // CLI: I was set when the instruction started
    assert_eq!(core.pc, 0x0301);
    core.step(&mut mem);
    assert_eq!(core.pc, 0x0500);
    assert_eq!(mem.bytes[0x1f8] & FLAG_B, 0);
    assert_eq!(&mem.bytes[0x1f9..0x1fb], [0x01, 0x03], "returns to the instruction it replaced");
}

#[test]
fn programs_compute_the_right_results() {
    // Sum 1..=10 into $10, call a subroutine that doubles it, and store
    // the stack pointer at $11.
    #[rustfmt::skip]
    let program = [
        0xa9, 0x00,       // lda #0
        0xa2, 0x0a,       // ldx #10
        0x86, 0x12,       // loop: stx $12
        0x18,             // clc
        0x65, 0x12,       // adc $12
        0xca,             // dex
        0xd0, 0xf8,       // bne loop
        0x20, 0x17, 0x02, // jsr double
        0x85, 0x10,       // sta $10
        0xba,             // tsx
        0x86, 0x11,       // stx $11
        0x4c, 0x14, 0x02, // jmp *
        0x0a,             // double: asl a
        0x60,             // rts
    ];
    let mut mem = Memory::with_program(0x0200, &program);
    let core = run(&mut mem, 1000);
    assert_eq!(mem.bytes[0x10], 110);
    assert_eq!(mem.bytes[0x11], 0xfa, "stack balanced");
    assert_eq!(core.x, 0xfa);
}

#[test]
fn decimal_mode_matches_the_nmos_chip() {
    let adc = |a: u8, b: u8, carry: bool| {
        let mut core = Core { a, p: FLAG_D | if carry { FLAG_C } else { 0 }, ..Core::new() };
        let mut mem = Memory::with_program(0, &[0x69, b]);
        core.reset = false;
        core.step(&mut mem);
        (core.a, core.p & (FLAG_C | FLAG_Z | FLAG_N | FLAG_V))
    };
    // N and V come from the sum before the high digit is adjusted.
    assert_eq!(adc(0x58, 0x46, true), (0x05, FLAG_C | FLAG_N | FLAG_V), "58 + 46 + 1 = 105");
    assert_eq!(adc(0x12, 0x34, false), (0x46, 0));
    assert_eq!(
        adc(0x99, 0x01, false),
        (0x00, FLAG_C | FLAG_N),
        "NMOS: N from the unadjusted sum, Z from binary"
    );
    assert_eq!(adc(0x79, 0x00, true), (0x80, FLAG_N | FLAG_V));
    let sbc = |a: u8, b: u8, carry: bool| {
        let mut core = Core { a, p: FLAG_D | if carry { FLAG_C } else { 0 }, ..Core::new() };
        let mut mem = Memory::with_program(0, &[0xe9, b]);
        core.reset = false;
        core.step(&mut mem);
        (core.a, core.p & FLAG_C)
    };
    assert_eq!(sbc(0x46, 0x12, true), (0x34, FLAG_C));
    assert_eq!(sbc(0x40, 0x13, true), (0x27, FLAG_C));
    assert_eq!(sbc(0x32, 0x02, false), (0x29, FLAG_C));
    assert_eq!(sbc(0x12, 0x21, true), (0x91, 0), "borrow");
}

#[test]
fn indirect_jump_wraps_within_its_page() {
    let mut mem = Memory::with_program(0x0200, &[0x6c, 0xff, 0x03]);
    mem.bytes[0x03ff] = 0x34;
    mem.bytes[0x0300] = 0x12;
    mem.bytes[0x0400] = 0x99;
    let mut core = Core::new();
    core.step(&mut mem);
    core.step(&mut mem);
    assert_eq!(core.pc, 0x1234);
}

/// The 6502 part in a circuit with 64 KiB of RAM: `rw` enables the RAM's
/// output, and writes land as φ2 falls.
fn computer(memory: &[u8]) -> Simulator {
    let mut c = Circuit::new("computer");
    let net = |c: &mut Circuit, name: &str, w| c.add_net(name, w).unwrap();
    let (clk, nclk, addr, data, rw, nrw) = (
        net(&mut c, "clk", 1),
        net(&mut c, "nclk", 1),
        net(&mut c, "addr", 16),
        net(&mut c, "data", 8),
        net(&mut c, "rw", 1),
        net(&mut c, "nrw", 1),
    );
    let image: Vec<u64> = memory.iter().map(|&b| b as u64).collect();
    c.add_part("clock", Box::new(Clock::with_period(US)), &[("out", clk)]).unwrap();
    c.add_part("cpu", Box::new(Mos6502::new()), &[("clk", clk), ("addr", addr), ("data", data), ("rw", rw)])
        .unwrap();
    c.add_part("inv_clk", Box::new(Not::new(1)), &[("in", clk), ("out", nclk)]).unwrap();
    c.add_part("inv_rw", Box::new(Not::new(1)), &[("in", rw), ("out", nrw)]).unwrap();
    c.add_part(
        "ram",
        Box::new(Ram::new(16, 8, &image).unwrap()),
        &[("addr", addr), ("d", data), ("we", nrw), ("clk", nclk), ("oe", rw), ("q", data)],
    )
    .unwrap();
    Simulator::new(c)
}

#[test]
fn the_part_makes_the_same_bus_cycles_as_the_core() {
    #[rustfmt::skip]
    let program = [
        0xa2, 0x05,       // ldx #5
        0xbd, 0xfd, 0x02, // loop: lda $02fd,x  (crosses a page)
        0x9d, 0x00, 0x04, // sta $0400,x
        0x48,             // pha
        0x68,             // pla
        0xca,             // dex
        0xd0, 0xf5,       // bne loop
        0x4c, 0x0d, 0x02, // jmp *
    ];
    let mut mem = Memory::with_program(0x0200, &program);
    for i in 0..8 {
        mem.bytes[0x0300 + i] = 0xa0 + i as u8;
    }
    let image = mem.bytes.clone();
    let mut sim = computer(&image);

    // The core on its own gives the expected cycles.
    let mut core = Core::new();
    while mem.trace.len() < 120 {
        core.step(&mut mem);
    }
    let expected: Vec<(u16, bool, Option<u8>)> = mem.trace[..120]
        .iter()
        .map(|a| match *a {
            Access::Fetch(x) | Access::Read(x) => (x, true, None),
            Access::Write(x, v) => (x, false, Some(v)),
        })
        .collect();

    // Sample the part's buses in the middle of each φ2-high phase.
    let (addr, data, rw) = (sim.net("addr").unwrap(), sim.net("data").unwrap(), sim.net("rw").unwrap());
    let mut seen = Vec::new();
    sim.run_until(US * 3 / 4, &mut NullObserver).unwrap();
    for _ in 0..120 {
        let read = sim.value(rw).to_u64() == Some(1);
        let a = sim.value(addr).to_u64().unwrap() as u16;
        let d = if read { None } else { sim.value(data).to_u64().map(|v| v as u8) };
        seen.push((a, read, d));
        sim.run_for(US, &mut NullObserver).unwrap();
    }
    assert_eq!(seen, expected);
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// Klaus Dormann's 6502 functional test
/// (<https://github.com/Klaus2m5/6502_65C02_functional_tests>), not
/// included here: set `DLS_6502_FUNCTIONAL_TEST` to the path of
/// `bin_files/6502_functional_test.bin` and run with `--ignored`. It
/// starts at $0400 and loops at $3469 on success, or elsewhere on failure.
#[test]
#[ignore]
fn klaus_dormann_functional_test() {
    for cmos in [false, true] {
        klaus_dormann("DLS_6502_FUNCTIONAL_TEST", cmos, 0x3469);
    }
}

/// Klaus Dormann's 65C02 extended opcodes test, from the same place:
/// set `DLS_65C02_EXTENDED_TEST` to the path of
/// `bin_files/65C02_extended_opcodes_test.bin` (built for the WDC chip,
/// with the Rockwell bit instructions) and run with `--ignored`. It loops
/// at $24f1 on success.
#[test]
#[ignore]
fn klaus_dormann_65c02_extended_opcodes_test() {
    klaus_dormann("DLS_65C02_EXTENDED_TEST", true, 0x24f1);
}

/// Runs one of Klaus Dormann's tests from $0400 until it loops, and
/// checks that it loops at `success`.
fn klaus_dormann(var: &str, cmos: bool, success: u16) {
    let path = std::env::var(var).unwrap_or_else(|_| panic!("set {var}"));
    let bytes = std::fs::read(path).unwrap();
    let mut mem = Memory { bytes, trace: Vec::new() };
    let mut core = Core { pc: 0x0400, reset: false, cmos, ..Core::new() };
    let mut instructions = 0u64;
    loop {
        let pc = core.pc;
        core.step(&mut mem);
        mem.trace.clear();
        instructions += 1;
        if core.pc == pc {
            assert_eq!(pc, success, "trapped at {pc:04x} after {instructions} instructions: {core:x?}");
            break;
        }
    }
}

#[test]
fn cmos_opcodes_take_the_datasheet_cycles() {
    #[rustfmt::skip]
    let table: &[(u8, usize)] = &[
        (0x80, 3), (0x12, 5), (0xb2, 5), (0x92, 5), (0x89, 2), (0x34, 4), (0x3c, 4),
        (0x1a, 2), (0x3a, 2), (0xda, 3), (0x5a, 3), (0xfa, 4), (0x7a, 4),
        (0x64, 3), (0x74, 4), (0x9c, 4), (0x9e, 5),
        (0x04, 5), (0x0c, 6), (0x14, 5), (0x1c, 6),
        (0x6c, 6), (0x7c, 6), (0xcb, 3), (0xdb, 3),
        (0x07, 5), (0xf7, 5), (0x0f, 6), (0x8f, 5),
        (0x02, 2), (0x44, 3), (0x54, 4), (0x5c, 8), (0xdc, 4), (0x03, 1), (0xfb, 1),
        // Shifts by abs,X skip the extra cycle in their page; INC / DEC
        // do not. Other read-modify-writes keep the NMOS counts.
        (0x1e, 6), (0x7e, 6), (0xfe, 7), (0xde, 7), (0x06, 5), (0x0e, 6),
        (0xad, 4), (0x8d, 4), (0x9d, 5), (0x20, 6), (0x60, 6), (0x00, 7),
    ];
    let wrong: Vec<String> = table
        .iter()
        .filter(|&&(op, n)| cycles_on(Core::cmos(), op) != n)
        .map(|&(op, n)| format!("{op:02x}: {} not {n}", cycles_on(Core::cmos(), op)))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn cmos_decimal_mode_has_valid_flags_and_an_extra_cycle() {
    let adc = |a: u8, b: u8| {
        let mut core = Core { a, p: FLAG_D, reset: false, ..Core::cmos() };
        let mut mem = Memory::with_program(0, &[0x69, b]);
        core.step(&mut mem);
        (core.a, core.p & (FLAG_C | FLAG_Z | FLAG_N), mem.trace.len())
    };
    assert_eq!(adc(0x99, 0x01), (0x00, FLAG_C | FLAG_Z, 3), "N and Z from the decimal result");
    assert_eq!(adc(0x79, 0x01), (0x80, FLAG_N, 3));
}

#[test]
fn cmos_bus_cycles_and_fixes() {
    // INC zp reads twice instead of writing the old value back.
    let mut mem = Memory::with_program(0x0200, &[0xe6, 0x10]);
    mem.bytes[0x10] = 5;
    let mut core = Core::cmos();
    core.step(&mut mem);
    mem.trace.clear();
    core.step(&mut mem);
    assert_eq!(
        mem.trace,
        [
            Access::Fetch(0x200),
            Access::Read(0x201),
            Access::Read(0x10),
            Access::Read(0x10),
            Access::Write(0x10, 6)
        ]
    );
    // JMP ($03ff) takes its high byte from $0400, not $0300.
    let mut mem = Memory::with_program(0x0200, &[0x6c, 0xff, 0x03]);
    (mem.bytes[0x3ff], mem.bytes[0x400], mem.bytes[0x300]) = (0x34, 0x12, 0x56);
    let mut core = Core::cmos();
    core.step(&mut mem);
    core.step(&mut mem);
    assert_eq!(core.pc, 0x1234);
    // BRK clears D; the pushed P keeps it.
    let mut mem = Memory::with_program(0x0200, &[0xf8, 0x00, 0x00]);
    mem.bytes[0xffff] = 0x05;
    let mut core = Core::cmos();
    for _ in 0..3 {
        core.step(&mut mem);
    }
    assert_eq!(core.pc, 0x0500);
    assert_eq!(core.p & FLAG_D, 0);
    assert_ne!(mem.bytes[0x1f8] & FLAG_D, 0);
}

#[test]
fn cmos_wai_waits_for_an_interrupt_and_stp_for_reset() {
    // WAI with IRQ masked: an IRQ wakes it to go on, not to the handler.
    let mut mem = Memory::with_program(0x0200, &[0xcb, 0xe8, 0xdb, 0xe8]);
    let mut core = Core::cmos();
    core.step(&mut mem);
    core.step(&mut mem);
    assert!(core.waiting);
    for _ in 0..5 {
        core.step(&mut mem);
    }
    assert_eq!((core.pc, core.x), (0x0201, 0), "still waiting");
    core.irq = true;
    core.step(&mut mem);
    assert_eq!(core.x, 1, "woke and ran INX");
    core.step(&mut mem);
    assert!(core.jammed, "STP");
    for _ in 0..5 {
        core.step(&mut mem);
    }
    assert_eq!(core.x, 1, "stopped");
    core.reset = true;
    core.step(&mut mem);
    assert_eq!((core.pc, core.jammed), (0x0200, false));
}

/// The two-state code makes the bus cycles the simulation code does, for
/// random bytes on the bus and random interrupts, resets and waits: with
/// every input driven, then with the control pins unconnected.
#[test]
fn two_state_code_matches_the_simulation() {
    use dls_core::BitIo;
    use dls_core::sim::host::PartHost;
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (cmos, float) in [(false, false), (true, false), (false, true), (true, true)] {
        let make = || if cmos { Mos6502::cmos() } else { Mos6502::new() };
        let (mut four, mut two) = (make(), make());
        let pins = four.pins();
        let mut host = PartHost::new(&pins);
        let n = pins.len();
        let (mut values, mut floating) = (vec![0u64; n], vec![0u64; n]);
        let mut out = vec![(0u64, 0u64); n];
        let mut driven: Vec<Option<Value>> = vec![None; n];
        let (mut writes, mut fetches) = (0, 0);
        for step in 0..60_000 {
            // The clock, a byte on the bus, and now and then a reset, an
            // interrupt or a wait. Reset is held at the start.
            values[CLK] = (step as u64 / 2) & 1;
            values[DATA] = random() & 0xff;
            floating[DATA] = if random() % 16 == 0 { 0x0f } else { 0 };
            values[DATA] &= !floating[DATA];
            // No opcode that stops the processor for good: JAM, STP, and
            // WAI with no interrupt to come.
            let stops = |byte: u64| byte & 0x0f == 0x02 || byte == 0xdb || (float && byte == 0xcb);
            if out[SYNC].0 & 1 == 1 && stops(values[DATA] | floating[DATA]) {
                (values[DATA], floating[DATA]) = (0xea, 0);
            }
            let level = |one_in: u64, r: u64| !r.is_multiple_of(one_in) as u64;
            values[RESET] = if step < 8 { 0 } else { level(4000, random()) };
            values[IRQ] = level(50, random());
            values[NMI] = level(300, random());
            values[RDY] = level(20, random());
            for (i, p) in pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
                if float && i >= RESET {
                    (values[i], floating[i]) = (0, 1);
                }
                let mask = if p.width == 64 { !0 } else { (1u64 << p.width) - 1 };
                host.set_input(i, Value::from_planes_u64(p.width, values[i], floating[i] & mask));
            }
            for (pin, v) in host.evaluate(&mut four, 0, step == 0) {
                driven[*pin as usize] = Some(v.clone());
            }
            let mut io = BitIo::new(0, false, &values, &floating, &mut out);
            if step == 0 {
                two.init_bits(&mut io);
            } else {
                two.eval_bits(&mut io);
            }
            for (pin, v) in driven.iter().enumerate().filter_map(|(pin, v)| Some((pin, v.as_ref()?))) {
                let (val, mask) = v.to_planes_u64().unwrap();
                let all = (1u64 << v.width()) - 1;
                let (bits, enabled) = (out[pin].0 & all, out[pin].1 & all);
                // Planes: a driven bit has no mask; `Z` has only its mask.
                assert_eq!(mask & val, 0, "the processor drives no X");
                assert_eq!((bits & !mask, enabled), (val, all & !mask), "pin {} step {step}", pins[pin].name);
            }
            writes += (step % 2 == 1 && out[RW].0 & 1 == 0) as u32;
            fetches += (step % 2 == 1 && out[SYNC].0 & 1 == 1) as u32;
        }
        assert!(
            writes > 1500 && fetches > 5000,
            "cmos {cmos}, floating {float}: {writes} writes, {fetches} fetches"
        );
    }
}
