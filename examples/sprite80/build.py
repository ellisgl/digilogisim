#!/usr/bin/env python3
"""Generates the Sprite-80 (sprite80.ron) and its ROM (rom.bin): rom.asm,
the characters of the EGL80, the sprites of sprites.txt, and the tune below.

Run it from anywhere: python3 build.py

The Sprite-80 is a small home computer of our own, as many were around 1980:
a Z80, a TMS9918A for the picture and an AY-3-8910 for the sound, which also
reads the joystick.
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

ROM_SIZE = 0x2000
CLOCK = 3_579_545

# The start of "In the Hall of the Mountain King" by Edvard Grieg, 1875, in
# eighth notes: a # is a sharp, and . holds the note before.
MELODY = """
b3 c#4 d4 e4 f#4 d4 f#4 .    f4 c#4 f4 . e4 c4 e4 .
b3 c#4 d4 e4 f#4 d4 f#4 b4   a4 f#4 d4 f#4 a4 . . .
b3 c#4 d4 e4 f#4 d4 f#4 .    f4 c#4 f4 . e4 c4 e4 .
b3 c#4 d4 e4 f#4 d4 f#4 b4   a4 f#4 d4 f#4 a4 . . .
f#4 g#4 a#4 b4 c#5 a#4 c#5 . d5 a#4 d5 . c#5 a#4 c#5 .
f#4 g#4 a#4 b4 c#5 a#4 c#5 . d5 a#4 d5 . c#5 . . .
""".split()
BASS = """
b2 . f#3 . b2 . f#3 .   b2 . f#3 . b2 . f#3 .   b2 . f#3 . b2 . f#3 .   d3 . f#3 . d3 . f#3 .
b2 . f#3 . b2 . f#3 .   b2 . f#3 . b2 . f#3 .   b2 . f#3 . b2 . f#3 .   d3 . f#3 . d3 . f#3 .
f#3 . c#4 . f#3 . c#4 . f#3 . c#4 . f#3 . c#4 . f#3 . c#4 . f#3 . c#4 . f#3 . c#4 . f#3 . f#2 .
""".split()
NAMES = {"c": 0, "d": 2, "e": 4, "f": 5, "g": 7, "a": 9, "b": 11}


def read_art(path, width):
    """Patterns drawn side by side in bands, as rows of dots for each."""
    with open(path) as f:
        rows = [line.split() for line in f if set(line.strip()) <= set(".# ") and line.strip()]
    shapes = []
    for band in range(0, len(rows), width):
        for i in range(len(rows[band])):
            shapes.append([int(row[i].replace(".", "0").replace("#", "1"), 2) for row in rows[band:band + width]])
    return shapes


def tables():
    """What build.py adds to the program, as assembly."""
    font = [row for shape in read_art(os.path.join(HERE, "../egl80/font.txt"), 8) for row in shape]
    assert len(font) == 512
    sprites = []
    for shape in read_art(os.path.join(HERE, "sprites.txt"), 16):
        # The left half from top to bottom, and then the right half.
        sprites += [row >> 8 for row in shape] + [row & 0xFF for row in shape]
    assert len(sprites) == 6 * 32
    notes = sorted({n for n in MELODY + BASS if n != "."})
    assert len(MELODY) == len(BASS) < 256

    def period(note):
        semitone = NAMES[note[0]] + note.count("#") + 12 * (int(note[-1]) + 1)
        return round(CLOCK / 2 / 16 / (440 * 2 ** ((semitone - 69) / 12)))

    def tune(voice):
        return [0 if n == "." else 1 + notes.index(n) for n in voice]

    out = [f"STEPS EQU {len(MELODY)}"]
    for name, op, values in [("FONT", "db", font), ("SHAPES", "db", sprites),
                             ("PERIODS", "dw", [period(n) for n in notes]),
                             ("MELODY", "db", tune(MELODY)), ("BASS", "db", tune(BASS))]:
        out.append(f"{name}:")
        out += [f"        {op} " + ", ".join(map(str, values[i:i + 16])) for i in range(0, len(values), 16)]
    return "\n".join(out)


def build_rom():
    with open(os.path.join(HERE, "rom.asm")) as f:
        code, _ = assemble(f.read() + "\n" + tables())
    rom = bytearray(ROM_SIZE)
    for at, v in code.items():
        rom[at] = v
    with open(os.path.join(HERE, "rom.bin"), "wb") as f:
        f.write(rom)
    return len(code)


# ---- Schematic --------------------------------------------------------------

WIDTHS.update({"addr": 16, "data": 8, "rom_a": 13, "ram_a": 11, "sticks": 8, "none": 5, "sound": 10})


def processor_section(b, x, y):
    x1 = b.column([source("clock", 'Clock(frequency: "3.579545MHz")', "clk"),
                   key("reset", "reset", "red"),
                   source("int_pull", "PullUp()", "int_n")], x, y)
    x1 = b.column([inverter("reset_inv", "reset", "reset_n"), inverter("m1_inv", "m1_n", "m1")], x1 + 5, y + 6)
    x1 = b.row([(chip("cpu", "z80", ["clk", "wait_n", "busrq_n", "int_n", "nmi_n", "reset_n"],
                      ["d", "a", "m1_n", "mreq_n", "iorq_n", "rd_n", "wr_n", "rfsh_n", "halt_n", "busak_n"],
                      {"clk": "clk", "int_n": "int_n", "reset_n": "reset_n", "d": "data", "a": "addr", "m1_n": "m1_n",
                       "mreq_n": "mreq_n", "iorq_n": "iorq_n", "rd_n": "rd_n", "wr_n": "wr_n"},
                      ["m1_n", "mreq_n", "iorq_n", "rd_n", "wr_n"]), 0)], x1 + 5, y)
    b.row([(tap("addr_split", "addr", [("a0", 1), ("", 3), ("a4", 1), ("", 10), ("a15", 1)]), 0)], x1 + 5, y)


def memory_section(b, x, y):
    local("rom_a", "ram_a")
    rom = {"addr": (0, 2, "L"), "data": (6, 2, "R"), "oe": (3, 4, "B")}
    b.row([(tap("rom_tap", "addr", [("rom_a", 13), ("", 3)]), 0),
           (Part("rom", 'Rom(addr_width: 13, data_width: 8, image: "rom.bin")', (6, 4), rom,
                 {"addr": "rom_a", "data": "data", "oe": "rom_oe"}), -1)], x, y)
    ram = {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B"),
           "oe": (3, 6, "B")}
    b.row([(tap("ram_tap", "addr", [("ram_a", 11), ("", 5)]), 0),
           (Part("ram", "Ram(addr_width: 11, data_width: 8)", (5, 6), ram,
                 {"addr": "ram_a", "d": "data", "clk": "clk", "q": "data", "we": "ram_we", "oe": "ram_oe"}), 0)],
          x, y + 13)
    x1 = b.column([inverter("mreq_inv", "mreq_n", "mreq"), inverter("rd_inv", "rd_n", "rd"),
                   inverter("wr_inv", "wr_n", "wr"), inverter("a15_inv", "a15", "not_a15")], x + 36, y)
    b.column([gate("rom_gate", "And", ["mreq", "rd", "not_a15"], "rom_oe"),
              gate("ram_read_gate", "And", ["mreq", "rd", "a15"], "ram_oe"),
              gate("ram_write_gate", "And", ["mreq", "wr", "a15"], "ram_we")], x1 + 5, y)


def ports_section(b, x, y):
    # Not during M1: an acknowledge of an interrupt is no input or output.
    x1 = b.row([(chip("select", "74139", ["~1G", "1A", "1B", "2B", "2A", "~2G"],
                      ["~1Y0", "~1Y1", "~1Y2", "~1Y3", "~2Y3", "~2Y2", "~2Y1", "~2Y0"],
                      {"~1G": "m1", "1A": "a4", "1B": "iorq_n", "~2G": "one", "~1Y0": "vdp_n", "~1Y1": "ay_n"},
                      ["~1Y0", "~1Y1"]), 0)], x, y)
    x1 = b.column([gate("vdp_read_gate", "Or", ["vdp_n", "rd_n"], "csr_n"),
                   gate("vdp_write_gate", "Or", ["vdp_n", "wr_n"], "csw_n")], x1 + 5, y)
    b.column([gate("bdir_gate", "Nor", ["ay_n", "wr_n"], "bdir"),
              gate("bc1_gate", "Nor", ["ay_n", "a0"], "bc1")], x1 + 5, y)


def video_section(b, x, y):
    b.row([(chip("vdp", "TMS9918A", ["mode", "csr_n", "csw_n", "reset_n"], ["d", "int_n"],
                 {"mode": "a0", "csr_n": "csr_n", "csw_n": "csw_n", "reset_n": "reset_n", "d": "data",
                  "int_n": "int_n"}), 0)], x, y)


def sound_section(b, x, y):
    local("sound")
    half = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 1, "R"), "nq": (5, 3, "R")}
    x1 = b.row([(Part("half", 'TFlipFlop(initial: "0")', (5, 4), {**half, "t": (0, 1, "L")},
                      {"t": "one", "clk": "clk", "q": "ay_clk"}, "", ["q"]), 0)], x, y)
    b.row([(chip("psg", "ay-3-8910", ["bdir", "bc1", "a8", "reset_n", "clk", "bc2", "a9_n"], ["da", "ioa", "iob", "aout"],
                 {"bdir": "bdir", "bc1": "bc1", "reset_n": "reset_n", "clk": "ay_clk", "bc2": "one", "da": "data",
                  "ioa": "sticks", "aout": "sound"}), 0),
           (Part("speaker", 'Chip(name: "speaker", params: { "bits": "10" })', (7, 2), {"in": (0, 1, "L")},
                 {"in": "sound"}), 9)], x1 + 5, y)


def controls_section(b, x, y):
    local("stick_left", "stick_right", "stick_fire")
    x1 = b.column([key(n, f"{n}_on", c) for n, c in (("left", "yellow"), ("right", "yellow"), ("fire", "red"))], x, y)
    x1 = b.row([(chip("stick", "joystick", [], ["up", "down", "left", "right", "fire"],
                      {"left": "joy_left", "right": "joy_right", "fire": "joy_fire"},
                      ["left", "right", "fire"], params={"kind": "digital_high"}), 0)], x1 + 5, y)
    x1 = b.column([gate(f"{n}_gate", "Or", [f"joy_{n}", f"{n}_on"], f"go_{n}") for n in ("left", "right", "fire")],
                  x1 + 5, y)
    x1 = b.row([(constant("no_more", "0", "none"), 12)], x1 + 5, y)
    b.row([(tap("stick_join", "sticks", [("go_left", 1), ("go_right", 1), ("go_fire", 1), ("none", 5)], merge=True), 0)],
          x1 - 6, y)


def build_circuit():
    b = Board()
    b.sections([
        [("Processor", processor_section), ("Memory", memory_section)],
        [("Ports", ports_section), ("Picture", video_section), ("Sound", sound_section)],
        [("Joystick, and buttons that do the same", controls_section)],
    ])
    return b


HEADER = """\
// The Sprite-80: a small home computer of our own, with a Z80, a TMS9918A
// for the picture and an AY-3-8910 for the sound, playing a game, Rockfall.
// Generated by build.py; the ROM is in rom.asm.
//
// Run it in real time with Sound on, and play in the joystick's window: the
// arrow keys move, and Z fires. The buttons on the front panel (P) do the
// same with the Interact tool.
//
// Each section has a frame. Signals are tunnels: the stubs labelled with
// their names.
Circuit(
    format_version: 5,
    name: "sprite80",
    description: "Sprite-80: a Z80 home computer with a TMS9918A and an AY-3-8910, and a game",
"""

FOOTER = """\
    panel: (
        color: "#30343c",
        parts: {
            "left_key": (pos: (3, 6), label: "LEFT"),
            "right_key": (pos: (9, 6), label: "RIGHT"),
            "fire_key": (pos: (18, 6), label: "FIRE"),
            "reset_key": (pos: (28, 6), label: "RESET", key: "R", pad: Start),
        },
        drawings: [
            (shape: Text(text: "SPRITE-80", size: 2.2), pos: (3, 1), color: "#f0c040"),
        ],
        show_keys: true,
    ),
    tests: [
        Script(
            name: "the buttons and the video processor reach the processor",
            steps: [
                Run("60ms"),
                Until(name: "int_n", value: "0", within: "17ms"),
                Until(name: "int_n", value: "1", within: "100us"),
                Set({ "right_key": "1", "fire_key": "1" }),
                Until(name: "sticks", value: "6", within: "1us"),
                Until(name: "bc1", value: "1", within: "20ms"),
            ],
        ),
    ],
"""


def main():
    size = build_rom()
    board = build_circuit()
    with open(os.path.join(HERE, "sprite80.ron"), "w") as f:
        f.write(colored(HEADER + board.ron() + "\n" + FOOTER + ")\n", "sprite80"))
    print(f"{size} bytes of ROM, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
