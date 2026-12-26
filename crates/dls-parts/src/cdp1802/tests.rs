//! Tests for the CDP1802 core, written against the instruction set in the
//! RCA user manual rather than against this implementation's structure.

use super::Cdp1802;
use super::core::{Access, Bus, Core, State};

/// 64K of memory and eight I/O ports, keeping a log of what the core did.
struct Memory {
    bytes: Vec<u8>,
    ports: [u8; 8],
    trace: Vec<Access>,
}

impl Memory {
    fn with(program: &[u8]) -> Memory {
        let mut bytes = vec![0; 0x10000];
        bytes[..program.len()].copy_from_slice(program);
        Memory { bytes, ports: [0; 8], trace: Vec::new() }
    }
}

impl Bus for Memory {
    fn access(&mut self, access: Access) -> u8 {
        self.trace.push(access);
        match access {
            Access::Fetch(a) | Access::Read(a) => self.bytes[a as usize],
            Access::Write(a, b) => {
                self.bytes[a as usize] = b;
                b
            }
            Access::Address(_) => 0,
            Access::Out(a, n) => {
                let b = self.bytes[a as usize];
                self.ports[n as usize] = b;
                b
            }
            Access::In(a, n) => {
                let b = self.ports[n as usize];
                self.bytes[a as usize] = b;
                b
            }
        }
    }
}

/// A core past its reset cycle, with `program` sitting at address zero,
/// about to fetch the first opcode.
fn boot(program: &[u8]) -> (Core, Memory) {
    let mut core = Core::new();
    let mut mem = Memory::with(program);
    core.step(&mut mem);
    mem.trace.clear();
    (core, mem)
}

/// Runs whole instructions, however many cycles each takes.
fn run(core: &mut Core, mem: &mut Memory, instructions: usize) {
    for _ in 0..instructions {
        core.step(mem);
        while !core.between_instructions() {
            core.step(mem);
        }
    }
}

/// Runs `program` from a clean boot and gives back the finished core.
fn exec(program: &[u8], instructions: usize) -> (Core, Memory) {
    let (mut core, mut mem) = boot(program);
    run(&mut core, &mut mem, instructions);
    (core, mem)
}

#[test]
fn clear_leaves_the_registers_the_manual_says_it_does() {
    let core = Core::new();
    assert_eq!((core.p, core.x, core.q, core.ie, core.r[0]), (0, 0, false, true, 0));
    // The chip spends one cycle settling before its first fetch, and that
    // cycle touches no memory.
    let mut mem = Memory::with(&[]);
    let mut core = core;
    core.step(&mut mem);
    assert_eq!(mem.trace, vec![Access::Address(0)]);
    assert_eq!(core.state(), State::Fetch);
}

#[test]
fn every_instruction_takes_two_machine_cycles_but_the_c_group_takes_three() {
    for opcode in 0x01..=0xffu8 {
        let (mut core, mut mem) = boot(&[opcode, 0x00, 0x00]);
        let mut cycles = 0;
        loop {
            core.step(&mut mem);
            cycles += 1;
            if core.between_instructions() {
                break;
            }
            assert!(cycles < 8, "{opcode:02x} never finished");
        }
        let want = if opcode >> 4 == 0xc { 3 } else { 2 };
        assert_eq!(cycles, want, "{opcode:02x} took {cycles} cycles");
        // A machine cycle always drives the bus, exactly once.
        assert_eq!(mem.trace.len(), cycles, "{opcode:02x} accessed the bus {} times", mem.trace.len());
    }
}

#[test]
fn idl_holds_the_processor_until_something_wakes_it() {
    let (mut core, mut mem) = boot(&[0x00, 0x7b]);
    for _ in 0..20 {
        core.step(&mut mem);
    }
    assert!(core.idle);
    // An idled processor shows S1 on its state code, not S0.
    assert_eq!(core.state(), State::Execute);
    // R(P) stepped past the IDL opcode, so the program carries on after it.
    assert_eq!(core.r[0], 1);
    // Every cycle past the fetch shows M(R(0)), which the fetch left at 1.
    assert!(mem.trace[1..].iter().all(|&a| a == Access::Read(1)));

    // An interrupt wakes it; so would a DMA request.
    core.interrupt(&mut mem);
    assert!(!core.idle);
}

#[test]
fn a_fetch_reads_the_opcode_and_steps_the_program_counter() {
    let (core, mem) = exec(&[0xf8, 0x5a], 1); // LDI 5A
    assert_eq!(core.d, 0x5a);
    assert_eq!(core.r[0], 2);
    assert_eq!(mem.trace, vec![Access::Fetch(0), Access::Read(1)]);
    assert_eq!(core.i, 0xf);
    assert_eq!(core.n, 0x8);
}

#[test]
fn the_register_instructions_move_bytes_between_d_and_the_halves_of_r() {
    // LDI 12, PLO 5, LDI 34, PHI 5, GHI 5, GLO 5 is not reachable in one
    // pass, so check the halves separately.
    let (core, _) = exec(&[0xf8, 0x12, 0xa5, 0xf8, 0x34, 0xb5], 6);
    assert_eq!(core.r[5], 0x3412);

    let (core, _) = exec(&[0xf8, 0x12, 0xa5, 0xf8, 0x34, 0xb5, 0x95], 7); // GHI 5
    assert_eq!(core.d, 0x34);
    let (core, _) = exec(&[0xf8, 0x12, 0xa5, 0xf8, 0x34, 0xb5, 0x85], 7); // GLO 5
    assert_eq!(core.d, 0x12);
}

#[test]
fn inc_and_dec_wrap_through_the_whole_sixteen_bits() {
    let (core, _) = exec(&[0x15, 0x15, 0x25, 0x25, 0x25], 5);
    assert_eq!(core.r[5], 0xffff);
}

