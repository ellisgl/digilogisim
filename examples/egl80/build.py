#!/usr/bin/env python3
"""Generates the EGL80 (egl80.ron) and its ROM (rom.bin, assembled from
rom.asm with the characters of font.txt).

Run it from anywhere: python3 build.py

The EGL80 is a home computer of our own, designed after the Sinclair ZX81
of 1981: a Z80, 8K of ROM and 1K of RAM, and a processor that makes the
picture itself. How it does that is the ZX81's idea; the circuit's details,
the timing, and all that is in the ROM are the EGL80's own.

* A scan line is 256 of the processor's 4 MHz clocks, 64 us. A counter
  counts them, and four of its bits give the horizontal sync.
* The processor runs the text of the picture as if it were a program, at
  the addresses with A15 up. The circuit shows it a NOP in place of each
  character, and keeps the character. A NOP takes four clocks: eight dots.
* In the second half of each opcode fetch the Z80 puts out an address to
  refresh memory, with its I register in the upper half. The circuit
  changes the lower half to the character's code and the line within it, so
  the ROM gives the character's eight dots, which a shift register sends to
  the monitor.
* The refresh address counts up with each opcode. Its bit 6 is wired to the
  processor's INT, and so ends the line after 32 characters. Rows end with
  a HALT, which repeats until then, so short rows take up little memory.
* Each line must start at the same place. Reading port FD holds the
  processor with WAIT until the counter gets there.
* While there is no picture to make, an NMI at each scan line counts the
  lines, and the BASIC program runs in between: about a third of the time.
* The vertical sync is a bit that the processor sets, and it reads the
  keyboard meanwhile.
* Two more such bits are the sound for a cassette deck and its motor. The
  sound from it is read with the keyboard. There is no picture meanwhile.
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path[:0] = [os.path.dirname(HERE), HERE]

from schematic import (  # noqa: E402
    WIDTHS, Board, Part, buffer, constant, gate, inverter, key, local, register, source, tap,
)
from wire_colors import colored  # noqa: E402
from z80asm import assemble  # noqa: E402

ROM_SIZE = 0x2000


def read_font():
    """The characters' patterns, eight bytes each, from font.txt."""
    with open(os.path.join(HERE, "font.txt")) as f:
        rows = [line.split() for line in f if set(line.strip()) <= set(".# ") and line.strip()]
    out = bytearray()
    for band in range(0, len(rows), 8):
        for i in range(8):
            for row in rows[band:band + 8]:
                assert len(row) == 8 and len(row[i]) == 8, row
                out.append(int(row[i].replace(".", "0").replace("#", "1"), 2))
    assert len(out) == 512
    return out


def build_rom():
    with open(os.path.join(HERE, "rom.asm")) as f:
        code, names = assemble(f.read())
    assert max(code) < names["chars"], "the ROM is full"
    rom = bytearray(ROM_SIZE)
    for at, v in code.items():
        rom[at] = v
    rom[names["chars"]:] = read_font()
    with open(os.path.join(HERE, "rom.bin"), "wb") as f:
        f.write(rom)
    return len(code), names


# ---- Schematic --------------------------------------------------------------

WIDTHS.update({
    "addr": 16, "data": 8, "mem": 8, "count": 9, "row_line": 3, "low": 9, "page": 4, "glyph": 9, "rom_low": 9,
    "rom_a": 13, "ram_low": 10, "ram_high": 4, "pack4": 4, "ram_bank": 4, "ram_a": 14, "to_cpu": 8, "nop_code": 8,
    "char": 8, "code": 6, "not_mem": 8, "dots": 8, "shifted": 8, "next": 8, "bits": 8, "rest": 7,
    "rows": 4, "cols": 10, "left5": 5, "right5": 5, "five": 5, "ones": 2, "key_byte": 8, "ctl_d": 4, "ctl": 4,
})

KEYS = r'''
1! 2" 3# 4$ 5% 6& 7' 8( 9) 0=
Q^ W_ E[ R] T\ Y- U+ I* O/ P"
A@ S D F G H: J; K< L> ENTER
SHIFT Z X C V B? N, M. DEL SPACE/BREAK
'''.split()


