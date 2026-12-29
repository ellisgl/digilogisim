//! Tests for the CDP1861, written against the timing the RCA datasheet
//! gives: 262 lines of 14 machine cycles, the interrupt two lines before
//! the picture, the display flag four lines either end of it, and eight
//! DMA requests on each of the 128 picture lines.

use super::{
    CLEAR, CLK, COMP_SYNC, Cdp1861, DI, DISP_OFF, DISP_ON, DMAO, EFX, INT, RESET, SC, TPA, TPB, VIDEO,
};
use dls_core::Component;

/// What the chip showed during one machine cycle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Cycle {
    line: u32,
    cycle: u32,
    dmao: bool,
    int: bool,
    efx: bool,
    sync: bool,
}

/// Drives the chip with the clock and timing pulses a CDP1802 makes:
/// eight clock pulses to a machine cycle, `TPA` high through the first
/// and `TPB` high through the seventh.
struct Raster {
    part: Cdp1861,
    values: Vec<u64>,
    floating: Vec<u64>,
    out: Vec<(u64, u64)>,
    started: bool,
    /// The video pin, one sample a clock pulse.
    pixels: Vec<u8>,
}

impl Raster {
    fn new() -> Raster {
        let part = Cdp1861::new();
        let n = Component::pins(&part).len();
        let mut floating = vec![0; n];
        // Reset is unconnected, which reads high, so the chip is not held
        // in reset.
        floating[RESET] = 1;
        Raster {
            part,
            values: vec![0; n],
            floating,
            out: vec![(0, 0); n],
            started: false,
            pixels: Vec::new(),
        }
    }

    fn eval(&mut self) {
        let mut io = dls_core::BitIo::new(0, false, &self.values, &self.floating, &mut self.out);
        if std::mem::replace(&mut self.started, true) {
            self.part.eval_bits(&mut io);
        } else {
            self.part.init_bits(&mut io);
        }
    }

    /// A one-bit output, with an open-drain pin counted high when it is
    /// released.
    fn high(&self, pin: usize) -> bool {
        let (bits, enabled) = self.out[pin];
        enabled & 1 == 0 || bits & 1 == 1
    }

    /// Runs one machine cycle with the given state code, offering `byte`
    /// on the data bus, and reports what the chip showed.
    fn machine_cycle(&mut self, state: u64, byte: u8) -> Cycle {
        self.values[SC] = state;
        self.values[DI] = byte as u64;
        let mut seen = None;
        for pulse in 0..8 {
            self.values[TPA] = (pulse == 0) as u64;
            self.values[TPB] = (pulse == 6) as u64;
            for level in [1, 0] {
                self.values[CLK] = level;
                self.eval();
                if level == 0 {
                    self.pixels.push(self.high(VIDEO) as u8);
                }
            }
            if pulse == 3 {
                // Sampled in the middle of the cycle, clear of the edges.
                let (line, cycle) = self.part.position();
                seen = Some(Cycle {
                    line,
                    cycle,
                    dmao: !self.high(DMAO),
                    int: !self.high(INT),
                    efx: !self.high(EFX),
                    sync: !self.high(COMP_SYNC),
                });
            }
        }
        seen.expect("sampled")
    }

    /// Runs a machine cycle in which the processor is doing its own work.
    fn idle_cycle(&mut self) -> Cycle {
        self.machine_cycle(1, 0)
    }

    /// Runs whole lines, answering every DMA request with a DMA cycle
    /// carrying the next byte of `bytes`, and gives back every cycle.
    fn run(&mut self, lines: u32, bytes: &mut impl Iterator<Item = u8>) -> Vec<Cycle> {
        let mut all = Vec::new();
        let mut wanted = false;
        for _ in 0..lines * super::CYCLES_PER_LINE {
            let seen = match wanted {
                true => self.machine_cycle(2, bytes.next().unwrap_or(0)),
                false => self.idle_cycle(),
            };
            // The processor answers a request on the cycle after it sees
            // one, which is what the 1802 part does.
            wanted = seen.dmao;
            all.push(seen);
        }
        all
    }

    fn turn_display_on(&mut self) {
        self.values[DISP_ON] = 1;
        self.idle_cycle();
        self.values[DISP_ON] = 0;
    }
}