#[test]
fn the_loads_and_stores_use_the_register_the_opcode_names() {
    // R(5) = 0x0400; LDN 5 reads it, LDA 5 reads and steps, STR 5 writes.
    let mut mem = Memory::with(&[0xf8, 0x00, 0xa5, 0xf8, 0x04, 0xb5, 0x05, 0x45, 0xf8, 0x99, 0x55]);
    mem.bytes[0x0400] = 0x11;
    mem.bytes[0x0401] = 0x22;
    let mut core = Core::new();
    core.step(&mut mem);
    run(&mut core, &mut mem, 4); // LDI 00, PLO 5, LDI 04, PHI 5
    assert_eq!(core.r[5], 0x0400);

    run(&mut core, &mut mem, 1); // LDN 5
    assert_eq!((core.d, core.r[5]), (0x11, 0x0400));
    run(&mut core, &mut mem, 1); // LDA 5
    assert_eq!((core.d, core.r[5]), (0x11, 0x0401));
    run(&mut core, &mut mem, 2); // LDI 99, STR 5
    assert_eq!(mem.bytes[0x0401], 0x99);
}

#[test]
fn the_x_register_points_at_the_data_the_alu_works_on() {
    // SEX 3, with R(3) at 0x0100, then LDX, LDXA, STXD, IRX.
    let mut mem = Memory::with(&[0xf8, 0x00, 0xa3, 0xf8, 0x01, 0xb3, 0xe3, 0xf0, 0x72, 0x73, 0x60]);
    mem.bytes[0x0100] = 0x7e;
    mem.bytes[0x0101] = 0x7f;
    let (mut core, mut mem) = (Core::new(), mem);
    core.step(&mut mem);
    run(&mut core, &mut mem, 5); // set up R(3) and SEX 3
    assert_eq!(core.x, 3);

    run(&mut core, &mut mem, 1); // LDX
    assert_eq!((core.d, core.r[3]), (0x7e, 0x0100));
    run(&mut core, &mut mem, 1); // LDXA
    assert_eq!((core.d, core.r[3]), (0x7e, 0x0101));
    run(&mut core, &mut mem, 1); // STXD
    assert_eq!((mem.bytes[0x0101], core.r[3]), (0x7e, 0x0100));
    run(&mut core, &mut mem, 1); // IRX
    assert_eq!(core.r[3], 0x0101);
}

#[test]
fn add_and_subtract_report_the_carry_in_df_with_no_borrow_meaning_one() {
    // ADI without a carry out.
    let (core, _) = exec(&[0xf8, 0x20, 0xfc, 0x11], 2);
    assert_eq!((core.d, core.df), (0x31, false));
    // ADI that carries out.
    let (core, _) = exec(&[0xf8, 0xf0, 0xfc, 0x20], 2);
    assert_eq!((core.d, core.df), (0x10, true));
    // SMI: D - operand. 0x20 - 0x11 does not borrow, so DF is 1.
    let (core, _) = exec(&[0xf8, 0x20, 0xff, 0x11], 2);
    assert_eq!((core.d, core.df), (0x0f, true));
    // 0x11 - 0x20 borrows, so DF is 0.
    let (core, _) = exec(&[0xf8, 0x11, 0xff, 0x20], 2);
    assert_eq!((core.d, core.df), (0xf1, false));
    // SDI goes the other way: operand - D.
    let (core, _) = exec(&[0xf8, 0x11, 0xfd, 0x20], 2);
    assert_eq!((core.d, core.df), (0x0f, true));
}

#[test]
fn the_borrow_instructions_carry_df_into_the_next_byte() {
    // ADCI with DF set from an earlier carry: 0xff + 0x01 sets DF, then
    // ADCI 00 adds it back in.
    let (core, _) = exec(&[0xf8, 0xff, 0xfc, 0x01, 0xf8, 0x10, 0x7c, 0x00], 4);
    assert_eq!((core.d, core.df), (0x11, false));
    // SMBI with DF clear takes the borrow: 0x10 - 0x01 - 1.
    let (core, _) = exec(&[0xf8, 0x01, 0xff, 0x10, 0xf8, 0x10, 0x7f, 0x01], 4);
    assert_eq!(core.d, 0x0e);
}

#[test]
fn the_logic_instructions_work_a_byte_at_a_time() {
    let (core, _) = exec(&[0xf8, 0xf0, 0xf9, 0x0f], 2); // ORI
    assert_eq!(core.d, 0xff);
    let (core, _) = exec(&[0xf8, 0xf0, 0xfa, 0x3c], 2); // ANI
    assert_eq!(core.d, 0x30);
    let (core, _) = exec(&[0xf8, 0xf0, 0xfb, 0xff], 2); // XRI
    assert_eq!(core.d, 0x0f);
}

#[test]
fn the_plain_shifts_bring_in_a_zero_and_the_ring_shifts_bring_in_df() {
    // SHR drops bit 0 into DF and shifts a zero in.
    let (core, _) = exec(&[0xf8, 0x81, 0xf6], 2);
    assert_eq!((core.d, core.df), (0x40, true));
    // SHL pushes bit 7 out into DF.
    let (core, _) = exec(&[0xf8, 0x81, 0xfe], 2);
    assert_eq!((core.d, core.df), (0x02, true));
    // SHRC with DF set puts it in the top bit. ADI 00 after LDI FF leaves
    // DF clear, so set it with SHL of 0x80 first.
    let (core, _) = exec(&[0xf8, 0x80, 0xfe, 0xf8, 0x00, 0x76], 4);
    assert_eq!((core.d, core.df), (0x80, false));
    // SHLC with DF set puts it in the bottom bit.
    let (core, _) = exec(&[0xf8, 0x80, 0xfe, 0xf8, 0x00, 0x7e], 4);
    assert_eq!((core.d, core.df), (0x01, false));
}