def button(name, out):
    return key(name, out, "red")


def mux(name, width, a, b, sel, out):
    pins = {"in0": (0, 1, "L"), "in1": (0, 3, "L"), "out": (5, 2, "R"), "sel": (2, 4, "B")}
    return Part(name, f"Mux(width: {width}, select: 1)", (5, 4), pins, {"in0": a, "in1": b, "sel": sel, "out": out},
                "", ["out"])


def wide_gate(name, kind, a, b, out):
    pins = {"in0": (0, 1, "L"), "in1": (0, 3, "L"), "out": (4, 2, "R")}
    return Part(name, f"{kind}(width: {WIDTHS[out]})", (4, 4), pins, {"in0": a, "in1": b, "out": out},
                ", label: Hidden", ["out"])


def scan_section(b, x, y):
    """The clocks, and where the scan line is: `clk` is the processor's,
    `dot` twice that, and h4 to h7 the upper bits of the clock's number."""
    local("count", "early")
    counter = {"clk": (0, 3, "L"), "q": (7, 1, "R")}
    x1 = b.row([
        (source("dot_clock", 'Clock(frequency: "8MHz")', "dot"), 2),
        (Part("scan_count", 'Counter(width: 9, initial: "0")', (7, 4), counter, {"clk": "dot", "q": "count"}), 0),
        (tap("count_split", "count", [("clk", 1), ("", 4), ("h4", 1), ("h5", 1), ("h6", 1), ("h7", 1)]), 0),
    ], x, y)
    x2 = b.column([
        gate("hsync_gate", "And", ["h4", "h5", "h6", "h7"], "hsync"),
        gate("sync_gate", "Nor", ["hsync", "vsync"], "sync_n"),
    ], x1 + 5, y)
    # Clocks 32 to 63, where the processor may go on from a WAIT.
    b.row([(gate("early_gate", "Nor", ["h6", "h7"], "early"), 0),
           (gate("start_gate", "And", ["early", "h5"], "start"), 1)], x2 + 5, y)
    # The line within a row of characters.
    lines = {"clk": (0, 3, "L"), "q": (7, 1, "R"), "clr": (5, 4, "B")}
    b.row([(Part("line_count", 'Counter(width: 3, initial: "0")', (7, 4), lines,
                 {"clk": "hsync", "clr": "vsync", "q": "row_line"}, "", ["q"]), 0)], x2 + 5, y + 9)


def processor_section(b, x, y):
    left = {"clk": 5, "wait_n": 7, "int_n": 11, "nmi_n": 13, "reset_n": 15}
    right = {"d": 1, "a": 3, "m1_n": 5, "mreq_n": 7, "iorq_n": 9, "rd_n": 11, "wr_n": 13, "rfsh_n": 15, "halt_n": 17}
    pins = {**{p: (0, r, "L") for p, r in left.items()}, **{p: (10, r, "R") for p, r in right.items()}}
    nets = {p: p for p in pins}
    nets.update({"d": "data", "a": "addr", "int_n": "a6"})
    # RESET is held for the first scan line after power comes on.
    local("starting")
    start = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 1, "R")}
    x1 = b.column([button("reset", "reset_in"),
                   Part("power_on", 'DFlipFlop(initial: "1")', (5, 4), start,
                        {"d": "zero", "clk": "hsync", "q": "starting"}, "", ["q"])], x, y)
    x1 = b.row([(gate("reset_gate", "Or", ["reset_in", "starting"], "reset"), 5),
                (inverter("reset_inv", "reset", "reset_n"), 7),
                (Part("cpu", 'Chip(name: "z80")', (10, 20), pins, nets, "",
                      [p for p in right if p not in ("d", "a")]), 0)], x1 + 6, y)
    x2 = b.column([inverter(f"{s}_inv", f"{s}_n", s) for s in ("m1", "mreq", "iorq", "rd", "wr", "rfsh")], x1 + 5, y)
    x3 = b.row([(tap("addr_split", "addr", [("a0", 1), ("a1", 1), ("", 4), ("a6", 1), ("", 7), ("a14", 1),
                                            ("a15", 1)]), 0)], x2 + 5, y)
    b.column([gate("nmi_gate", "Nand", ["hsync", "nmi_on"], "nmi_n"),
              gate("mem_read_gate", "And", ["mreq", "rd"], "mem_rd"),
              inverter("a14_inv", "a14", "not_a14")], x3 + 5, y)


