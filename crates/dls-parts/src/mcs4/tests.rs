use super::i4004::Core;
use super::*;
use dls_core::{Circuit, NS, NullObserver, Simulator};

/// A core that has carried out `program`'s instructions, from address 0,
/// until it has run `steps` of them, with TEST at 0.
fn exec(program: &[u8], steps: usize) -> Core {
    let mut core = Core::new();
    for _ in 0..steps {
        let pc = core.pc() as usize;
        let op = program.get(pc).copied().unwrap_or(0);
        core.set_pc(core.pc() + 1);
        if i4004::two_words(op) {
            let second = program.get(pc + 1).copied().unwrap_or(0);
            core.set_pc(core.pc() + 1);
            core.two_word(op, second, false);
        } else {
            core.one_word(op);
        }
    }
    core
}

#[test]
fn add_and_sub_carry_and_borrow_as_the_manual_says() {
    // LDM 9; XCH R0; LDM 8; ADD R0: 8 + 9 = 17, so 1 and a carry.
    let core = exec(&[0xd9, 0xb0, 0xd8, 0x80], 4);
    assert_eq!((core.acc, core.cy), (1, true));
    // With the carry in: LDM 1; XCH R0; STC; LDM 2; ADD R0 = 4.
    let core = exec(&[0xd1, 0xb0, 0xfa, 0xd2, 0x80], 5);
    assert_eq!((core.acc, core.cy), (4, false));
    // SUB with no borrow in (the carry clear): 5 - 3 = 2, carry set as
    // there was no borrow.
    let core = exec(&[0xd3, 0xb0, 0xd5, 0x90], 4);
    assert_eq!((core.acc, core.cy), (2, true));
    // 3 - 5 borrows: 14, carry clear.
    let core = exec(&[0xd5, 0xb0, 0xd3, 0x90], 4);
    assert_eq!((core.acc, core.cy), (14, false));
    // The carry is complemented and added, so a set carry before SUB is
    // a borrow in: 5 - 3 - 1 = 1. (A multi-digit subtraction runs CMC
    // between digits.)
    let core = exec(&[0xd3, 0xb0, 0xfa, 0xd5, 0x90], 5);
    assert_eq!((core.acc, core.cy), (1, true));
}

#[test]
fn the_accumulator_group_does_what_the_table_says() {
    // RAL: 1001 with carry 1 -> 0011, carry 1.
    assert_eq!(exec(&[0xfa, 0xd9, 0xf5], 3).acc, 3);
    assert!(exec(&[0xfa, 0xd9, 0xf5], 3).cy);
    // RAR: 1001 with carry 0 -> 0100, carry 1.
    let c = exec(&[0xd9, 0xf6], 2);
    assert_eq!((c.acc, c.cy), (4, true));
    // TCC.
    let c = exec(&[0xfa, 0xd7, 0xf7], 3);
    assert_eq!((c.acc, c.cy), (1, false));
    // DAC of 0 borrows: 15, carry clear; of 5, 4 and carry set.
    let c = exec(&[0xd0, 0xf8], 2);
    assert_eq!((c.acc, c.cy), (15, false));
    let c = exec(&[0xd5, 0xf8], 2);
    assert_eq!((c.acc, c.cy), (4, true));
    // TCS: 9 with no carry, 10 with one, and the carry cleared.
    assert_eq!(exec(&[0xf9], 1).acc, 9);
    let c = exec(&[0xfa, 0xf9], 2);
    assert_eq!((c.acc, c.cy), (10, false));
    // DAA: 12 -> 2 and a carry; 7 stays 7; 3 with the carry -> 9 and the
    // carry left set.
    let c = exec(&[0xdc, 0xfb], 2);
    assert_eq!((c.acc, c.cy), (2, true));
    let c = exec(&[0xd7, 0xfb], 2);
    assert_eq!((c.acc, c.cy), (7, false));
    let c = exec(&[0xfa, 0xd3, 0xfb], 3);
    assert_eq!((c.acc, c.cy), (9, true));
    // KBP.
    for (from, to) in [(0, 0), (1, 1), (2, 2), (4, 3), (8, 4), (3, 15), (12, 15)] {
        assert_eq!(exec(&[0xd0 | from, 0xfc], 2).acc, to, "KBP of {from}");
    }
    // CMA, CMC, IAC (with its carry out), CLB.
    assert_eq!(exec(&[0xd5, 0xf4], 2).acc, 10);
    assert!(exec(&[0xf3], 1).cy);
    let c = exec(&[0xdf, 0xf2], 2);
    assert_eq!((c.acc, c.cy), (0, true));
    let c = exec(&[0xfa, 0xd5, 0xf0], 3);
    assert_eq!((c.acc, c.cy), (0, false));
}