#[test]
fn a_short_branch_changes_only_the_low_half_of_the_counter() {
    // BR at 0x00fe with 0x10 as its target: the branch stays on page 0.
    let mut program = vec![0; 0x100];
    program[0xfe] = 0x30;
    program[0xff] = 0x10;
    let (mut core, mut mem) = boot(&program);
    core.r[0] = 0x00fe;
    run(&mut core, &mut mem, 1);
    assert_eq!(core.r[0], 0x0010);

    // From the top of page 1 it lands on page 1, not page 0.
    let (mut core, mut mem) = boot(&program);
    mem.bytes[0x01fe] = 0x30;
    mem.bytes[0x01ff] = 0x10;
    core.r[0] = 0x01fe;
    run(&mut core, &mut mem, 1);
    assert_eq!(core.r[0], 0x0110);
}

#[test]
fn a_short_branch_not_taken_steps_past_its_target_byte() {
    // BZ with D non-zero: no branch, and the 0x10 is skipped.
    let (core, _) = exec(&[0xf8, 0x01, 0x32, 0x10], 2);
    assert_eq!(core.r[0], 4);
    // BZ with D zero: taken.
    let (core, _) = exec(&[0xf8, 0x00, 0x32, 0x10], 2);
    assert_eq!(core.r[0], 0x10);
    // SKP always steps past, whatever the flags.
    let (core, _) = exec(&[0x38, 0x10], 1);
    assert_eq!(core.r[0], 2);
    // NBR is the same opcode seen the other way, so it does the same.
    let (core, _) = exec(&[0x30, 0x10], 1);
    assert_eq!(core.r[0], 0x10);
}

#[test]
fn the_short_branches_test_the_flags_the_manual_gives_them() {
    // BQ and BNQ, with Q set by SEQ.
    let (core, _) = exec(&[0x7b, 0x31, 0x20], 2);
    assert_eq!(core.r[0], 0x20);
    let (core, _) = exec(&[0x7b, 0x39, 0x20], 2);
    assert_eq!(core.r[0], 3);
    // BDF and BNF, with DF set by SHL of 0x80.
    let (core, _) = exec(&[0xf8, 0x80, 0xfe, 0x33, 0x20], 3);
    assert_eq!(core.r[0], 0x20);
    let (core, _) = exec(&[0xf8, 0x80, 0xfe, 0x3b, 0x20], 3);
    assert_eq!(core.r[0], 5);
}

#[test]
fn b1_to_b4_follow_the_external_flag_inputs() {
    for flag in 0..4u8 {
        let branch = 0x34 + flag;
        let not_branch = 0x3c + flag;
        for high in [false, true] {
            let (mut core, mut mem) = boot(&[branch, 0x20]);
            core.ef_lines = if high { 1 << flag } else { 0 };
            run(&mut core, &mut mem, 1);
            assert_eq!(core.r[0], if high { 0x20 } else { 2 }, "B{} high={high}", flag + 1);

            let (mut core, mut mem) = boot(&[not_branch, 0x20]);
            core.ef_lines = if high { 1 << flag } else { 0 };
            run(&mut core, &mut mem, 1);
            assert_eq!(core.r[0], if high { 2 } else { 0x20 }, "BN{} high={high}", flag + 1);
        }
    }
}

#[test]
fn a_long_branch_sets_both_halves_of_the_counter() {
    let (core, mem) = exec(&[0xc0, 0x12, 0x34], 1); // LBR 1234
    assert_eq!(core.r[0], 0x1234);
    assert_eq!(mem.trace, vec![Access::Fetch(0), Access::Read(1), Access::Read(2)]);
    // Not taken, it steps past both bytes.
    let (core, _) = exec(&[0xf8, 0x01, 0xc2, 0x12, 0x34], 2); // LBZ with D non-zero
    assert_eq!(core.r[0], 5);
}

#[test]
fn the_c_group_branches_and_skips_as_the_opcode_table_says() {
    // Each case is (opcode, q, d, df, ie, whether it acts).
    let cases: &[(u8, bool, u8, bool, bool, bool)] = &[
        (0xc0, false, 1, false, false, true), // LBR, always
        (0xc1, true, 1, false, false, true),  // LBQ
        (0xc1, false, 1, false, false, false),
        (0xc2, false, 0, false, false, true), // LBZ
        (0xc2, false, 1, false, false, false),
        (0xc3, false, 1, true, false, true), // LBDF
        (0xc3, false, 1, false, false, false),
        (0xc4, true, 0, true, true, false),   // NOP, never
        (0xc5, false, 1, false, false, true), // LSNQ
        (0xc5, true, 1, false, false, false),
        (0xc6, false, 1, false, false, true), // LSNZ
        (0xc6, false, 0, false, false, false),
        (0xc7, false, 1, false, false, true), // LSNF
        (0xc7, false, 1, true, false, false),
        // C8 is in the long branch half of the group, where "acts" means
        // jumping; it never jumps, and so steps past both operand bytes.
        (0xc8, true, 0, true, true, false),
        (0xc9, false, 1, false, false, true), // LBNQ
        (0xc9, true, 1, false, false, false),
        (0xca, false, 1, false, false, true), // LBNZ
        (0xca, false, 0, false, false, false),
        (0xcb, false, 1, false, false, true), // LBNF
        (0xcb, false, 1, true, false, false),
        (0xcc, false, 1, false, true, true), // LSIE
        (0xcc, false, 1, false, false, false),
        (0xcd, true, 1, false, false, true), // LSQ
        (0xcd, false, 1, false, false, false),
        (0xce, false, 0, false, false, true), // LSZ
        (0xce, false, 1, false, false, false),
        (0xcf, false, 1, true, false, true), // LSDF
        (0xcf, false, 1, false, false, false),
    ];
    for &(opcode, q, d, df, ie, acts) in cases {
        let (mut core, mut mem) = boot(&[opcode, 0x12, 0x34]);
        (core.q, core.d, core.df, core.ie) = (q, d, df, ie);
        run(&mut core, &mut mem, 1);
        // A long branch that acts jumps; a skip that acts steps past two
        // bytes; neither acting leaves the counter past the operands.
        let want = match (opcode & 0x4 == 0, acts) {
            (true, true) => 0x1234,
            (true, false) => 3,
            (false, true) => 3,
            (false, false) => 1,
        };
        assert_eq!(core.r[0], want, "{opcode:02x} with q={q} d={d} df={df} ie={ie}");
    }
}