/// The chip, display on, run for whole fields from the start of one.
fn field(fields: u32, bytes: &mut impl Iterator<Item = u8>) -> Vec<Cycle> {
    let mut r = Raster::new();
    r.turn_display_on();
    // Run a field more than is wanted, then take the whole fields from
    // the first field start, since the chip powers up part way along one.
    let mut all = r.run((fields + 1) * super::LINES, bytes);
    let first = all.iter().position(|c| c.line == 0 && c.cycle == 0).expect("a field start");
    all.drain(..first);
    all.truncate((fields * super::LINES * super::CYCLES_PER_LINE) as usize);
    all
}

#[test]
fn a_field_is_262_lines_of_14_machine_cycles() {
    let seen = field(1, &mut std::iter::repeat(0));
    assert_eq!(seen.len() as u32, super::LINES * super::CYCLES_PER_LINE);
    // The counters run straight through without missing or repeating one.
    for (i, c) in seen.iter().enumerate() {
        let n = i as u32;
        assert_eq!((c.line, c.cycle), (n / super::CYCLES_PER_LINE, n % super::CYCLES_PER_LINE));
    }
}

#[test]
fn sync_marks_every_line_and_the_vertical_pulse_is_serrated_by_it() {
    let seen = field(1, &mut std::iter::repeat(0));
    for c in &seen {
        let in_vsync = c.line < super::VSYNC_LINES;
        let on_sync_cycle = c.cycle == 0;
        // Composite sync is the exclusive-or of the two counters, so the
        // vertical pulse is a long low broken once a line by the
        // horizontal one.
        assert_eq!(c.sync, in_vsync != on_sync_cycle, "line {} cycle {}", c.line, c.cycle);
    }
    // Six lines of it, and one short pulse on every other line.
    let vsync_lines: std::collections::BTreeSet<u32> =
        seen.iter().filter(|c| c.sync && c.cycle != 0).map(|c| c.line).collect();
    assert_eq!(vsync_lines.len(), super::VSYNC_LINES as usize);
}

#[test]
fn the_interrupt_comes_on_the_two_lines_before_the_picture() {
    let seen = field(1, &mut std::iter::repeat(0));
    let lines: std::collections::BTreeSet<u32> = seen.iter().filter(|c| c.int).map(|c| c.line).collect();
    assert_eq!(lines.into_iter().collect::<Vec<_>>(), vec![68, 69]);
    assert_eq!(super::DISPLAY_FIRST, 70);
}

#[test]
fn the_display_flag_marks_the_four_lines_at_each_end_of_the_picture() {
    let seen = field(1, &mut std::iter::repeat(0));
    let lines: Vec<u32> = {
        let set: std::collections::BTreeSet<u32> = seen.iter().filter(|c| c.efx).map(|c| c.line).collect();
        set.into_iter().collect()
    };
    // Four lines before the picture starts, and its own last four.
    assert_eq!(lines, vec![66, 67, 68, 69, 194, 195, 196, 197]);
    assert_eq!(super::DISPLAY_LAST, 197);
}

#[test]
fn eight_bytes_are_asked_for_on_each_of_the_128_picture_lines() {
    let seen = field(1, &mut std::iter::repeat(0));
    let mut per_line = std::collections::BTreeMap::new();
    for c in seen.iter().filter(|c| c.dmao) {
        *per_line.entry(c.line).or_insert(0u32) += 1;
    }
    assert_eq!(per_line.len(), 128, "the picture is 128 lines");
    assert!(per_line.keys().copied().eq(70..=197));
    assert!(per_line.values().all(|&n| n == 8), "eight requests a line");
    // Which is 1024 bytes: 64 by 128 pixels.
    assert_eq!(per_line.values().sum::<u32>(), 1024);
}

#[test]
fn the_requests_start_on_the_third_machine_cycle_of_a_picture_line() {
    let seen = field(1, &mut std::iter::repeat(0));
    let line: Vec<&Cycle> = seen.iter().filter(|c| c.line == 100).collect();
    // Asserting through cycles 1 to 8 makes the processor answer on
    // cycles 2 to 9, the third through the tenth of the line, leaving six
    // for the program.
    let asked: Vec<u32> = line.iter().filter(|c| c.dmao).map(|c| c.cycle).collect();
    assert_eq!(asked, (1..=8).collect::<Vec<_>>());
}