#[test]
fn dcl_picks_the_cm_ram_lines_by_the_table() {
    let lines = |bank: u8| exec(&[0xd0 | bank, 0xfd], 2).cm_ram();
    assert_eq!(Core::new().cm_ram(), 0b0001);
    assert_eq!(lines(0), 0b0001);
    assert_eq!(lines(1), 0b0010);
    assert_eq!(lines(2), 0b0100);
    assert_eq!(lines(4), 0b1000);
    assert_eq!(lines(3), 0b0110);
    assert_eq!(lines(7), 0b1110);
    // Only the low three bits count.
    assert_eq!(lines(8), 0b0001);
}

#[test]
fn jcn_tests_the_conditions_and_can_invert_them() {
    // JCN 4 (accumulator zero) to 0x10: taken with the accumulator 0.
    assert_eq!(exec(&[0x14, 0x10], 1).pc(), 0x10);
    // Not taken with it 1: LDM 1; JCN 4.
    assert_eq!(exec(&[0xd1, 0x14, 0x10], 2).pc(), 3);
    // JCN C (inverted, accumulator zero) is taken with it 1.
    assert_eq!(exec(&[0xd1, 0x1c, 0x10], 2).pc(), 0x10);
    // JCN 2: the carry.
    assert_eq!(exec(&[0xfa, 0x12, 0x10], 2).pc(), 0x10);
    // JCN 1: TEST at 0, as `exec` gives it.
    assert_eq!(exec(&[0x11, 0x10], 1).pc(), 0x10);
    let mut core = Core::new();
    core.set_pc(2);
    core.two_word(0x11, 0x10, true);
    assert_eq!(core.pc(), 2);
}

#[test]
fn a_jump_in_the_last_two_bytes_of_a_page_lands_in_the_next() {
    let mut core = Core::new();
    // JCN at 0x0fe: its second word is at 0x0ff, and the next instruction
    // is on page 1.
    core.set_pc(0x100);
    core.two_word(0x14, 0x20, false);
    assert_eq!(core.pc(), 0x120);
    // ISZ likewise.
    core.set_pc(0x200);
    core.two_word(0x70, 0x34, false);
    assert_eq!(core.pc(), 0x234);
}

#[test]
fn jms_and_bbl_nest_three_deep() {
    // JMS 0x010, 0x020, 0x030, each a JMS to the next, the last a BBL 5.
    let mut program = vec![0u8; 0x40];
    program[0x00..0x02].copy_from_slice(&[0x50, 0x10]);
    program[0x02] = 0xb1; // XCH R1: what came back.
    program[0x10..0x13].copy_from_slice(&[0x50, 0x20, 0xc1]);
    program[0x20..0x23].copy_from_slice(&[0x50, 0x30, 0xc2]);
    program[0x30] = 0xc5;
    let core = exec(&program, 7);
    assert_eq!(core.pc(), 3);
    assert_eq!(core.r[1], 1);
}

#[test]
fn isz_counts_up_to_zero_then_falls_through() {
    // FIM P0, 0xd0 (R0 = 13); ISZ R0 back to itself: three times round.
    let core = exec(&[0x20, 0xd0, 0x70, 0x02], 4);
    assert_eq!((core.r[0], core.pc()), (0, 4));
}

#[test]
fn jin_and_fim_work_on_register_pairs() {
    // FIM P2, 0x2a; JIN P2.
    let core = exec(&[0x24, 0x2a, 0x35], 2);
    assert_eq!((core.r[4], core.r[5], core.pc()), (2, 10, 0x2a));
}

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const SYNC: usize = 3;
const RESET: usize = 4;