#[test]
fn sep_and_sex_hand_the_counter_and_the_pointer_to_another_register() {
    let (core, _) = exec(&[0xe7], 1); // SEX 7
    assert_eq!(core.x, 7);

    // SEP 3 with R(3) set to 0x0100 carries on from there.
    let (mut core, mut mem) = boot(&[0xf8, 0x00, 0xa3, 0xf8, 0x01, 0xb3, 0xd3]);
    mem.bytes[0x0100] = 0x7b; // SEQ
    run(&mut core, &mut mem, 5);
    assert_eq!((core.p, core.r[3]), (3, 0x0100));
    run(&mut core, &mut mem, 1);
    assert!(core.q);
    assert_eq!(core.r[3], 0x0101);
}

#[test]
fn seq_and_req_work_the_output_flip_flop() {
    let (core, _) = exec(&[0x7b], 1);
    assert!(core.q);
    let (core, _) = exec(&[0x7b, 0x7a], 2);
    assert!(!core.q);
}

#[test]
fn out_sends_the_byte_at_the_pointer_and_steps_it_on() {
    // SEX 3 with R(3) at 0x0100, then OUT 4.
    let mut mem = Memory::with(&[0xf8, 0x00, 0xa3, 0xf8, 0x01, 0xb3, 0xe3, 0x64]);
    mem.bytes[0x0100] = 0xab;
    let mut core = Core::new();
    core.step(&mut mem);
    run(&mut core, &mut mem, 6);
    assert_eq!(mem.ports[4], 0xab);
    assert_eq!(core.r[3], 0x0101);
    assert_eq!(mem.trace.last(), Some(&Access::Out(0x0100, 4)));
}

#[test]
fn inp_puts_the_byte_in_d_and_in_memory_and_leaves_the_pointer_alone() {
    let mut mem = Memory::with(&[0xf8, 0x00, 0xa3, 0xf8, 0x01, 0xb3, 0xe3, 0x6c]);
    mem.ports[4] = 0xcd;
    let mut core = Core::new();
    core.step(&mut mem);
    run(&mut core, &mut mem, 6);
    assert_eq!(core.d, 0xcd);
    assert_eq!(mem.bytes[0x0100], 0xcd);
    assert_eq!(core.r[3], 0x0100);
    assert_eq!(mem.trace.last(), Some(&Access::In(0x0100, 4)));
}

#[test]
fn mark_sav_and_ret_pass_x_and_p_through_t_and_the_stack() {
    // SEX 5, then MARK saves (X,P) at M(R(2)) and makes X follow P.
    let (mut core, mut mem) = boot(&[0xe5, 0x79]);
    core.r[2] = 0x0200;
    run(&mut core, &mut mem, 2);
    assert_eq!(core.t, 0x50);
    assert_eq!(mem.bytes[0x0200], 0x50);
    assert_eq!((core.x, core.p, core.r[2]), (0, 0, 0x01ff));

    // SAV writes T wherever R(X) points.
    let (mut core, mut mem) = boot(&[0xe5, 0x78]); // SEX 5, SAV
    core.t = 0x3c;
    core.r[5] = 0x0300;
    run(&mut core, &mut mem, 2);
    assert_eq!(mem.bytes[0x0300], 0x3c);

    // RET takes X and P back off the stack and turns interrupts on; DIS
    // does the same and turns them off.
    for (opcode, ie) in [(0x70u8, true), (0x71, false)] {
        let (mut core, mut mem) = boot(&[0xe5, opcode]); // SEX 5, then RET or DIS
        core.r[5] = 0x0400;
        mem.bytes[0x0400] = 0x23;
        core.ie = !ie;
        run(&mut core, &mut mem, 2);
        assert_eq!((core.x, core.p, core.ie), (2, 3, ie));
        // The old R(X) counted up before X changed.
        assert_eq!(core.r[5], 0x0401);
    }
}

#[test]
fn an_interrupt_parks_x_and_p_in_t_and_runs_from_r1_with_r2_as_the_pointer() {
    let (mut core, mut mem) = boot(&[]);
    (core.x, core.p) = (5, 3);
    core.r[3] = 0x1000;
    mem.trace.clear();
    core.interrupt(&mut mem);
    assert_eq!(core.t, 0x53);
    assert_eq!((core.p, core.x, core.ie), (1, 2, false));
    // The interrupt cycle touches no memory.
    assert_eq!(mem.trace, vec![Access::Address(0x1000)]);
}

#[test]
fn dma_moves_a_byte_through_r0_either_way() {
    let (mut core, mut mem) = boot(&[]);
    core.r[0] = 0x0500;
    mem.ports[0] = 0x5a;
    mem.trace.clear();
    assert_eq!(core.dma_in(&mut mem), 0x5a);
    assert_eq!(mem.bytes[0x0500], 0x5a);
    assert_eq!(core.r[0], 0x0501);
    assert_eq!(mem.trace, vec![Access::In(0x0500, 0)]);

    mem.bytes[0x0600] = 0xa5;
    core.r[0] = 0x0600;
    mem.trace.clear();
    assert_eq!(core.dma_out(&mut mem), 0xa5);
    assert_eq!(core.r[0], 0x0601);
    assert_eq!(mem.trace, vec![Access::Read(0x0600)]);
}