#[test]
fn twenty_nine_machine_cycles_run_between_the_interrupt_and_the_first_request() {
    let seen = field(1, &mut std::iter::repeat(0));
    let int = seen.iter().position(|c| c.int).expect("an interrupt");
    let dma = seen.iter().position(|c| c.dmao).expect("a request");
    assert_eq!(dma - int, 29);
}

#[test]
fn a_byte_goes_out_a_pixel_at_a_time_from_the_top_bit_down() {
    let mut r = Raster::new();
    r.turn_display_on();
    r.pixels.clear();
    // A DMA cycle carrying 0b1011_0010, then one more to shift it clear.
    r.machine_cycle(2, 0b1011_0010);
    r.machine_cycle(1, 0);
    // The byte is taken on TPB, which is the seventh clock pulse of the
    // cycle, and then one bit leaves on each falling clock.
    let out: Vec<u8> = r.pixels[6..14].to_vec();
    assert_eq!(out, vec![1, 0, 1, 1, 0, 0, 1, 0]);
    // A zero follows it out, so the line goes black on its own.
    assert!(r.pixels[14..].iter().all(|&p| p == 0));
}

#[test]
fn a_byte_is_only_taken_from_a_dma_cycle() {
    let mut r = Raster::new();
    r.turn_display_on();
    r.pixels.clear();
    // The same byte on the bus during an ordinary cycle is not the
    // chip's; only the processor's DMA state code makes it one.
    r.machine_cycle(1, 0xff);
    r.machine_cycle(0, 0xff);
    r.machine_cycle(3, 0xff);
    assert!(r.pixels.iter().all(|&p| p == 0), "{:?}", r.pixels);
    r.machine_cycle(2, 0xff);
    assert!(r.pixels[r.pixels.len() - 1] == 1);
}

#[test]
fn nothing_is_asked_of_the_processor_until_the_display_is_turned_on() {
    // Straight from power-up the flip-flop is clear.
    let mut r = Raster::new();
    let seen = r.run(super::LINES + 2, &mut std::iter::repeat(0xff));
    assert!(!seen.iter().any(|c| c.dmao), "no requests while the display is off");
    assert!(!seen.iter().any(|c| c.int), "no interrupt while the display is off");
    // But the counters keep running, so sync and the display flag come
    // out all the same.
    assert!(seen.iter().any(|c| c.sync));
    assert!(seen.iter().any(|c| c.efx));
    assert!(r.pixels.iter().all(|&p| p == 0), "the picture is black");

    // DISP ON sets it; DISP OFF clears it on its rising edge.
    r.turn_display_on();
    assert!(r.part.enabled());
    let seen = r.run(super::LINES, &mut std::iter::repeat(0xff));
    assert!(seen.iter().any(|c| c.dmao) && seen.iter().any(|c| c.int));

    r.values[DISP_OFF] = 1;
    r.idle_cycle();
    assert!(!r.part.enabled());
    let seen = r.run(super::LINES, &mut std::iter::repeat(0xff));
    assert!(!seen.iter().any(|c| c.dmao) && !seen.iter().any(|c| c.int));
}

#[test]
fn the_display_goes_off_each_time_it_is_turned_off() {
    let mut r = Raster::new();
    for time in 1..=3 {
        r.turn_display_on();
        assert!(r.part.enabled(), "on, time {time}");
        r.values[DISP_OFF] = 1;
        r.idle_cycle();
        r.values[DISP_OFF] = 0;
        r.idle_cycle();
        assert!(!r.part.enabled(), "off, time {time}");
    }
}

#[test]
fn reset_puts_the_control_outputs_high_and_starts_the_field_again() {
    let mut r = Raster::new();
    r.turn_display_on();
    r.run(90, &mut std::iter::repeat(0xff));
    assert_ne!(r.part.position().0, 0);

    r.floating[RESET] = 0;
    r.values[RESET] = 0;
    r.idle_cycle();
    assert_eq!(r.part.position(), (0, super::CYCLES_PER_LINE - 1));
    assert!(!r.part.enabled(), "reset turns the display off");
    assert!(r.high(DMAO) && r.high(INT) && r.high(EFX) && r.high(COMP_SYNC));
    assert!(!r.high(VIDEO), "the picture is black");
    // CLEAR follows the reset input, for the processor to be held by.
    assert!(!r.high(CLEAR));

    r.floating[RESET] = 1;
    r.idle_cycle();
    assert!(r.high(CLEAR));
}