/// A small MCS-4 system: a 4004, a 4001 (chip 0, `program`, io3 and io2
/// inputs) and a 4002-1 with `p0` at 0 on CM-RAM0. φ1 is one clock, φ2
/// left unconnected; the 4001's input lines are left open.
fn system(program: &[u8]) -> Simulator {
    use crate::{Clock, Split};
    let mut c = Circuit::new("mcs4");
    let net = |c: &mut Circuit, name: &str, w| c.add_net(name, w).unwrap();
    let (d, phi1, sync, rom_cm) =
        (net(&mut c, "d", 4), net(&mut c, "phi1", 1), net(&mut c, "sync", 1), net(&mut c, "cm_rom", 1));
    let cm_ram = net(&mut c, "cm_ram", 4);
    let ram_cm = net(&mut c, "ram_cm", 1);
    let (io, o) = (net(&mut c, "io", 4), net(&mut c, "o", 4));
    c.add_part("clock", Box::new(Clock::with_period(1350 * NS)), &[("out", phi1)]).unwrap();
    c.add_part(
        "cpu",
        Box::new(I4004::new()),
        &[("d", d), ("phi1", phi1), ("sync", sync), ("cm_rom", rom_cm), ("cm_ram", cm_ram)],
    )
    .unwrap();
    let image: Vec<u64> = program.iter().map(|&b| b as u64).collect();
    c.add_part(
        "rom",
        Box::new(I4001::new(0, 0b1100, &image).unwrap()),
        &[("d", d), ("phi1", phi1), ("sync", sync), ("cm", rom_cm), ("io", io)],
    )
    .unwrap();
    c.add_part("split", Box::new(Split::new(vec![1, 3]).unwrap()), &[("in", cm_ram), ("out0", ram_cm)])
        .unwrap();
    c.add_part(
        "ram",
        Box::new(I4002::new(1).unwrap()),
        &[("d", d), ("phi1", phi1), ("sync", sync), ("cm", ram_cm), ("o", o)],
    )
    .unwrap();
    Simulator::new(c)
}

fn cpu(sim: &Simulator) -> &I4004 {
    let id = sim.part("cpu").unwrap();
    sim.component(id).unwrap().downcast_ref::<I4004>().unwrap()
}

/// Runs `sim` until the processor's program counter is `at`.
fn run_to(sim: &mut Simulator, at: u16) {
    while cpu(sim).core().pc() != at {
        sim.run_for(1350 * NS, &mut NullObserver).unwrap();
        assert!(sim.now() < 2_000_000 * NS, "the program never got to {at:#x}");
    }
}

#[test]
fn a_program_runs_on_the_bus_with_a_rom_and_a_ram() {
    #[rustfmt::skip]
    let program = [
        0x20, 0x00, // FIM P0, 0: chip 0, register 0, character 0
        0x21,       // SRC P0
        0xd5, 0xe0, // LDM 5; WRM
        0xd9, 0xe1, // LDM 9; WMP
        0xd3, 0xe6, // LDM 3; WR2
        0xda, 0xe2, // LDM 10; WRR: the ROM's port
        0x50, 0x60, // JMS 0x060
        0xb2,       // XCH R2: 7, from the BBL
        0xe9, 0xb3, // RDM; XCH R3
        0xf1, 0xd5, 0xeb, 0xb4, // CLC; LDM 5; ADM; XCH R4
        0xee, 0xb5, // RD2; XCH R5
        0xea, 0xb6, // RDR; XCH R6
        0x20, 0x07, 0x21,       // FIM P0, 7; SRC P0: character 7
        0xd6, 0xe0,             // LDM 6; WRM
        0x20, 0x40, 0x32,       // FIM P0, 0x40; FIN P1: R2R3 from 0x040
        0x40, 0x20, // JUN 0x020: stop
    ];
    let mut image = vec![0u8; 256];
    image[..program.len()].copy_from_slice(&program);
    // 0x060: FIM P3, 0xd0; ISZ R6 round three times; BBL 7.
    image[0x60..0x65].copy_from_slice(&[0x26, 0xd0, 0x76, 0x62, 0xc7]);
    image[0x40] = 0x9c;
    let mut sim = system(&image);
    run_to(&mut sim, program.len() as u16 - 2);
    // One more instruction cycle, so the last ones are done.
    sim.run_for(8 * 1350 * NS, &mut NullObserver).unwrap();
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());

    let core = cpu(&sim).core().clone();
    // The FIN loaded R2R3 last.
    assert_eq!((core.r[2], core.r[3]), (9, 12));
    assert_eq!(core.r[4], 10, "ADM: 5 from the RAM + 5");
    assert_eq!(core.r[5], 3, "RD2");
    // RDR: the open inputs read 1, the outputs their latch (10 = 1010).
    assert_eq!(core.r[6], 0b1110, "RDR");

    let rom = sim.component(sim.part("rom").unwrap()).unwrap().downcast_ref::<I4001>().unwrap();
    assert_eq!(rom.port(), 10);
    let ram = sim.component(sim.part("ram").unwrap()).unwrap().downcast_ref::<I4002>().unwrap();
    assert_eq!(ram.main(0, 0), 5);
    assert_eq!(ram.main(0, 7), 6);
    assert_eq!(ram.status(0, 2), 3);
    assert_eq!(ram.port(), 9);
    assert_eq!(sim.value(sim.net("o").unwrap()).to_u64(), Some(9));
    // The ROM drives only its output lines.
    let io = sim.value(sim.net("io").unwrap());
    assert_eq!(io.to_string(), "0bZZ10");
}