#[test]
fn the_memory_strobes_follow_the_kind_of_cycle() {
    assert!(Access::Fetch(0).reads_memory() && !Access::Fetch(0).writes_memory());
    assert!(Access::Read(0).reads_memory());
    assert!(Access::Out(0, 1).reads_memory());
    assert!(Access::Write(0, 0).writes_memory() && !Access::Write(0, 0).reads_memory());
    // INP latches the device's byte into memory, so MWR goes low.
    assert!(Access::In(0, 1).writes_memory() && !Access::In(0, 1).reads_memory());
    // A register cycle drives an address and nothing else.
    assert!(!Access::Address(0).reads_memory() && !Access::Address(0).writes_memory());
    assert_eq!(Access::Out(0x1234, 3).addr(), 0x1234);
    assert_eq!(Access::In(0, 5).n_lines(), 5);
    assert_eq!(Access::Read(0).n_lines(), 0);
}

#[test]
fn the_state_code_says_fetch_on_the_fetch_cycle_and_execute_on_the_rest() {
    let (mut core, mut mem) = boot(&[0xc0, 0x12, 0x34]);
    assert_eq!(core.state(), State::Fetch);
    core.step(&mut mem);
    assert_eq!(core.state(), State::Execute);
    core.step(&mut mem);
    assert_eq!(core.state(), State::Execute);
    core.step(&mut mem);
    assert_eq!(core.state(), State::Fetch);
}

#[test]
fn a_reset_clears_the_control_registers_and_leaves_the_scratchpad() {
    let (mut core, mut mem) = boot(&[0x7b, 0xe5]);
    run(&mut core, &mut mem, 2);
    core.r[7] = 0xbeef;
    core.d = 0x42;
    core.reset();
    assert_eq!((core.p, core.x, core.q, core.ie, core.r[0]), (0, 0, false, true, 0));
    assert_eq!((core.r[7], core.d), (0xbeef, 0x42));
}

#[test]
fn a_real_program_copies_a_block_and_stops() {
    // Four bytes from 0x0040 to 0x0050, counting down in R(6) and testing
    // the count with GLO and BNZ, then SEQ and IDL.
    #[rustfmt::skip]
    let program = [
        0xf8, 0x00,       // LDI 00
        0xb4,             // PHI 4
        0xb5,             // PHI 5
        0xf8, 0x40,       // LDI 40
        0xa4,             // PLO 4       R(4) = 0x0040, the source
        0xf8, 0x50,       // LDI 50
        0xa5,             // PLO 5       R(5) = 0x0050, the destination
        0xf8, 0x04,       // LDI 04
        0xa6,             // PLO 6       R(6).0 = 4, the count
        0x44,             // LDA 4       D = M(R(4)), R(4) counts up
        0x55,             // STR 5       M(R(5)) = D
        0x15,             // INC 5
        0x26,             // DEC 6
        0x86,             // GLO 6
        0x3a, 0x0d,       // BNZ back to the LDA
        0x7b,             // SEQ
        0x00,             // IDL
    ];
    let mut mem = Memory::with(&program);
    mem.bytes[0x0040..0x0044].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    let mut core = Core::new();

    let mut cycles = 0;
    while !core.idle {
        core.step(&mut mem);
        cycles += 1;
        assert!(cycles < 500, "the program never reached IDL");
    }

    assert_eq!(&mem.bytes[0x0050..0x0054], &[0xde, 0xad, 0xbe, 0xef]);
    assert!(core.q);
    assert_eq!((core.r[4], core.r[5], core.r[6] & 0xff), (0x0044, 0x0054, 0));
    // One reset cycle, then two cycles for each of 34 instructions: nine
    // to set up, six for each of the four passes, SEQ and IDL.
    assert_eq!(cycles, 1 + 2 * (9 + 6 * 4 + 2));
}

/// The copy program of [`a_real_program_copies_a_block_and_stops`], which
/// ends by setting Q and idling.
#[rustfmt::skip]
const COPY_PROGRAM: [u8; 21] = [
    0xf8, 0x00, 0xb4, 0xb5, 0xf8, 0x40, 0xa4, 0xf8, 0x50, 0xa5,
    0xf8, 0x04, 0xa6, 0x44, 0x55, 0x15, 0x26, 0x86, 0x3a, 0x0d,
    0x7b,
];