/// The raster starts with the first `TPA` that rises after a reset, not
/// with one that rose during it.
#[test]
fn a_pulse_that_began_during_a_reset_does_not_count() {
    let mut r = Raster::new();
    r.idle_cycle();
    r.floating[RESET] = 0;
    r.values[RESET] = 0;
    r.eval();
    let start = (0, super::CYCLES_PER_LINE - 1);
    assert_eq!(r.part.position(), start);

    r.values[TPA] = 1;
    r.eval();
    r.values[RESET] = 1;
    r.eval();
    assert_eq!(r.part.position(), start, "TPA was high before the reset ended");
    r.values[TPA] = 0;
    r.eval();
    r.values[TPA] = 1;
    r.eval();
    assert_eq!(r.part.position().1, 0, "the next pulse counts");
}

/// The two-state code drives the pins the four-state code does, through
/// whole fields with the display turned on and off and random bytes.
#[test]
fn two_state_code_matches_the_simulation() {
    use dls_core::sim::host::PartHost;
    use dls_core::{BitIo, Value};

    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut four, mut two) = (Cdp1861::new(), Cdp1861::new());
    let pins = Component::pins(&four);
    let mut host = PartHost::new(&pins);
    let n = pins.len();
    let (mut values, mut floating) = (vec![0u64; n], vec![0u64; n]);
    let mut out = vec![(0u64, 0u64); n];
    let mut driven: Vec<Option<Value>> = vec![None; n];
    let (mut requests, mut pixels) = (0u32, 0u32);
    for step in 0..120_000u64 {
        // Eight clock pulses to a machine cycle, two steps to a pulse.
        let pulse = (step / 2) % 8;
        values[CLK] = 1 - (step & 1);
        values[TPA] = (pulse == 0) as u64;
        values[TPB] = (pulse == 6) as u64;
        values[SC] = random() % 4;
        values[DI] = random() & 0xff;
        values[DISP_ON] = random().is_multiple_of(900) as u64;
        values[DISP_OFF] = random().is_multiple_of(4000) as u64;
        values[RESET] = !random().is_multiple_of(9000) as u64;
        for (i, p) in pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
            host.set_input(i, Value::from_planes_u64(p.width, values[i], floating[i]));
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
            assert_eq!(mask & val, 0, "the chip drives no X");
            assert_eq!((bits & !mask, enabled), (val, all & !mask), "pin {} step {step}", pins[pin].name);
        }
        requests += (out[DMAO].1 & 1 == 1 && out[DMAO].0 & 1 == 0) as u32;
        pixels += (out[VIDEO].0 & 1 == 1) as u32;
        // Keep the two in step on the floating planes too.
        floating[RESET] = random().is_multiple_of(7) as u64;
        values[RESET] &= !floating[RESET];
    }
    assert!(requests > 100 && pixels > 100, "{requests} requests, {pixels} lit pixels");
}