#[test]
fn the_4003_shifts_in_on_the_clock_and_enables_its_outputs() {
    use crate::bench::Bench;
    let mut b = Bench::new(I4003::new(), &[]);
    b.set(&[("e", "1")]);
    for bit in ["1", "0", "1", "1"] {
        b.set(&[("data_in", bit), ("cp", "0")]).run(100 * NS);
        b.set(&[("cp", "1")]).run(1000 * NS);
    }
    assert_eq!(b.get("q"), "0000001011");
    assert_eq!(b.get("serial_out"), "0");
    for _ in 0..6 {
        b.set(&[("data_in", "0"), ("cp", "0")]).run(100 * NS);
        b.set(&[("cp", "1")]).run(1000 * NS);
    }
    assert_eq!(b.get("q"), "1011000000");
    assert_eq!(b.get("serial_out"), "1");
    b.set(&[("e", "0")]).run(1000 * NS);
    assert_eq!(b.get("q"), "0000000000");
    assert_eq!(b.get("serial_out"), "1");
}

/// A random-number source for the two-state checks.
fn random() -> impl FnMut() -> u64 {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

/// Sets the clock phases for step `step`: φ1 alone, φ2 open, or the two
/// non-overlapping phases, four steps to a period.
fn phases(step: usize, two: bool, values: &mut [u64], floating: &mut [u64]) -> bool {
    if two {
        values[PHI1] = step.is_multiple_of(4) as u64;
        values[PHI2] = (step % 4 == 2) as u64;
        floating[PHI2] = 0;
        step.is_multiple_of(4)
    } else {
        values[PHI1] = (step & 1) as u64;
        floating[PHI2] = 1;
        step & 1 == 1
    }
}

#[test]
fn the_4004s_two_state_code_matches_the_simulation() {
    for two_phase in [false, true] {
        let mut random = random();
        let (mut four, mut two) = (I4004::new(), I4004::new());
        let mut driven = 0;
        let compared =
            crate::bench::check_two_state(&mut four, &mut two, 40_000, 0, |step, values, floating, out| {
                let start = phases(step, two_phase, values, floating);
                driven += (out[D].1 != 0) as u32;
                if !start {
                    return;
                }
                // Whatever a memory might put on the bus, now and then nothing.
                (values[D], floating[D]) = (random() & 0xf, if random().is_multiple_of(8) { 0xf } else { 0 });
                values[RESET] = random().is_multiple_of(3000) as u64;
                values[5] = random() & 1;
                floating[5] = random().is_multiple_of(5) as u64;
            });
        assert!(compared > 100_000, "{compared}");
        assert!(driven > 1000, "{driven}");
    }
}

#[test]
fn the_4001s_and_4002s_two_state_code_matches_the_simulation() {
    for (rom, two_phase) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut random = random();
        let image: Vec<u64> = (0..256).map(|i| (i * 37 + 11) & 0xff).collect();
        let (mut four, mut two): (Box<dyn dls_core::Component>, Box<dyn dls_core::Component>) = if rom {
            (
                Box::new(I4001::new(3, 0b0101, &image).unwrap()),
                Box::new(I4001::new(3, 0b0101, &image).unwrap()),
            )
        } else {
            (Box::new(I4002::new(2).unwrap()), Box::new(I4002::new(2).unwrap()))
        };
        let mut period = 0;
        let mut driven = 0;
        let compared = crate::bench::check_two_state(
            four.as_mut(),
            two.as_mut(),
            40_000,
            0,
            |step, values, floating, out| {
                let start = phases(step, two_phase, values, floating);
                driven += (out[D].1 != 0) as u32;
                if !start {
                    return;
                }
                period = (period + 1) % 8;
                values[SYNC] = (period == 7) as u64;
                (values[D], floating[D]) = (random() & 0xf, 0);
                // Chip 3 or chip 2 most of the time, so it is picked.
                if period == 2 || period == 6 {
                    values[D] = if rom { 3 } else { 0b1000 | random() & 3 };
                    if random().is_multiple_of(4) {
                        values[D] = random() & 0xf;
                    }
                }
                if period == 4 && random().is_multiple_of(2) {
                    values[D] = [0x2, 0xa, 0x0, 0x1, 0x6, 0x9, 0x8, 0xb, 0xe][random() as usize % 9];
                }
                values[6] = random().is_multiple_of(2) as u64;
                values[RESET] = random().is_multiple_of(5000) as u64;
                // The 4001's CL, or the 4002's P0.
                values[5] = if rom { random().is_multiple_of(500) as u64 } else { random() % 50 / 49 };
                if rom {
                    (values[7], floating[7]) =
                        (random() & 0xf, if random().is_multiple_of(4) { random() & 0xf } else { 0 });
                }
            },
        );
        assert!(compared > 100_000, "{compared}");
        assert!(driven > 200, "rom {rom}: {driven}");
    }
}

