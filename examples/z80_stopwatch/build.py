#!/usr/bin/env python3
"""Generates the stopwatch (z80_stopwatch.ron) and its ROM (rom.bin,
assembled from rom.asm).

Run it from anywhere: python3 build.py
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path[:0] = [os.path.dirname(HERE)]

from schematic import (  # noqa: E402
    WIDTHS, Board, Part, chip, constant, gate, inverter, key, local, source, tap,
)
from wire_colors import colored  # noqa: E402
from z80asm import assemble  # noqa: E402

ROM_SIZE = 0x200


def build_rom():
    with open(os.path.join(HERE, "rom.asm")) as f:
        code, _ = assemble(f.read())
    rom = bytearray(ROM_SIZE)
    for at, v in code.items():
        rom[at] = v
    with open(os.path.join(HERE, "rom.bin"), "wb") as f:
        f.write(rom)
    return len(code)


# ---- Schematic --------------------------------------------------------------

WIDTHS.update({"addr": 16, "data": 8, "rom_a": 9, "ram_a": 8, "a10": 2, "buttons": 8, "lights": 8, "hunds": 8,
               "secs": 8, "h_ones": 4, "h_tens": 4, "s_ones": 4, "s_tens": 4, "port_c": 8, "none": 6})


def lamp(name, net, color):
    return Part(name, "Led", (3, 2), {"in": (0, 1, "L")}, {"in": net}, f', color: "{color}"')


def processor_section(b, x, y):
    x1 = b.column([source("clock", 'Clock(frequency: "2MHz")', "clk"),
                   key("reset", "reset", "red"),
                   source("int_pull", "PullUp()", "int_n")], x, y)
    x1 = b.column([inverter("reset_inv", "reset", "reset_n"),
                   # Reset, the PIO sees M1 on its own: that resets it.
                   gate("pio_m1_gate", "And", ["m1_n", "reset_n"], "pio_m1_n")], x1 + 5, y + 6)
    x1 = b.row([(chip("cpu", "z80", ["clk", "wait_n", "busrq_n", "int_n", "nmi_n", "reset_n"],
                      ["d", "a", "m1_n", "mreq_n", "iorq_n", "rd_n", "wr_n", "rfsh_n", "halt_n", "busak_n"],
                      {"clk": "clk", "int_n": "int_n", "reset_n": "reset_n", "d": "data", "a": "addr", "m1_n": "m1_n",
                       "mreq_n": "mreq_n", "iorq_n": "iorq_n", "rd_n": "rd_n", "wr_n": "wr_n"},
                      ["m1_n", "mreq_n", "iorq_n", "rd_n", "wr_n"]), 0)], x1 + 5, y)
    b.row([(tap("addr_split", "addr", [("a10", 2), ("a2", 1), ("a3", 1), ("", 11), ("a15", 1)]), 0),
           (tap("a10_split", "a10", [("a0", 1), ("a1", 1)]), 0)], x1 + 5, y)


def memory_section(b, x, y):
    local("rom_a", "ram_a")
    rom = {"addr": (0, 2, "L"), "data": (6, 2, "R"), "oe": (3, 4, "B")}
    b.row([(tap("rom_tap", "addr", [("rom_a", 9), ("", 7)]), 0),
           (Part("rom", 'Rom(addr_width: 9, data_width: 8, image: "rom.bin")', (6, 4), rom,
                 {"addr": "rom_a", "data": "data", "oe": "rom_oe"}), -1)], x, y)
    ram = {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B"),
           "oe": (3, 6, "B")}
    b.row([(tap("ram_tap", "addr", [("ram_a", 8), ("", 8)]), 0),
           (Part("ram", "Ram(addr_width: 8, data_width: 8)", (5, 6), ram,
                 {"addr": "ram_a", "d": "data", "clk": "clk", "q": "data", "we": "ram_we", "oe": "ram_oe"}), 0)],
          x, y + 13)
    x1 = b.column([inverter("mreq_inv", "mreq_n", "mreq"), inverter("rd_inv", "rd_n", "rd"),
                   inverter("wr_inv", "wr_n", "wr"), inverter("a15_inv", "a15", "not_a15")], x + 36, y)
    b.column([gate("rom_gate", "And", ["mreq", "rd", "not_a15"], "rom_oe"),
              gate("ram_read_gate", "And", ["mreq", "rd", "a15"], "ram_oe"),
              gate("ram_write_gate", "And", ["mreq", "wr", "a15"], "ram_we")], x1 + 5, y)


def select_section(b, x, y):
    x1 = b.row([(chip("select", "74139", ["~1G", "1A", "1B", "2B", "2A", "~2G"],
                      ["~1Y0", "~1Y1", "~1Y2", "~1Y3", "~2Y3", "~2Y2", "~2Y1", "~2Y0"],
                      {"~1G": "zero", "1A": "a2", "1B": "a3", "~2G": "one", "~1Y0": "ctc_n", "~1Y1": "pio_n",
                       "~1Y2": "timer_n", "~1Y3": "ports_n"}, ["~1Y0", "~1Y1", "~1Y2", "~1Y3"]), 0)], x, y)
    b.column([gate("io_read_gate", "Or", ["iorq_n", "rd_n"], "io_rd_n"),
              gate("io_write_gate", "Or", ["iorq_n", "wr_n"], "io_wr_n")], x1 + 5, y)


def timer_section(b, x, y):
    x1 = b.row([(chip("timer", "8254", ["a", "cs_n", "rd_n", "wr_n", "clk0", "clk1", "clk2", "gate0", "gate1", "gate2"],
                      ["d", "out0", "out1", "out2"],
                      {"a": "a10", "cs_n": "timer_n", "rd_n": "io_rd_n", "wr_n": "io_wr_n", "clk0": "clk",
                       "clk1": "khz", "clk2": "clk", "gate2": "beep_on", "d": "data", "out0": "khz", "out1": "blink",
                       "out2": "beep"}, ["out0", "out1", "out2"]), 0)], x, y)
    local("beep_gated")
    b.row([(lamp("blink_lamp", "blink", "green"), 0)], x1 + 5, y)
    b.row([(gate("beep_gate", "And", ["beep", "beep_on"], "beep_gated"), 0),
           (Part("speaker", 'Chip(name: "speaker")', (7, 2), {"in": (0, 1, "L")}, {"in": "beep_gated"}), -1)],
          x1 + 5, y + 8)


def ctc_section(b, x, y):
    b.row([(chip("ctc", "Z80CTC", ["cs", "ce_n", "m1_n", "iorq_n", "rd_n", "clk", "reset_n", "iei", "trg0", "trg1",
                                   "trg2", "trg3"], ["d", "ieo", "int_n", "zc0", "zc1", "zc2"],
                 {"cs": "a10", "ce_n": "ctc_n", "m1_n": "m1_n", "iorq_n": "iorq_n", "rd_n": "rd_n", "clk": "clk",
                  "reset_n": "reset_n", "iei": "one", "trg0": "khz", "trg1": "khz", "d": "data", "ieo": "chain",
                  "int_n": "int_n"}, ["ieo"]), 0)], x, y)


def pio_section(b, x, y):
    x1 = b.column([key("start", "start", "green"), key("clear", "clear", "yellow"),
                   constant("no_more", "0", "none")], x, y)
    x1 = b.row([(tap("button_join", "buttons", [("start", 1), ("clear", 1), ("none", 6)], merge=True), 0)], x1 + 5, y)
    # The port is on the PIO's right side: the buttons come in there.
    x2 = b.row([(chip("pio", "Z80PIO", ["ba", "cd", "ce_n", "m1_n", "iorq_n", "rd_n", "clk", "iei", "astb_n", "bstb_n"],
                      ["d", "pa", "pb", "ieo", "int_n", "ardy", "brdy"],
                      {"ba": "a0", "cd": "a1", "ce_n": "pio_n", "m1_n": "pio_m1_n", "iorq_n": "iorq_n", "rd_n": "rd_n",
                       "clk": "clk", "iei": "chain", "d": "data", "pa": "buttons", "pb": "lights", "int_n": "int_n"},
                      ["pb"]), 0)], x1 + 5, y)
    b.row([(Part("light_row", 'Chip(name: "led_matrix", params: { "color": "red" })', (11, 2), {"in": (0, 1, "L")},
                 {"in": "lights"}), 0)], x2 + 5, y)


def display_section(b, x, y):
    x1 = b.row([(chip("ports", "8255", ["a", "cs_n", "rd_n", "wr_n"], ["d", "pa", "pb", "pc"],
                      {"a": "a10", "cs_n": "ports_n", "rd_n": "io_rd_n", "wr_n": "io_wr_n", "reset": "reset",
                       "d": "data", "pa": "hunds", "pb": "secs", "pc": "port_c"}, ["pa", "pb", "pc"], ["reset"]), 0)],
               x, y)
    b.row([(tap("beep_tap", "port_c", [("beep_on", 1), ("", 7)]), 0)], x, y + 16)
    x2 = b.column([tap("secs_split", "secs", [("s_ones", 4), ("s_tens", 4)]),
                   tap("hunds_split", "hunds", [("h_ones", 4), ("h_tens", 4)])], x1 + 5, y)
    b.row([(digit("tens", "s_tens"), 0), (digit("ones", "s_ones", "zero"), 0),
           (digit("tenths", "h_tens"), 0), (digit("hundredths", "h_ones"), 0)], x2 + 5, y)


def digit(name, net, point=None):
    conns = {"d": net, "strobe": "zero", "blank": "zero"}
    if point:
        conns["dpr_n"] = point
    pins = {p: (0, 2 + 2 * i, "L") for i, p in enumerate(["d", "strobe", "blank", "dpl_n", "dpr_n"])}
    return Part(name, 'Chip(name: "til311")', (14, 12), pins, conns)


def build_circuit():
    b = Board()
    b.sections([
        [("Processor", processor_section), ("Memory", memory_section)],
        [("Chip selects", select_section), ("8254: clocks and beep", timer_section),
         ("CTC: first in the chain", ctc_section)],
        [("PIO: buttons and lights", pio_section), ("8255: the time", display_section)],
    ])
    return b


HEADER = """\
// A stopwatch: a Z80 with its peripheral chips, each doing what it is for.
// Generated by build.py; the ROM is in rom.asm.
//
// The 8254 divides the clock to 1 kHz, which the CTC counts to interrupt
// 100 times a second; the PIO interrupts when a button goes down; and the
// 8255 has the digits. The CTC comes first in the interrupts' daisy chain.
//
// Run it in real time, press P for the panel, and press START with the
// Interact tool. START again stops it, and CLEAR then goes back to 0.
//
// Each section has a frame. Signals are tunnels: the stubs labelled with
// their names.
Circuit(
    format_version: 5,
    name: "z80_stopwatch",
    description: "A stopwatch of a Z80, CTC, PIO, 8254 and 8255, run by vectored interrupts",
"""

FOOTER = """\
    panel: (
        color: "#26313b",
        parts: {
            "tens": (pos: (2, 4), label: ""),
            "ones": (pos: (16, 4), label: ""),
            "tenths": (pos: (30, 4), label: ""),
            "hundredths": (pos: (44, 4), label: ""),
            "light_row": (pos: (2, 18), label: ""),
            "blink_lamp": (pos: (53, 1), label: ""),
            "start_key": (pos: (32, 18), label: "START"),
            "clear_key": (pos: (40, 18), label: "CLEAR"),
            "reset_key": (pos: (51, 18), label: "RESET"),
        },
        drawings: [
            (shape: Text(text: "Z80 STOPWATCH", size: 1.6), pos: (2, 1), color: "#d8e2ea"),
        ],
    ),
    tests: [
        Script(
            name: "it starts, stops and clears",
            steps: [
                Run("15ms"),
                Expect({ "hunds": "0x00", "secs": "0x00", "lights": "1", "beep_on": "0" }),
                Set({ "start_key": "1" }),
                Run("1ms"),
                Expect({ "beep_on": "1" }),
                // The beep is on for 50 ms.
                Run("47ms"),
                Expect({ "beep_on": "1" }),
                Run("4ms"),
                Expect({ "beep_on": "0" }),
                Set({ "start_key": "0" }),
                Until(name: "hunds", value: "0x12", within: "80ms"),
                Expect({ "lights": "2" }),
                Set({ "start_key": "1" }),
                Run("25ms"),
                Expect({ "hunds": "0x12" }),
                Set({ "start_key": "0" }),
                Run("1ms"),
                Set({ "clear_key": "1" }),
                Run("1ms"),
                Expect({ "hunds": "0x00", "secs": "0x00" }),
            ],
        ),
        Script(
            name: "a second is a second, and a reset stops it",
            steps: [
                Run("5ms"),
                Set({ "start_key": "1" }),
                Run("20ms"),
                Set({ "start_key": "0" }),
                Until(name: "hunds", value: "0x99", within: "1s"),
                Until(name: "secs", value: "0x01", within: "11ms"),
                Expect({ "hunds": "0x00" }),
                Set({ "reset_key": "1" }),
                Run("1ms"),
                Set({ "reset_key": "0" }),
                Run("25ms"),
                Expect({ "hunds": "0x00", "secs": "0x00", "lights": "1" }),
            ],
        ),
    ],
"""


def main():
    size = build_rom()
    board = build_circuit()
    with open(os.path.join(HERE, "z80_stopwatch.ron"), "w") as f:
        f.write(colored(HEADER + board.ron() + "\n" + FOOTER + ")\n", "z80_stopwatch"))
    print(f"{size} bytes of ROM, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