/// A Pixie program: set up the interrupt routine, stack and main program
/// counter, turn the display on with `INP 1`, then spin. The interrupt
/// routine points R0 at the picture each field and the DMA does the rest.
///
/// The routine has to outlast the interrupt request, which stays asserted
/// for two lines: return any sooner and interrupts come back on while it
/// is still there, so the routine runs twice and the picture's first lines
/// repeat. `nops` pads it with three-cycle NOPs; three are enough.
fn pixie_program(nops: usize) -> Vec<(u16, Vec<u8>)> {
    #[rustfmt::skip]
    let setup = vec![
        0xf8, 0x00,       // LDI 00
        0xb1,             // PHI 1
        0xb2,             // PHI 2
        0xb3,             // PHI 3
        0xf8, 0x32,       // LDI 32
        0xa1,             // PLO 1       R1 = 0032, the interrupt routine
        0xf8, 0xff,       // LDI FF
        0xa2,             // PLO 2       R2 = 00FF, the stack
        0xf8, 0x10,       // LDI 10
        0xa3,             // PLO 3       R3 = 0010, the main program
        0xd3,             // SEP 3       leaving R0 free for the DMA
    ];
    #[rustfmt::skip]
    let main = vec![
        0xe2,             // SEX 2
        0x69,             // INP 1       display on
        0x30, 0x12,       // BR 12       spin while the picture draws
    ];
    #[rustfmt::skip]
    let mut routine = vec![
        0x72,             // LDXA        restore D
        0x70,             // RET         and X, P, with interrupts back on
        0x22,             // DEC 2       the interrupt starts here
        0x78,             // SAV         T, the old X and P
        0x22,             // DEC 2
        0x52,             // STR 2       D
        0xf8, 0x04,       // LDI 04
        0xb0,             // PHI 0
        0xf8, 0x00,       // LDI 00
        0xa0,             // PLO 0       R0 = 0400, the picture
    ];
    routine.extend(std::iter::repeat_n(0xc4, nops)); // NOP
    routine.extend([0x30, 0x30]); // BR 30, out through the restore
    vec![(0x0000, setup), (0x0010, main), (0x0030, routine)]
}

/// Where the picture lives: 1024 bytes, eight to a line.
const PICTURE: usize = 0x0400;

/// A COSMAC ELF with Pixie graphics: the processor and its address latch
/// and RAM, the 1861, and an NTSC monitor. `INP 1` turns the display on
/// and `OUT 1` off, decoded from the I/O lines the way the ELF does it.
fn elf(memory: &[u8]) -> dls_core::Simulator {
    use crate::io::monitor::{Monitor, MonitorConfig};
    use crate::{Cdp1802, Clock, Gate, GateOp, Input, Merge, Not, Ram, Register, Split};
    use dls_core::{Circuit, Value};

    let mut c = Circuit::new("elf");
    let net = |c: &mut Circuit, name: &str, w| c.add_net(name, w).unwrap();
    let names = [
        ("clk", 1),
        ("ma", 8),
        ("hi", 8),
        ("addr", 16),
        ("bus", 8),
        ("tpa", 1),
        ("ntpa", 1),
        ("tpb", 1),
        ("mrd_n", 1),
        ("oe", 1),
        ("mwr_n", 1),
        ("sc", 2),
        ("n", 3),
        ("n0", 1),
        ("n21", 2),
        ("mrd", 1),
        ("mwr", 1),
        ("disp_on", 1),
        ("disp_off", 1),
        ("int_n", 1),
        ("dmao_n", 1),
        ("sync_n", 1),
        ("video", 1),
        ("we", 1),
    ];
    let nets: std::collections::HashMap<&str, _> =
        names.iter().map(|&(name, w)| (name, net(&mut c, name, w))).collect();
    let n = |name: &str| nets[name];

    // 1.76064 MHz, the frequency the datasheet gives for a 60 Hz field.
    c.add_part("clock", Box::new(Clock::with_period(567_975)), &[("out", n("clk"))]).unwrap();
    c.add_part(
        "cpu",
        Box::new(Cdp1802::new()),
        &[
            ("clk", n("clk")),
            ("ma", n("ma")),
            ("bus", n("bus")),
            ("mrd_n", n("mrd_n")),
            ("mwr_n", n("mwr_n")),
            ("tpa", n("tpa")),
            ("tpb", n("tpb")),
            ("sc", n("sc")),
            ("n", n("n")),
            ("int_n", n("int_n")),
            ("dma_out_n", n("dmao_n")),
        ],
    )
    .unwrap();
    let mut add = |name: &str, part: Box<dyn dls_core::Component>, pins: &[(&str, &str)]| {
        let pins: Vec<(&str, _)> = pins.iter().map(|&(pin, net)| (pin, n(net))).collect();
        c.add_part(name, part, &pins).unwrap();
    };
    // The address latch and the RAM, as in a plain 1802 board.
    add("inv_tpa", Box::new(Not::new(1)), &[("in", "tpa"), ("out", "ntpa")]);
    add("latch", Box::new(Register::new(8, None)), &[("d", "ma"), ("clk", "ntpa"), ("q", "hi")]);
    add("join", Box::new(Merge::new(vec![8, 8]).unwrap()), &[("in0", "ma"), ("in1", "hi"), ("out", "addr")]);
    add("inv_mrd", Box::new(Not::new(1)), &[("in", "mrd_n"), ("out", "oe")]);
    let image: Vec<u64> = memory.iter().map(|&b| b as u64).collect();
    add("we", Box::new(Input::new(Value::from_u64(1, 1))), &[("out", "we")]);
    add(
        "ram",
        Box::new(Ram::new(16, 8, &image).unwrap()),
        &[("addr", "addr"), ("d", "bus"), ("we", "we"), ("clk", "mwr_n"), ("oe", "oe"), ("q", "bus")],
    );
    // N0 with the write strobe is INP 1, which turns the display on; with
    // the read strobe it is OUT 1, which turns it off.
    add(
        "split_n",
        Box::new(Split::new(vec![1, 2]).unwrap()),
        &[("in", "n"), ("out0", "n0"), ("out1", "n21")],
    );
    add("inv_mwr", Box::new(Not::new(1)), &[("in", "mwr_n"), ("out", "mwr")]);
    add("inv_mrd2", Box::new(Not::new(1)), &[("in", "mrd_n"), ("out", "mrd")]);
    add("on", Box::new(Gate::new(GateOp::And, 2, 1)), &[("in0", "n0"), ("in1", "mwr"), ("out", "disp_on")]);
    add("off", Box::new(Gate::new(GateOp::And, 2, 1)), &[("in0", "n0"), ("in1", "mrd"), ("out", "disp_off")]);
    add(
        "pixie",
        Box::<Cdp1861>::default(),
        &[
            ("clk", "clk"),
            ("tpa", "tpa"),
            ("tpb", "tpb"),
            ("sc", "sc"),
            ("di", "bus"),
            ("disp_on", "disp_on"),
            ("disp_off", "disp_off"),
            ("dmao_n", "dmao_n"),
            ("int_n", "int_n"),
            ("comp_sync_n", "sync_n"),
            ("video", "video"),
        ],
    );
    add(
        "tv",
        Box::new(Monitor::new(MonitorConfig::standard("ntsc").unwrap()).unwrap()),
        &[("sync", "sync_n"), ("video", "video")],
    );
    dls_core::Simulator::new(c)
}