/// The part in a circuit built the way a COSMAC board is: an eight-bit
/// register holds the high half of the address, captured as `TPA` falls,
/// and joins the low half on `ma` to address the RAM. The RAM's output is
/// enabled by `MRD` and it latches a write as `MWR` releases.
fn board(memory: &[u8]) -> dls_core::Simulator {
    use crate::{Clock, Input, Merge, Not, Ram, Register};
    use dls_core::{Circuit, US, Value};

    let mut c = Circuit::new("elf");
    let net = |c: &mut Circuit, name: &str, w| c.add_net(name, w).unwrap();
    let clk = net(&mut c, "clk", 1);
    let ma = net(&mut c, "ma", 8);
    let hi = net(&mut c, "hi", 8);
    let addr = net(&mut c, "addr", 16);
    let bus = net(&mut c, "bus", 8);
    let tpa = net(&mut c, "tpa", 1);
    let ntpa = net(&mut c, "ntpa", 1);
    let tpb = net(&mut c, "tpb", 1);
    let mrd = net(&mut c, "mrd_n", 1);
    let oe = net(&mut c, "oe", 1);
    let mwr = net(&mut c, "mwr_n", 1);
    let q = net(&mut c, "q", 1);
    let we = net(&mut c, "we", 1);

    let image: Vec<u64> = memory.iter().map(|&b| b as u64).collect();
    c.add_part("clock", Box::new(Clock::with_period(US)), &[("out", clk)]).unwrap();
    c.add_part(
        "cpu",
        Box::new(Cdp1802::new()),
        &[
            ("clk", clk),
            ("ma", ma),
            ("bus", bus),
            ("mrd_n", mrd),
            ("mwr_n", mwr),
            ("tpa", tpa),
            ("tpb", tpb),
            ("q", q),
        ],
    )
    .unwrap();
    // The latch takes the high half of the address as TPA falls.
    c.add_part("inv_tpa", Box::new(Not::new(1)), &[("in", tpa), ("out", ntpa)]).unwrap();
    c.add_part("latch", Box::new(Register::new(8, None)), &[("d", ma), ("clk", ntpa), ("q", hi)]).unwrap();
    c.add_part("join", Box::new(Merge::new(vec![8, 8]).unwrap()), &[("in0", ma), ("in1", hi), ("out", addr)])
        .unwrap();
    c.add_part("inv_mrd", Box::new(Not::new(1)), &[("in", mrd), ("out", oe)]).unwrap();
    c.add_part("we", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", we)]).unwrap();
    c.add_part(
        "ram",
        Box::new(Ram::new(16, 8, &image).unwrap()),
        // MWR's rising edge writes, with the byte still on the bus, as a
        // static RAM wired to MWR does.
        &[("addr", addr), ("d", bus), ("we", we), ("clk", mwr), ("oe", oe), ("q", bus)],
    )
    .unwrap();
    dls_core::Simulator::new(c)
}

#[test]
fn the_part_puts_the_cores_cycles_on_a_multiplexed_bus() {
    use dls_core::{NullObserver, US};

    let mut image = vec![0u8; 0x10000];
    image[..COPY_PROGRAM.len()].copy_from_slice(&COPY_PROGRAM);
    image[0x0040..0x0044].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);

    // What the core on its own does, up to the point it idles.
    let mut mem = Memory::with(&image);
    let mut core = Core::new();
    while !core.idle {
        core.step(&mut mem);
    }
    let cycles = mem.trace.len();

    // The same circuit, sampled while TPB is high: by then the latched
    // high half and the low half on `ma` make the whole address, and the
    // strobes have settled.
    let mut sim = board(&image);
    let nets: Vec<_> =
        ["addr", "mrd_n", "mwr_n", "bus", "tpb", "q"].iter().map(|n| sim.net(n).unwrap()).collect();
    let (addr, mrd, mwr, bus, tpb, q) = (nets[0], nets[1], nets[2], nets[3], nets[4], nets[5]);

    let mut seen = Vec::new();
    let mut high = false;
    while seen.len() < cycles {
        sim.run_for(US / 4, &mut NullObserver).unwrap();
        let pulse = sim.value(tpb).to_u64() == Some(1);
        if pulse && !high {
            seen.push((
                sim.value(addr).to_u64().unwrap() as u16,
                sim.value(mrd).to_u64() == Some(0),
                sim.value(mwr).to_u64() == Some(0),
                sim.value(bus).to_u64().map(|v| v as u8),
            ));
        }
        high = pulse;
        assert!(sim.now() < US * 4000, "the program never got far enough");
    }

    let expected: Vec<_> = mem.trace[..cycles]
        .iter()
        .map(|&a| {
            let byte = match a {
                Access::Write(_, b) => Some(b),
                _ => None,
            };
            (a.addr(), a.reads_memory(), a.writes_memory(), byte)
        })
        .collect();
    // The written bytes are checked; a read's bus value is the memory's
    // and is left out of the comparison.
    let seen_trimmed: Vec<_> = seen
        .iter()
        .zip(&expected)
        .map(|(s, e)| (s.0, s.1, s.2, if e.3.is_some() { s.3 } else { None }))
        .collect();
    assert_eq!(seen_trimmed, expected);

    // And the program really did run: Q went high at the end, and the
    // block is in the RAM where the program put it.
    assert_eq!(sim.value(q).to_u64(), Some(1));
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
    let ram = sim.part("ram").unwrap();
    let words = sim.component(ram).unwrap().downcast_ref::<crate::Ram>().unwrap().words();
    assert_eq!(&words[0x0050..0x0054], &[0xde, 0xad, 0xbe, 0xef]);
}

/// A little board driven through the two-state code: the processor, a
/// latch for the high half of the address, and memory. It is the quickest
/// way to put the control pins where a test wants them.
struct Panel {
    part: Cdp1802,
    values: Vec<u64>,
    floating: Vec<u64>,
    out: Vec<(u64, u64)>,
    bytes: Vec<u8>,
    /// The latched high half of the address.
    hi: u8,
    /// A byte an outside device holds on the bus, as a front panel's
    /// switches do during a DMA-in cycle.
    device_byte: Option<u8>,
    clk: u64,
    started: bool,
    /// The machine cycles that have ended, by their state code.
    states: Vec<u8>,
}

impl Panel {
    fn new(program: &[u8]) -> Panel {
        let part = Cdp1802::new();
        let n = dls_core::Component::pins(&part).len();
        let mut bytes = vec![0; 0x10000];
        bytes[..program.len()].copy_from_slice(program);
        // Every active-low control pin starts unconnected, which the part
        // reads as high, so nothing is asserted.
        let mut floating = vec![0; n];
        floating[super::EF] = 0xf;
        for pin in [super::INT, super::DMA_IN, super::DMA_OUT, super::CLEAR, super::WAIT] {
            floating[pin] = 1;
        }
        Panel {
            part,
            values: vec![0; n],
            floating,
            out: vec![(0, 0); n],
            bytes,
            hi: 0,
            device_byte: None,
            clk: 0,
            started: false,
            states: Vec::new(),
        }
    }

    /// Holds an active-low input low, or lets it float high again.
    fn assert_low(&mut self, pin: usize, held: bool) {
        self.floating[pin] = !held as u64;
        self.values[pin] = 0;
    }

    /// What the part drives on `pin`, or `None` before it has driven
    /// anything there.
    fn out(&self, pin: usize) -> u64 {
        self.out[pin].0
    }

    /// A one-bit output the part is driving low. Before the part has run,
    /// nothing is enabled and no strobe counts as asserted.
    fn driving_low(&self, pin: usize) -> bool {
        let (bits, enabled) = self.out[pin];
        enabled & 1 == 1 && bits & 1 == 0
    }