def memory_section(b, x, y):
    # The ROM, whose address is the refresh's changed one in a refresh.
    local("low", "glyph", "rom_low", "rom_a", "reading", "rom_on")
    b.row([(tap("rom_tap", "addr", [("low", 9), ("page", 4), ("", 3)]), 0)], x, y)
    b.row([(tap("glyph_join", "glyph", [("row_line", 3), ("code", 6)], merge=True), 0)], x, y + 11)
    rom = {"addr": (0, 2, "L"), "data": (6, 2, "R"), "oe": (3, 4, "B")}
    x1 = b.row([(mux("glyph_mux", 9, "low", "glyph", "rfsh", "rom_low"), 2),
                (tap("rom_join", "rom_a", [("rom_low", 9), ("page", 4)], merge=True), 1),
                (Part("rom", 'Rom(addr_width: 13, data_width: 8, image: "rom.bin")', (6, 4), rom,
                      {"addr": "rom_a", "data": "mem", "oe": "rom_oe"}), 0)], x + 20, y)
    b.row([(gate("reading_gate", "Or", ["rd", "rfsh"], "reading"), 0),
           (gate("rom_gate", "And", ["reading", "not_a14"], "rom_oe"), 1)],
          x + 24, y + 12)
    # The RAM: 1K, or 16K with the pack.
    x += x1 - x + 6
    b.row([(source("pack_switch", 'Input(width: 1, initial: "1")', "pack", h=4, extra=", style: Slide"), 0)], x, y)
    b.row([(tap("pack_join", "pack4", [("pack", 1)] * 4, merge=True), 0)], x, y + 7)
    x += 20
    local("ram_high", "ram_bank", "ram_a")
    ram = {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B"),
           "oe": (3, 6, "B")}
    x2 = b.row([(tap("ram_tap", "addr", [("ram_low", 10), ("ram_high", 4), ("", 2)]), 0),
                (wide_gate("bank_gate", "And", "ram_high", "pack4", "ram_bank"), 6)], x, y)
    x2 = b.row([(tap("ram_join", "ram_a", [("ram_low", 10), ("ram_bank", 4)], merge=True), 0),
                (Part("ram", "Ram(addr_width: 14, data_width: 8)", (5, 6), ram,
                      {"addr": "ram_a", "d": "data", "clk": "clk", "q": "mem", "we": "ram_we", "oe": "ram_oe"}), 0)],
               x2 + 4, y)
    b.row([(gate("ram_read_gate", "And", ["mreq", "rd", "a14"], "ram_oe"), 0),
           (gate("ram_write_gate", "And", ["mreq", "wr", "a14"], "ram_we"), 0)], x, y + 14)
    # What the processor reads: memory, or a NOP in place of a character.
    local("nop_code", "to_cpu")
    b.row([(source("mem_pull", "PullUp(width: 8)", "mem"), 0)], x2 + 5, y + 9)
    b.row([(constant("nop_byte", "0x00", "nop_code"), 2),
           (mux("nop_mux", 8, "mem", "nop_code", "nop", "to_cpu"), 0),
           (buffer("read_buffer", "to_cpu", "mem_rd", "data"), 1)], x2 + 5, y)