/// Memory holding the Pixie program, its routine padded with `nops`, and
/// a picture drawn by `pixel`.
fn elf_memory(nops: usize, pixel: impl Fn(usize, usize) -> bool) -> Vec<u8> {
    let mut memory = vec![0u8; 0x10000];
    for (at, bytes) in pixie_program(nops) {
        memory[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
    }
    for y in 0..128 {
        for byte in 0..8 {
            let bits = (0..8).fold(0u8, |acc, bit| acc << 1 | pixel(byte * 8 + bit, y) as u8);
            memory[PICTURE + y * 8 + byte] = bits;
        }
    }
    memory
}

/// Runs an ELF for `fields` fields and gives back the monitor's picture.
fn elf_picture(memory: &[u8], fields: u64) -> crate::io::monitor::Frame {
    use crate::io::monitor::Monitor;
    use dls_core::NullObserver;
    let mut sim = elf(memory);
    // A field is 262 lines of 14 machine cycles of 8 clocks.
    let field = 262 * 14 * 8 * 567_975;
    sim.run_for(fields * field, &mut NullObserver).unwrap();
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
    let tv = sim.part("tv").unwrap();
    let monitor = sim.component(tv).unwrap().downcast_ref::<Monitor>().unwrap();
    assert!(monitor.frames() >= 1, "the monitor finished no picture");
    monitor.frame().clone()
}

/// The picture's rows as the monitor shows them: for each row with
/// anything lit, which of the eight byte-wide columns are lit, sampled at
/// each column's middle.
fn picture_rows(f: &crate::io::monitor::Frame) -> Vec<(usize, [bool; 8])> {
    let lit = |x: usize, y: usize| f.pixels[y * f.width + x] != 0;
    let columns: Vec<usize> = (0..f.width).filter(|&x| (0..f.height).any(|y| lit(x, y))).collect();
    let (left, right) = (columns[0] as f64, *columns.last().unwrap() as f64 + 1.0);
    let cell = (right - left) / 8.0;
    (0..f.height)
        .filter(|&y| (0..f.width).any(|x| lit(x, y)))
        .map(|y| (y, std::array::from_fn(|c| lit((left + cell * (c as f64 + 0.5)) as usize, y))))
        .collect()
}

/// Runs of identical rows: each pattern, and how many rows it held.
fn blocks(rows: &[(usize, [bool; 8])]) -> Vec<([bool; 8], usize)> {
    let mut out: Vec<([bool; 8], usize)> = Vec::new();
    for &(_, pattern) in rows {
        match out.last_mut() {
            Some((p, n)) if *p == pattern => *n += 1,
            _ => out.push((pattern, 1)),
        }
    }
    out
}

#[test]
fn an_elf_draws_its_picture_on_a_television() {
    // A checkerboard of 8 by 8 pixel squares: one byte wide, eight lines
    // tall.
    let memory = elf_memory(3, |x, y| (x / 8 + y / 8) % 2 == 0);
    let f = elf_picture(&memory, 4);
    let rows = picture_rows(&f);

    // 128 lines, all together, starting 54 lines into the monitor's
    // picture: the chip's 70th line, less the 16 the monitor blanks.
    assert_eq!(rows.len(), 128);
    assert_eq!((rows[0].0, rows[127].0), (54, 181));

    // Sixteen squares down, each exactly eight lines, alternating.
    let even = [true, false, true, false, true, false, true, false];
    let odd = even.map(|b| !b);
    let found = blocks(&rows);
    assert_eq!(found.len(), 16, "{found:?}");
    for (i, &(pattern, n)) in found.iter().enumerate() {
        assert_eq!(n, 8, "square row {i} is {n} lines");
        assert_eq!(pattern, if i % 2 == 0 { even } else { odd }, "square row {i}");
    }

    // Sixty-four pixels at 1.76 MHz take about 69% of the visible line.
    let lit: Vec<usize> = (0..f.width).filter(|&x| f.pixels[54 * f.width + x] != 0).collect();
    let span = (lit.last().unwrap() - lit[0]) as f64 / f.width as f64;
    assert!((0.6..0.75).contains(&span), "the picture spans {span:.2} of the line");
}

#[test]
fn an_interrupt_routine_that_returns_too_soon_runs_twice() {
    // With no padding the routine is back before the two-line request has
    // ended, takes it again, and points R0 back at the start after two
    // lines have been drawn: those two lines show twice. A real ELF does
    // the same, which is why the datasheet's routines are long enough.
    let memory = elf_memory(0, |x, y| (x / 8 + y / 8) % 2 == 0);
    let found = blocks(&picture_rows(&elf_picture(&memory, 4)));
    assert_eq!(found[0].1, 10, "the first square is eight lines and two repeated: {found:?}");
    assert!(found[1..found.len() - 1].iter().all(|&(_, n)| n == 8));
}

#[test]
fn an_elf_takes_one_interrupt_and_1024_dma_cycles_a_field() {
    use dls_core::NullObserver;
    let memory = elf_memory(3, |x, y| (x + y) % 3 == 0);
    let mut sim = elf(&memory);
    let (tpb, sc) = (sim.net("tpb").unwrap(), sim.net("sc").unwrap());
    let (mut cycles, mut high) = (0u64, false);
    let (mut interrupts, mut dma) = (Vec::new(), 0u32);
    let field = 262 * 14;
    while cycles < 4 * field {
        sim.run_for(567_975 / 2, &mut NullObserver).unwrap();
        let pulse = sim.value(tpb).to_u64() == Some(1);
        if pulse && !high {
            cycles += 1;
            match sim.value(sc).to_u64() {
                Some(3) => interrupts.push(cycles),
                // Count whole fields only, from the first interrupt on.
                Some(2) if !interrupts.is_empty() && cycles < interrupts[0] + 3 * field => dma += 1,
                _ => {}
            }
        }
        high = pulse;
    }
    // One interrupt a field, a field apart.
    assert!(interrupts.len() >= 3, "{interrupts:?}");
    assert!(interrupts.windows(2).all(|w| w[1] - w[0] == field), "{interrupts:?}");
    // And the whole picture each time.
    assert_eq!(dma, 3 * 1024);
}