    fn addr(&self) -> u16 {
        (self.hi as u16) << 8 | self.out(super::MA) as u16
    }

    /// One whole clock pulse: low, then high.
    fn pulse(&mut self) {
        for _ in 0..2 {
            self.clk ^= 1;
            self.values[super::CLK] = self.clk;
            let reading = self.driving_low(super::MRD);
            let addr = self.addr();
            // Memory drives the bus while MRD is low; otherwise whatever
            // device is holding a byte on it does, and otherwise nobody.
            let offered = match (reading, self.device_byte) {
                (true, _) => Some(self.bytes[addr as usize]),
                (false, byte) => byte,
            };
            match offered.filter(|_| self.clk == 1) {
                Some(byte) => {
                    self.values[super::BUS] = byte as u64;
                    self.floating[super::BUS] = 0;
                }
                None => {
                    self.values[super::BUS] = 0;
                    self.floating[super::BUS] = 0xff;
                }
            }
            let was_write = self.driving_low(super::MWR);
            let (was_tpa, was_tpb) = (self.out(super::TPA), self.out(super::TPB));
            use dls_core::Component;
            let mut io = dls_core::BitIo::new(0, false, &self.values, &self.floating, &mut self.out);
            if std::mem::replace(&mut self.started, true) {
                self.part.eval_bits(&mut io);
            } else {
                self.part.init_bits(&mut io);
            }
            // Memory takes the byte as MWR releases, and the latch takes
            // the high half of the address as TPA falls.
            if was_write && self.out(super::MWR) == 1 {
                // The processor drives the bus for its own writes; on an
                // INP or a DMA-in the device does.
                let byte = match self.out[super::BUS].1 & 0xff {
                    0 => offered.unwrap_or(0),
                    _ => self.out(super::BUS) as u8,
                };
                self.bytes[addr as usize] = byte;
            }
            if was_tpa == 1 && self.out(super::TPA) == 0 {
                self.hi = self.out(super::MA) as u8;
            }
            if was_tpb == 1 && self.out(super::TPB) == 0 {
                self.states.push(self.out(super::SC) as u8);
            }
        }
    }

    fn pulses(&mut self, n: usize) {
        for _ in 0..n {
            self.pulse();
        }
    }
}

#[test]
fn clear_holds_the_processor_and_it_starts_over_when_released() {
    // SEQ, then IDL: Q goes high once the program runs.
    let mut panel = Panel::new(&[0x7b, 0x00]);
    panel.assert_low(super::CLEAR, true);
    panel.pulses(40);
    assert_eq!(panel.out(super::QOUT), 0);
    assert_eq!(panel.part.core().r[0], 0);
    // Reset drives neither strobe.
    assert_eq!((panel.out(super::MRD), panel.out(super::MWR)), (1, 1));

    panel.assert_low(super::CLEAR, false);
    panel.pulses(40);
    assert_eq!(panel.out(super::QOUT), 1);

    // Pulling CLEAR again puts it all back.
    panel.assert_low(super::CLEAR, true);
    panel.pulses(16);
    assert_eq!(panel.out(super::QOUT), 0);
    assert_eq!((panel.part.core().p, panel.part.core().x, panel.part.core().r[0]), (0, 0, 0));
}

#[test]
fn wait_freezes_the_processor_where_it_stands() {
    let mut panel = Panel::new(&[0x7b]);
    panel.pulses(5);
    let frozen = (panel.out(super::MA), panel.out(super::SC), panel.part.core().r[0]);

    panel.assert_low(super::WAIT, true);
    panel.pulses(200);
    assert_eq!((panel.out(super::MA), panel.out(super::SC), panel.part.core().r[0]), frozen);
    assert_eq!(panel.out(super::QOUT), 0);

    panel.assert_low(super::WAIT, false);
    panel.pulses(40);
    assert_eq!(panel.out(super::QOUT), 1);
}

#[test]
fn load_mode_puts_bytes_into_memory_a_dma_cycle_at_a_time() {
    // CLEAR and WAIT both low is Load: the processor runs nothing, but
    // DMA-in cycles still store through R(0), which is how a front panel
    // keys a program in.
    let mut panel = Panel::new(&[]);
    panel.assert_low(super::CLEAR, true);
    panel.assert_low(super::WAIT, true);
    panel.pulses(8);

    // SEQ, then a tight loop: three bytes keyed in a cycle at a time.
    for byte in [0x7bu8, 0x30, 0x01] {
        panel.device_byte = Some(byte);
        panel.assert_low(super::DMA_IN, true);
        // The request is seen at the end of the cycle it arrives in, and
        // the DMA cycle itself runs next, with the byte still on the bus.
        panel.pulses(8);
        panel.assert_low(super::DMA_IN, false);
        panel.pulses(8);
        panel.device_byte = None;
    }
    assert_eq!(&panel.bytes[..3], &[0x7b, 0x30, 0x01]);
    assert_eq!(panel.part.core().r[0], 3);
    // Every cycle was a DMA cycle: nothing was ever fetched.
    assert!(panel.states.contains(&2));
    assert!(!panel.states.contains(&0), "nothing should have been fetched in load mode");

    // Run what was keyed in: Load to Reset, which puts R(0) back to the
    // start, and then to Run.
    panel.assert_low(super::WAIT, false);
    panel.pulses(2);
    assert_eq!(panel.part.core().r[0], 0);
    panel.assert_low(super::CLEAR, false);
    panel.pulses(40);
    assert_eq!(panel.out(super::QOUT), 1);
}