#[test]
fn the_4003s_two_state_code_matches_the_simulation() {
    let mut random = random();
    let (mut four, mut two) = (I4003::new(), I4003::new());
    let compared =
        crate::bench::check_two_state(&mut four, &mut two, 20_000, 0, |step, values, floating, _| {
            values[0] = (step & 1) as u64;
            values[1] = random() & 1;
            values[2] = !random().is_multiple_of(10) as u64;
            floating[2] = random().is_multiple_of(7) as u64;
        });
    assert!(compared > 100_000, "{compared}");
}

#[test]
fn reset_clears_the_processor_and_it_starts_again_from_zero() {
    use crate::bench::Bench;
    let mut b = Bench::new(I4004::new(), &["phi2", "test"]);
    let period = |b: &mut Bench| {
        b.set(&[("phi1", "1")]).run(600 * NS);
        b.set(&[("phi1", "0")]).run(600 * NS);
    };
    b.set(&[("reset", "1"), ("phi1", "0")]).run(NS);
    for _ in 0..16 {
        period(&mut b);
    }
    // In reset the bus floats and SYNC still comes round every 8 periods.
    let mut syncs = 0;
    for _ in 0..16 {
        b.set(&[("phi1", "1")]).run(600 * NS);
        assert_eq!(b.get("d"), "zzzz");
        syncs += (b.get("sync") == "1") as u32;
        b.set(&[("phi1", "0")]).run(600 * NS);
    }
    assert_eq!(syncs, 2);
    b.set(&[("reset", "0")]);
    // From the next A1 the address goes out: 0, 0, 0, with CM-ROM in A3.
    let mut seen = Vec::new();
    for _ in 0..16 {
        b.set(&[("phi1", "1")]).run(600 * NS);
        seen.push((b.get("d"), b.get("cm_rom"), b.get("sync")));
        b.set(&[("phi1", "0")]).run(600 * NS);
    }
    let sync_at = seen.iter().position(|s| s.2 == "1").unwrap();
    let zero = |rom: &str| ("0000".to_string(), rom.to_string(), "0".to_string());
    assert_eq!(seen[sync_at + 1..sync_at + 4], [zero("0"), zero("0"), zero("1")]);
}
