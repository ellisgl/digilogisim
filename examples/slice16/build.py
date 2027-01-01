#!/usr/bin/env python3
"""Builds SLICE-16, a 16-bit computer made of the Am2900 family's bit
slices.

Writes slice16.ron (the circuit); microcode.hex, map.hex and vectors.hex
(the control ROMs, assembled from microcode.txt by microasm.py); and
memory.hex (what the memory starts with, assembled from program.s by
asm.py). Run it again after changing the microcode or the program.

* Data: four Am2901s hold sixteen registers of 16 bits and Q, and do the
  arithmetic. An Am2902 looks ahead for their carries. Their D inputs are
  the D bus, from a multiplexer; their Y outputs go to everything that is
  written. The program counter and the stack pointer are registers 15 and
  14.
* Shifts: RAM0 of the lowest slice and Q3 of the highest are joined, so that
  B and Q shift as one number of 32 bits either way. What goes in at the
  top of a shift down is picked from 0, C, the sign and the carry out. A
  pull-down gives a 0 at the bottom of a shift up.
* Flags: an Am2920 holds N, Z, C and V.
* Microprogram: an Am2910 makes the address of the next microword. The ROM's
  word goes into the pipeline register as the clock rises, so one microword
  is fetched while the last is carried out. The Am2910 takes an address
  from one of three places, which it turns on itself: the microword, the
  map ROM (by the instruction's opcode) or the vector ROM (by the key that
  is down on the front panel).
* Conditions: an Am2922 picks one for the Am2910. It has a register of its
  own for which, loaded along with the pipeline register.
* Memory: 32K words at 0000-7FFF, and the 6850 of the terminal above it. The
  6850's E is high in the second half of a cycle, when all is settled.
* Front panel: the microcode does all the work. A register takes in the
  keys, and an encoder gives the number of the one that is down.
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path[:0] = [HERE, os.path.dirname(HERE)]

from asm import Program  # noqa: E402
from microasm import FIELDS, KEYS, WIDTH, Microcode  # noqa: E402
from schematic import (  # noqa: E402
    WIDTHS, Board, Part, constant, gate, inverter, key, local, register, source, tap,
)
from wire_colors import colored  # noqa: E402

UADDR = 9  # address bits of the microcode ROM
WORDS = 1 << 15  # of memory

WIDTHS.update({name: width for name, width in FIELDS})
WIDTHS.update({
    "word": WIDTH, "micro": WIDTH, "useq": 12, "map_word": 12, "vector_word": 12, "ram_word": 16, "uaddr": UADDR, "target": 12, "opcode": 8, "vector": 5, "code": 3,
    "op_rest": 7, "alu_i": 9, "ra": 4, "rb": 4, "ir_d": 4, "ir_s": 4, "ir_word": 16, "y": 16, "dbus": 16, "mem": 16,
    "mar_addr": 16, "ram_addr": 15, "sw": 16, "disp": 16, "short": 16, "shown": 16, "sign8": 8, "ones8": 8,
    "zero8": 8, "nothing8": 8, "disp_low": 8, "zero12": 12, "zero4": 4, "keys_in": 7, "keys": 7, "serial_d": 8, "serial_word": 16, "y_low": 8,
    "flag_lamps": 5,
    **{f"y_{i}": 4 for i in range(4)}, **{f"d_{i}": 4 for i in range(4)},
})


def pins_of(size, left, right=(), bottom=()):
    """Where the editor puts a part's pins: in the middle of each side, two
    apart. An empty name is a pin that is not used."""
    (w, h), pins = size, {}
    for names, x, side in ((left, 0, "L"), (right, w, "R")):
        top = (h - 2 * len(names)) // 2 + 1
        pins.update({n: (x, top + 2 * i, side) for i, n in enumerate(names) if n})
    pins.update({n: (w * (i + 1) // (len(bottom) + 1), h, "B") for i, n in enumerate(bottom) if n})
    return pins


def chip(name, kind, size, left, right, conns, params=""):
    pins = pins_of(size, left.split(), right.split())
    named = [p for p in right.split() if p in conns]
    return Part(name, f'Chip(name: "{kind}"{params})', size, pins, conns, "", named)


def mux(name, inputs, sel, out):
    """A multiplexer of 2 or 4 inputs."""
    n, w = len(inputs), WIDTHS.get(out, 1)
    size = (5, 2 * n)
    pins = pins_of(size, [f"in{i}" for i in range(n)], ["out"], ["sel"])
    conns = {f"in{i}": s for i, s in enumerate(inputs)}
    return Part(name, f"Mux(width: {w}, select: {n // 2})", size, pins, {**conns, "out": out, "sel": sel}, "",
                ["out"])


def tristate(name, a, en, y, named=False):
    pins = {"in": (0, 1, "L"), "out": (3, 1, "R"), "en": (1, 2, "B")}
    return Part(name, f"TriState(width: {WIDTHS.get(y, 1)})", (3, 2), pins, {"in": a, "en": en, "out": y}, "",
                ["out"] if named else [])


def rom(name, addr, data, image):
    pins = pins_of((6, 4), ["addr"], ["data"])
    kind = f'Rom(addr_width: {WIDTHS[addr]}, data_width: {WIDTHS[data]}, image: "{image}")'
    return Part(name, kind, (6, 4), pins, {"addr": addr, "data": data}, "", ["data"])


def clock_section(b, x, y):
    b.column([source("clock", 'Clock(frequency: "1MHz")', "clk"), key("reset", "reset", "white"),
              inverter("reset_inv", "reset", "reset_n")], x, y)


def sequencer_section(b, x, y):
    local("useq")
    sequencer = chip("sequencer", "am2910", (11, 16), "i cc_n ccen_n rld_n ci oe_n cp d", "y full_n pl_n map_n vect_n",
                     {"i": "seq", "cc_n": "cc_n", "ccen_n": "zero", "rld_n": "one", "ci": "one", "oe_n": "zero",
                      "cp": "clk", "d": "target", "y": "useq", "pl_n": "pl_n", "map_n": "map_n", "vect_n": "vect_n"})
    x1 = b.row([(sequencer, 0), (tap("useq_tap", "useq", [("uaddr", UADDR), ("", 12 - UADDR)]), 3)], x, y)
    # Where it takes an address from.
    x2 = b.column([inverter("pl_inv", "pl_n", "pl"), inverter("map_inv", "map_n", "map"),
                   inverter("vect_inv", "vect_n", "vect")], x1 + 4, y)
    local("map_word", "vector_word")
    b.row([(rom("map_rom", "opcode", "map_word", "map.hex"), 0), (tristate("map_buffer", "map_word", "map", "target"), 1)],
          x2 + 4, y)
    b.row([(rom("vector_rom", "vector", "vector_word", "vectors.hex"), 0),
           (tristate("vector_buffer", "vector_word", "vect", "target"), 1)], x2 + 4, y + 10)
    b.row([(tristate("next_buffer", "next", "pl", "target"), 0)], x2 + 23, y + 21)


def microcode_section(b, x, y):
    local("word")
    pipeline = Part("pipeline", f'Register(width: {WIDTH}, initial: "0")', (5, 4),
                    {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 2, "R"), "clr": (3, 4, "B")},
                    {"d": "word", "clk": "clk", "q": "micro", "clr": "reset"}, "", ["q"])
    x = b.row([(rom("microcode", "uaddr", "word", "microcode.hex"), 0), (pipeline, 0)], x, y)
    # The Am2922 has its own register for these.
    b.row([(tap("cond_tap", "word", [("", 16), ("cond_a", 1), ("cond_b", 1), ("cond_c", 1), ("cond_pol", 1),
                                     ("", WIDTH - 20)]), 0)], x - 25, y + 14)
    names = [n for n, _ in FIELDS]
    split = names.index("a")
    first = [("next", 12), ("seq", 4), ("", 4), ("src0", 1), ("src1", 1), ("op_rest", 7)]
    first.append(("", WIDTH - sum(w for _, w in first)))
    low = sum(w for _, w in FIELDS[:split])
    middle = names.index("flags")
    second = [("", low)] + FIELDS[split:middle]
    second.append(("", WIDTH - sum(w for _, w in second)))
    third = [("", sum(w for _, w in FIELDS[:middle]))] + FIELDS[middle:]
    b.row([(tap("micro_sequence", "micro", first), 0), (tap("micro_data", "micro", second), 0),
               (tap("micro_loads", "micro", third), 0)], x + 5, y)


def condition_section(b, x, y):
    # In the order of the chip's pins.
    left = "D0 ~ME ~RE A C B CP ~CLR POL D7 D6 D5 D4 ~OE D3 D2 D1"
    conns = {"D0": "n", "D1": "z", "D2": "c", "D3": "v", "D4": "lt", "D5": "key", "D6": "attn", "D7": "one",
             "A": "cond_a", "B": "cond_b", "C": "cond_c", "POL": "cond_pol", "~ME": "zero", "~RE": "zero",
             "~OE": "zero", "~CLR": "reset_n", "CP": "clk", "Y": "cc_n"}
    b.row([(chip("conditions", "am2922", (8, 34), left, "Y", conns), 0)], x + 24, y)
    b.column([gate("less_gate", "Xor", ["n", "v"], "lt"), inverter("run_inv", "run", "not_run"),
              gate("attention_gate", "Or", ["key", "not_run"], "attn")], x, y)


def instruction_section(b, x, y):
    x1 = b.row([(register("instruction", "mem", "clk", "ir_word", en="ir"), 0),
                (tap("ir_tap", "ir_word", [("ir_s", 4), ("ir_d", 4), ("opcode", 8)]), 1)], x, y)
    x2 = b.column([mux("a_mux", ["a", "ir_s", "ir_d", "zero4"], "a_sel", "ra")], x1 + 4, y)
    b.row([(constant("zero4_value", "0", "zero4"), 0)], x + 8, y + 11)
    b.column([mux("b_mux", ["b", "ir_d"], "b_sel", "rb")], x2 + 4, y)


def alu_section(b, x, y):
    left, right = "a b i d cn oe_n cp", "ram0 ram3 q0 q3 y f3 f_zero cn4 ovr p_n g_n"
    # RAM0 of the first and Q3 of the last are one wire, and so are the ends
    # of each to its neighbor's.
    rams = ["link", "ram_4", "ram_8", "ram_12", "ram_top"]
    qs = ["q_low", "q_4", "q_8", "q_12", "link"]
    carries = ["carry_in", "carry_4", "carry_8", "carry_12"]
    row = []
    for i in range(4):
        conns = {"a": "ra", "b": "rb", "i": "alu_i", "d": f"d_{i}", "cn": carries[i], "oe_n": "zero", "cp": "clk",
                 "ram0": rams[i], "ram3": rams[i + 1], "q0": qs[i], "q3": qs[i + 1], "y": f"y_{i}", "f_zero": "f_zero"}
        if i < 3:
            conns.update({"p_n": f"p{i}_n", "g_n": f"g{i}_n"})
        else:
            conns.update({"f3": "sign", "cn4": "carry", "ovr": "overflow"})
        part = chip(f"slice{i}", "am2901", (10, 22), left, right, conns)
        # What several slices drive is on none of their own nets.
        own = {"ram3", "q3", "y", "f3", "cn4", "ovr", "p_n", "g_n"}
        part.named &= own
        if i == 3:
            part.named.discard("q3")
        row.append((part, 0))
    b.row(row, x, y)
    y += 28
    ahead = chip("look_ahead", "am2902", (9, 18), "~G1 ~P1 ~G0 ~P0 ~G3 ~P3 Cn ~G2 ~P2", "~P Cn+z ~G Cn+y Cn+x",
                 {**{f"~{p.upper()}{i}": f"{p}{i}_n" for p in "gp" for i in range(3)}, "Cn": "carry_in",
                  "Cn+x": "carry_4", "Cn+y": "carry_8", "Cn+z": "carry_12"})
    x1 = b.row([(tap("d_tap", "dbus", [(f"d_{i}", 4) for i in range(4)]), 0),
                (tap("y_join", "y", [(f"y_{i}", 4) for i in range(4)], merge=True), 0), (ahead, 0)], x, y)
    x2 = b.column([source("zero_pull", "PullUp()", "f_zero"), mux("carry_mux", ["zero", "one", "c", "zero"], "cn", "carry_in")],
                  x1 + 4, y)
    # In a multiplication, I1 is 1 where Q0 is 0: the operands are then zero
    # and B in place of A and B.
    local("skip", "src1_now", "not_q0")
    b.row([(inverter("q0_inv", "q_low", "not_q0"), 0), (gate("skip_gate", "And", ["not_q0", "mul"], "skip"), 0),
                (gate("src1_gate", "Or", ["skip", "src1"], "src1_now"), 1),
                (tap("i_join", "alu_i", [("src0", 1), ("src1_now", 1), ("op_rest", 7)], merge=True), -2)],
               x2 + 4, y + 2)


def shift_section(b, x, y):
    local("shift_in", "shift_down", "not_up", "op_down")
    x1 = b.row([(tap("shift_tap", "op_rest", [("", 5), ("up", 1), ("shifts", 1)]), 0),
                (inverter("up_inv", "up", "not_up"), 0),
                (gate("down_gate", "And", ["not_up", "shifts"], "down"), 0)], x, y)
    x2 = b.row([(mux("shift_mux", ["zero", "c", "sign", "carry"], "shift", "shift_in"), 0),
                (tristate("shift_buffer", "shift_in", "down", "ram_top"), 3)], x1 + 4, y)
    b.column([source("q_pull", "PullDown()", "q_low")], x2 + 4, y)


def flags_section(b, x, y):
    local("c_next", "v_next", "shifted_out", "flag0", "flag1", "flags_en_n")
    x1 = b.row([(mux("shifted_mux", ["link", "ram_top"], "up", "shifted_out"), 1),
                (mux("c_mux", ["c", "carry", "shifted_out", "c"], "flags", "c_next"), 0)], x, y)
    b.row([(mux("v_mux", ["v", "overflow", "v", "v"], "flags", "v_next"), 0)], x + 18, y + 14)
    b.row([(tap("flags_tap", "flags", [("flag0", 1), ("flag1", 1)]), 0),
           (gate("flags_gate", "Nor", ["flag0", "flag1"], "flags_en_n"), 2)], x, y + 28)
    conns = {"~CLR": "reset_n", "D0": "sign", "D1": "f_zero", "D2": "c_next", "D3": "v_next", "CP": "clk",
             "D4": "zero", "D5": "zero", "D6": "zero", "D7": "zero", "~OE": "zero", "~E": "flags_en_n",
             "Y0": "n", "Y1": "z", "Y2": "c", "Y3": "v"}
    b.row([(chip("flag_register", "am2920", (8, 24), "~CLR D0 D1 D2 D3 CP D4 D5 D6 D7 ~OE ~E", "Y0 Y1 Y2 Y3 Y4 Y5 Y6 Y7",
                 conns), 0)], x1 + 6, y)


def data_section(b, x, y):
    local("neg", "sign8", "zero8", "ones8")
    # The displacement with its sign, and the instruction's low four bits.
    b.column([constant("zero8", "0", "zero8"), constant("ones8", "0xff", "ones8")], x, y, gap=0)
    x1 = b.row([(mux("sign_mux", ["zero8", "ones8"], "disp_sign", "sign8"), -1),
                (tap("disp_join", "disp", [("disp_low", 8), ("sign8", 8)], merge=True), 0)], x + 6, y)
    b.row([(tap("disp_tap", "ir_word", [("disp_low", 8), ("", 8)]), 0),
           (tap("sign_tap", "ir_word", [("", 7), ("disp_sign", 1), ("", 8)]), 0)], x, y + 14)
    b.row([(tap("short_join", "short", [("ir_s", 4), ("zero12", 12)], merge=True), 0)], x1 + 5, y + 14)
    b.row([(constant("zero12_value", "0", "zero12"), 0)], x1 + 5, y + 24)
    b.row([(mux("d_mux", ["mem", "sw", "disp", "short"], "d_sel", "dbus"), 0)], x1 + 24, y)


def memory_section(b, x, y):
    x1 = b.row([(register("address", "y", "clk", "mar_addr", en="mar"), 0),
                (tap("address_tap", "mar_addr", [("ram_addr", 15), ("io", 1)]), 0)], x, y)
    x2 = b.column([inverter("io_inv", "io", "ram_sel"), gate("ram_write_gate", "And", ["write", "ram_sel"], "ram_we")],
                  x1 + 5, y)
    ram = Part("memory", 'Ram(addr_width: 15, data_width: 16, image: "memory.hex")', (5, 6),
               {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B")},
               {"addr": "ram_addr", "d": "y", "clk": "clk", "q": "ram_word", "we": "ram_we"}, "", ["q"])
    local("ram_word")
    b.row([(ram, 0), (mux("memory_mux", ["ram_word", "serial_word"], "io", "mem"), 2)], x2 + 5, y)


def serial_section(b, x, y):
    local("idle", "y_low")
    # E falls a gate after the clock rises, and what says whether to read or
    # write goes on for one more, as a 6850 needs.
    b.row([(gate("idle_gate", "Nor", ["read", "write"], "idle"), 0)], x, y + 8)
    b.row([(gate("strobe_gate", "Nor", ["clk", "ram_sel", "idle"], "strobe"), 0)], x + 14, y)
    b.row([(tap("register_tap", "mar_addr", [("reg_sel", 1), ("", 15)]), 0)], x, y + 15)
    b.row([(inverter("write_inv", "write", "not_write"), 0)], x + 18, y + 13)
    b.row([(gate("serial_write_gate", "And", ["io", "write"], "serial_we"), 0)], x + 18, y + 17)
    x += 40
    acia = chip("serial_chip", "6850", (9, 18), "rs rw rxd cts_n e cs0 cs1 cs2_n dcd_n", "d irq_n txd rts_n",
                {"rs": "reg_sel", "rw": "not_write", "rxd": "from_term", "e": "strobe", "cs0": "io", "d": "serial_d",
                 "txd": "to_term"}, ', params: { "clock": "153.6kHz" }')
    acia.named.discard("d")
    terminal = Part("terminal", 'Chip(name: "serial", params: { "baud": "9600" })', (8, 2),
                    {"rx": (0, 1, "L"), "tx": (8, 1, "R")}, {"rx": "to_term", "tx": "from_term"}, "", ["tx"])
    x1 = b.row([(acia, 0)], x, y)
    b.row([(terminal, 0)], x1 + 4, y + 16)
    # Between the bus of the 6850 and the memory's.
    b.row([(tap("y_tap", "y", [("y_low", 8), ("", 8)]), -2),
           (tristate("serial_out", "y_low", "serial_we", "serial_d"), 0)], x1 + 4, y + 2)
    x2 = x1 + 36
    b.row([(source("serial_pull", "PullUp(width: 8)", "serial_d"), 0)], x1 + 4, y + 9)
    b.row([(tap("serial_join", "serial_word", [("serial_d", 8), ("nothing8", 8)], merge=True), 0)], x2, y)
    b.row([(constant("nothing8_value", "0", "nothing8"), 0)], x2, y + 13)


def keys_section(b, x, y):
    local("keys_in", "keys", "code", *[f"{k}_down" for k in KEYS])
    for i, k in enumerate(KEYS):
        b.add(key(k, f"key_{k}", "red" if k in ("run", "stop") else "white"), x + 18 * (i // 4), y + 2 + 7 * (i % 4))
    encoder = Part("key_number", "Encoder(select: 3)", (6, 16), pins_of((6, 16), [f"in{i}" for i in range(8)],
                                                                       ["out", "valid"]),
                   {**{f"in{i}": f"{k}_down" for i, k in enumerate(KEYS)}, "in7": "zero", "out": "code",
                    "valid": "key"}, "", ["out", "valid"])
    b.row([(tap("keys_join", "keys_in", [(f"key_{k}", 1) for k in KEYS], merge=True), 0),
           (register("key_register", "keys_in", "clk", "keys"), -2),
           (tap("keys_tap", "keys", [(f"{k}_down", 1) for k in KEYS]), 1), (encoder, 1),
           (tap("vector_join", "vector", [("code", 3), ("key", 1), ("run", 1)], merge=True), 5)], x + 38, y)


def panel_section(b, x, y):
    switches = Part("switches", 'Input(width: 16, initial: "0")', (48, 4), {"out": (48, 2, "R")}, {"out": "sw"},
                    ", style: Toggle, spacing: 1.0", ["out"])
    b.row([(switches, 0)], x, y)
    run = Part("run_flop", 'JkFlipFlop(initial: "0")', (5, 6), pins_of((5, 6), ["j", "k", "clk"], ["q", "nq"]),
               {"j": "set_run", "k": "clr_run", "clk": "clk", "q": "run"}, "", ["q"])
    b.row([(run, 0), (register("display", "y", "clk", "shown", en="show"), 0)], x, y + 9)


def lamps_section(b, x, y):
    local("flag_lamps")

    def lamps(name, bits, signal, color):
        params = f'{{ "cols": "{bits}", "order": "msb", "size": "3", "color": "{color}" }}'
        return Part(name, f'Chip(name: "led_matrix", params: {params})', (3 * bits + 3, 4), {"in": (0, 2, "L")},
                    {"in": signal})

    b.column([lamps("address_lamps", 16, "mar_addr", "red"), lamps("data_lamps", 16, "mem", "red"),
              lamps("display_lamps", 16, "shown", "green")], x, y)
    x += 72
    b.column([lamps("micro_lamps", UADDR, "uaddr", "yellow")], x, y)
    b.row([(tap("flags_join", "flag_lamps", [("v", 1), ("c", 1), ("z", 1), ("n", 1), ("run", 1)], merge=True), 0),
           (lamps("flag_lamps", 5, "flag_lamps", "red"), -3)], x, y + 9)


def build_circuit():
    b = Board()
    b.sections([
        [("Clock and reset", clock_section), ("Microprogram: the next address", sequencer_section),
         ("Microcode and its pipeline register", microcode_section), ("Conditions", condition_section)],
        [("Data: four slices", alu_section), ("Shifts", shift_section), ("Flags", flags_section)],
        [("Instruction, and the registers it names", instruction_section), ("The D bus", data_section),
         ("Memory", memory_section)],
        [("Terminal", serial_section), ("Front panel: switches, RUN and display", panel_section)],
        [("Front panel: keys", keys_section), ("Front panel: lamps", lamps_section)],
    ])
    return b


def build_panel():
    parts, drawings = [], []

    def text(s, x, y, size=1.0):
        """`s` with its middle near x."""
        left = round(x - len(s) * size * 0.27)
        drawings.append(f'(shape: Text(text: "{s}", size: {size}), pos: ({left}, {y}), color: "#e8e8e8"),')

    left = 3
    lamp = left + 3
    text("SLICE-16", left + 6, 1, 2.0)
    for name, label, y in [("address", "ADDRESS", 6), ("data", "DATA", 12), ("display", "DISPLAY", 18)]:
        drawings.append(f'(shape: Text(text: "{label}", size: 1.0), pos: ({left + 1}, {y - 1}), color: "#e8e8e8"),')
        parts.append(f'"{name}_lamps": (pos: ({left}, {y}), label: ""),')
    drawings.append(f'(shape: Text(text: "MICROCODE", size: 1.0), pos: ({left + 1}, 23), color: "#e8e8e8"),')
    parts.append(f'"micro_lamps": (pos: ({left}, 24), label: ""),')
    parts.append(f'"flag_lamps": (pos: ({left + 33}, 24), label: ""),')
    for i, n in enumerate(["RUN", "N", "Z", "C", "V"]):
        text(n, lamp + 33 + 3 * i, 23, 0.9)
    for i in range(16):
        text(str(15 - i), lamp + 3 * i, 30, 0.9)
    parts.append(f'"switches": (pos: ({left + 2}, 31), label: ""),')
    columns = [("run", "RUN", "stop", "STOP"), ("step", "STEP", None, None),
               ("examine", "EXAMINE", "examine_next", "EXAMINE NEXT"),
               ("deposit", "DEPOSIT", "deposit_next", "DEPOSIT NEXT"), ("reset", "RESET", None, None)]
    for i, (up, up_text, down, down_text) in enumerate(columns):
        x = left + 5 + 10 * i
        parts.append(f'"{up}_key": (pos: ({x}, 40), label: "{up_text}", label_at: Above),')
        if down:
            parts.append(f'"{down}_key": (pos: ({x}, 45), label: "{down_text}"),')
    lines = ["    panel: (", '        color: "#2b3a4a",', "        parts: {"]
    lines += [f"            {p}" for p in parts] + ["        },", "        drawings: ["]
    lines += [f"            {d}" for d in drawings] + ["        ],", "    ),"]
    return "\n".join(lines) + "\n"


HEADER = """\
// SLICE-16: a 16-bit computer with a processor made of the Am2900 family's
// bit slices, its microcode in ROM. Generated by build.py, which describes
// the design; the microcode is in microcode.txt, and the programs in its
// memory are in program.s.
//
// Press P for the front panel and use the Interact tool. The machine comes
// on stopped at 0000. Press RUN, and it prints the prime numbers below 1000
// in the terminal and counts them on the display lamps.
//
//   RUN, STOP      starts and stops the processor.
//   STEP           carries out one instruction.
//   EXAMINE        goes to the address on the switches, and shows the word
//                  there on the data lamps.
//   EXAMINE NEXT   goes to the next address.
//   DEPOSIT        writes the switches at this address.
//   DEPOSIT NEXT   goes to the next address and writes there.
//   RESET          stops, and goes back to 0000.
//
// The machine must be stopped for all but STOP and RESET.
//
// Each section of the machine has a frame. Signals are tunnels: the stubs
// labelled with their names.
Circuit(
    format_version: 5,
    name: "slice16",
    description: "16-bit microcoded computer made of Am2901 bit slices, with a front panel and a terminal",
"""


def build_tests():
    def press(k):
        return [f'Set({{ "{k}_key": "1" }})', 'Run("20us")', f'Set({{ "{k}_key": "0" }})', 'Run("40us")']

    def switches(v):
        return [f'Set({{ "switches": "{v:#06x}" }})']

    def at(address, word):
        return [f'Expect({{ "mar_addr": "{address:#06x}", "mem": "{word:#06x}", "run": "0" }})']

    def shows(value, within):
        return [f'Until(name: "shown", value: "{value:#06x}", within: "{within}")']

    def examine(address):
        return switches(address) + press("examine")

    start = ['Run("20us")']
    # MOVQ R1, #7; ADDQ R1, #2; MUL R1, R1; OUT R1; HLT
    keyed = [0x3017, 0x3112, 0x5811, 0x0301, 0x0000]
    key_in = examine(0x700) + switches(keyed[0]) + press("deposit")
    for word in keyed[1:]:
        key_in += switches(word) + press("deposit_next")
    tests = {
        "it comes on stopped at 0000": start + at(0, 0x20E0),
        "examine shows memory": start + examine(0x100) + at(0x100, 0x0200) + press("examine_next") + at(0x101, 0x1010),
        "a program keyed in runs": start + key_in + at(0x704, 0) + examine(0x700) + press("run") + shows(81, "40us")
        + start + at(0x705, 0),
        "step carries out one instruction": start + key_in + examine(0x700) + press("step") + at(0x701, 0x3112)
        + press("step") + at(0x702, 0x5811) + press("step") + press("step") + shows(81, "1us") + at(0x704, 0),
        "it multiplies the switches": start + examine(0x100) + press("run") + switches(0x0C22) + shows(408, "400us")
        + press("stop") + ['Expect({ "run": "0" })'],
        "the processor's own test passes": start + examine(0x200) + press("run") + shows(0x600D, "10ms"),
        "it finds primes, and starts again after a reset": start + press("run") + shows(2, "60ms") + press("reset")
        + at(0, 0x20E0),
    }
    lines = ["    tests: ["]
    for name, steps in tests.items():
        lines += ["        Script(", f'            name: "{name}",', "            steps: ["]
        lines += [f"                {s}," for s in steps] + ["            ],", "        ),"]
    return "\n".join(lines + ["    ],"]) + "\n"


def read(name):
    with open(os.path.join(HERE, name)) as f:
        return f.read()


def write(name, text):
    with open(os.path.join(HERE, name), "w") as f:
        f.write(text)


def main():
    microcode = Microcode(read("microcode.txt"))
    program = Program(read("program.s"), microcode.instructions)
    write("microcode.hex", microcode.listing(1 << UADDR))
    for name, words in [("map.hex", microcode.map()), ("vectors.hex", microcode.vectors())]:
        rows = [" ".join(f"{w:03x}" for w in words[i:i + 16]) for i in range(0, len(words), 16)]
        write(name, "\n".join(rows) + "\n")
    write("memory.hex", program.listing(WORDS))
    board = build_circuit()
    write("slice16.ron", colored(HEADER + board.ron() + "\n" + build_panel() + build_tests() + ")\n", "slice16"))
    print(f"{len(microcode.image)} microwords, {len(program.memory)} words of programs, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