def picture_section(b, x, y):
    # Which opcodes are characters: those run at the addresses with A15 up
    # that have bit 6 down, but not the ones a HALT repeats. They are kept
    # as M1 ends.
    local("bit6", "not_bit6", "char", "not_mem", "dots", "next", "bits", "ink")
    b.row([(tap("mem_tap", "mem", [("", 6), ("bit6", 1), ("", 1)]), -4), (inverter("bit6_inv", "bit6", "not_bit6"), 0),
           (gate("nop_gate", "And", ["not_bit6", "m1", "a15", "halt_n"], "nop"), 0)], x, y + 4)
    x1 = b.row([(register("char_latch", "mem", "m1_n", "char"), 0),
                (tap("char_split", "char", [("code", 6), ("", 1), ("inverse", 1)]), 1)], x + 36, y)
    b.row([(register("show_latch", "nop", "m1_n", "show"), 0),
           (gate("load_gate", "And", ["rfsh", "mreq", "clk", "show"], "load"), 0)], x + 36, y + 13)
    # The dots: loaded as a character's four clocks end, the first out
    # first. After the last come zeros, for paper.
    x = x1 + 10
    b.row([(Part("not_mem_inv", "Not(width: 8)", (3, 2), {"in": (0, 1, "L"), "out": (3, 1, "R")},
                 {"in": "mem", "out": "not_mem"}, ", label: Hidden", ["out"]), 2),
           (mux("ink_mux", 8, "mem", "not_mem", "inverse", "dots"), 0),
           (mux("load_mux", 8, "shifted", "dots", "load", "next"), -1),
           (register("shifter", "next", "dot", "bits"), 0),
           (tap("bits_split", "bits", [("rest", 7), ("ink", 1)]), 1),
           (inverter("paper_inv", "ink", "video"), 5)], x, y + 2)
    monitor = {"sync": (0, 1, "L"), "video": (0, 3, "L")}
    b.row([(tap("shift_join", "shifted", [("zero", 1), ("rest", 7)], merge=True), 0)], x + 26, y + 13)
    b.row([(Part("screen", 'Chip(name: "monitor", params: { "standard": "pal", "width": "416" })', (9, 4), monitor,
                 {"sync": "sync_n", "video": "video"}), 0)], x + 50, y + 13)


def keyboard_section(b, x, y):
    labels = " ".join(KEYS).replace("\\", "\\\\").replace('"', '\\"')
    pad = {"row": (0, 7, "L"), "col": (35, 7, "R")}
    local("rows", "left5", "right5", "five", "ones", "key_byte")
    b.row([
        (tap("rows_tap", "addr", [("", 8), ("rows", 4), ("half", 1), ("", 3)]), 2),
        (Part("keyboard", 'Chip(name: "keypad", params: { "cols": "10", "rows": "4", "size": "3", "typing": "1", '
              f'"labels": "{labels}" }})', (35, 14), pad, {"row": "rows", "col": "cols"}), 0),
        (tap("cols_split", "cols", [("left5", 5), ("right5", 5)]), 8),
        (mux("half_mux", 5, "left5", "right5", "half", "five"), 8),
        (constant("key_ones", "3", "ones"), 13),
        (tap("key_join", "key_byte", [("five", 5), ("ones", 2), ("tape_in", 1)], merge=True), 9),
        (buffer("key_buffer", "key_byte", "key_rd", "data"), 7),
    ], x, y)
    b.add(Part("cols_pull", "PullUp(width: 10)", (3, 2), {"out": (3, 1, "R")}, {"out": "cols"}), x + 54, y + 3)


def ports_section(b, x, y):
    local("ctl_d", "ctl")
    b.column([gate("key_gate", "And", ["iorq", "rd", "not_a0"], "key_rd"),
              gate("wait_gate", "Nand", ["iorq", "rd", "not_a1", "not_start"], "wait_n")], x, y)
    b.column([inverter("a0_inv", "a0", "not_a0"), inverter("a1_inv", "a1", "not_a1"),
              inverter("start_inv", "start", "not_start")], x + 24, y)
    ctl = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 2, "R"), "en": (1, 4, "B"), "clr": (3, 4, "B")}
    b.row([(tap("ctl_tap", "data", [("ctl_d", 4), ("", 4)]), 0),
           (Part("control", 'Register(width: 4, initial: "0")', (5, 4), ctl,
                 {"d": "ctl_d", "clk": "clk", "q": "ctl", "en": "ctl_we", "clr": "reset"}), 2),
           (tap("ctl_split", "ctl", [("nmi_on", 1), ("vsync", 1), ("tape_out", 1), ("motor", 1)]), 3)], x + 46, y)
    b.row([(gate("ctl_gate", "And", ["iorq", "wr", "not_a0"], "ctl_we"), 0)], x + 46, y + 14)