#[test]
fn an_interrupt_is_taken_between_instructions_and_shows_s3() {
    // A loop at 0x0000, with the handler's SEQ reached through R(1).
    let mut panel = Panel::new(&[0x30, 0x00]);
    panel.bytes[0x0001] = 0x00; // BR 00, a tight loop
    panel.pulses(8 * 6);
    assert!(!panel.states.contains(&3));

    panel.assert_low(super::INT, true);
    panel.pulses(8 * 4);
    panel.assert_low(super::INT, false);
    panel.pulses(8 * 2);

    assert!(panel.states.contains(&3), "the interrupt cycle never ran");
    let core = panel.part.core();
    assert_eq!((core.p, core.x, core.ie), (1, 2, false));
    assert_eq!(core.t, 0x00);
}

#[test]
fn a_dma_request_comes_before_an_interrupt() {
    let mut panel = Panel::new(&[0x30, 0x00]);
    panel.pulses(8 * 3);
    panel.assert_low(super::INT, true);
    panel.assert_low(super::DMA_OUT, true);
    panel.pulses(8 * 3);
    // The first cycle after both were asserted is the DMA one.
    let first = panel.states.iter().position(|&s| s == 2 || s == 3);
    assert_eq!(first.map(|i| panel.states[i]), Some(2));
}

/// The two-state code drives the pins the four-state code does, for
/// random bytes on the bus and random resets, waits, interrupts, DMA
/// requests and flag inputs; once with every input driven, once with the
/// control pins left unconnected.
#[test]
fn two_state_code_matches_the_simulation() {
    use dls_core::sim::host::PartHost;
    use dls_core::{BitIo, Component, Value};

    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for float in [false, true] {
        let (mut four, mut two) = (Cdp1802::new(), Cdp1802::new());
        let pins = four.pins();
        let mut host = PartHost::new(&pins);
        let n = pins.len();
        let (mut values, mut floating) = (vec![0u64; n], vec![0u64; n]);
        let mut out = vec![(0u64, 0u64); n];
        let mut driven: Vec<Option<Value>> = vec![None; n];
        let (mut cycles, mut writes) = (0u32, 0u32);
        for step in 0..60_000u64 {
            values[super::CLK] = (step / 2) & 1;
            values[super::BUS] = random() & 0xff;
            floating[super::BUS] = if random() % 16 == 0 { 0x0f } else { 0 };
            values[super::BUS] &= !floating[super::BUS];
            let level = |one_in: u64, r: u64| !r.is_multiple_of(one_in) as u64;
            values[super::EF] = random() & 0xf;
            values[super::CLEAR] = if step < 8 { 0 } else { level(4000, random()) };
            values[super::WAIT] = level(3000, random());
            values[super::INT] = level(200, random());
            values[super::DMA_IN] = level(500, random());
            values[super::DMA_OUT] = level(500, random());
            for (i, p) in pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
                if float && i >= super::INT {
                    (values[i], floating[i]) = (0, 1);
                }
                let mask = (1u64 << p.width) - 1;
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
                assert_eq!(mask & val, 0, "the processor drives no X");
                assert_eq!((bits & !mask, enabled), (val, all & !mask), "pin {} step {step}", pins[pin].name);
            }
            cycles += (step % 2 == 1 && out[super::TPB].0 & 1 == 1) as u32;
            writes += (step % 2 == 1 && out[super::MWR].0 & 1 == 0) as u32;
        }
        assert!(cycles > 1000 && writes > 100, "floating {float}: {cycles} cycles, {writes} writes");
    }
}

/// The COSMAC ELF example's tape program, which `switches` picks, with
/// `sound` on EF2: whether it is high in each machine cycle. Gives Q the
/// same way, until the program is done or shows EE for a bad tape.
fn elf_tape(memory: &mut Memory, switches: u8, sound: &[bool]) -> Vec<bool> {
    let mut core = Core::new();
    core.step(memory);
    memory.ports[4] = switches;
    let (mut recorded, mut began) = (Vec::new(), false);
    loop {
        core.ef_lines = (sound.get(recorded.len()) == Some(&true)) as u8 * 2;
        core.step(memory);
        recorded.push(core.q);
        began |= core.r[3] >= 0x100;
        if began && (core.r[3] < 0x100 || memory.ports[4] == 0xee) {
            return recorded;
        }
        memory.trace.clear();
        assert!(recorded.len() < 3_000_000, "still at {:04x}", core.r[3]);
    }
}

#[test]
fn the_cosmac_elf_keeps_its_picture_on_tape() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/cosmac_elf/");
    let image = std::fs::read(format!("{dir}memory.bin")).unwrap();
    let picture = 0x400..0x800;
    let tape = elf_tape(&mut Memory::with(&image), 1, &[]);

    let mut blank = image.clone();
    blank[picture.clone()].fill(0);
    let mut memory = Memory::with(&blank);
    elf_tape(&mut memory, 2, &tape);
    let changed: Vec<usize> = (0..image.len()).filter(|&i| memory.bytes[i] != image[i]).collect();
    assert!(
        changed.iter().all(|&i| i == 0xff),
        "the picture is back, and only the stack changed: {changed:x?}"
    );

    // A tape with a piece of the picture gone.
    let mut bad = tape.clone();
    bad[tape.len() / 2..][..2000].fill(false);
    bad.extend(&tape);
    let mut memory = Memory::with(&blank);
    elf_tape(&mut memory, 2, &bad);
    assert_eq!(memory.ports[4], 0xee);

    // The tape that comes with it, whose samples are 8 bits each from the
    // 44th byte on. A machine cycle is 8 clocks.
    let wav = std::fs::read(format!("{dir}picture.wav")).unwrap();
    let cycle = 8.0 / 1.76064e6;
    let sound: Vec<bool> = (0..)
        .map_while(|n| wav.get(44 + (n as f64 * cycle * 22050.0) as usize))
        .map(|&sample| sample >= 0x80)
        .collect();
    let mut memory = Memory::with(&image);
    elf_tape(&mut memory, 2, &sound);
    assert_ne!(memory.ports[4], 0xee, "its sum is right");
    assert!(memory.bytes[picture.clone()] != image[picture], "it has another picture");
}