def tape_section(b, x, y):
    deck = {"in": (0, 2, "L"), "motor": (0, 4, "L"), "out": (9, 2, "R")}
    b.row([(Part("deck", 'Chip(name: "cassette", params: { "motor": "remote" })', (9, 6), deck,
                 {"in": "tape_out", "motor": "motor", "out": "tape_in"}), 0)], x, y)


def build_circuit():
    b = Board()
    b.sections([
        [("Clocks and scan line", scan_section), ("Processor", processor_section)],
        [("Memory", memory_section)],
        [("Picture", picture_section)],
        [("Keyboard", keyboard_section), ("Ports", ports_section), ("Tape", tape_section)],
    ])
    return b


HEADER = """\
// The EGL80: a small home computer of our own, designed after the Sinclair
// ZX81. A Z80 at 4 MHz makes the picture itself, 32 by 24 characters, and
// runs a BASIC from an 8K ROM; 1K of RAM, or 16K with the pack in.
// Generated by build.py, which describes the design; the ROM is in rom.asm
// and its characters in font.txt.
//
// Open the monitor's window and type there, or press the keys on the front
// panel (P) with the Interact tool. A tap of SHIFT is for the next key.
// Escape, or SHIFT and SPACE, is BREAK. Try:
//
//   PRINT 6*7
//   DEMO 1            types in a program: prime numbers. 2 is a guessing
//   LIST              game, 3 a ball
//   RUN
//   10 PRINT "HELLO"  a line with a number is kept for RUN; the number
//                     alone takes it out, and EDIT 10 changes it
//
//   PRINT "A";B,C   PRINT AT ROW,COLUMN;"X"   PRINT CHR(65)
//   INPUT "NAME";A   LET A=1   POKE ADDRESS,VALUE   CLS   REM
//   IF A=1 THEN ..   GOTO 10   GOSUB 10   RETURN   STOP
//   FOR I=1 TO 9 STEP 2 .. NEXT I   RUN   LIST   NEW   EDIT 10
//   + - * / %   = < > <= >= <>   AND OR NOT
//   RND(6)   ABS(N)   PEEK(ADDRESS)   KEY (the key held)   MEM (free)
//
//   SAVE "NAME" with Record down on the cassette deck, LOAD "NAME" or just
//   LOAD with Play down and the tape wound back. The picture is gone while
//   the tape turns; SPACE stops it.
//
// Numbers are whole, from -32768 to 32767, and variables are A to Z. The
// slide switch puts the 16K pack in: change it, then press RESET.
//
// Each section of the machine has a frame. Signals are tunnels: the stubs
// labelled with their names.
Circuit(
    format_version: 5,
    name: "egl80",
    description: "EGL80: a Z80 home computer that makes its own picture, with BASIC",
"""

PANEL = """\
    panel: (
        color: "#e9e4d8",
        parts: {
            "deck": (pos: (2, 23), label: ""),
            "keyboard": (pos: (2, 6), label: ""),
            "reset_key": (pos: (42, 14), label: "RESET"),
            "pack_switch": (pos: (42, 7), label: "16K PACK"),
        },
        drawings: [
            (shape: Text(text: "EGL80", size: 2.4), pos: (4, 1), color: "#2b2b2b"),
        ],
    ),
"""


def main():
    size, names = build_rom()
    board = build_circuit()
    with open(os.path.join(HERE, "egl80.ron"), "w") as f:
        f.write(colored(HEADER + board.ron() + "\n" + PANEL + ")\n", "egl80"))
    print(f"{size} bytes of ROM, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
