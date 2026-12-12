#!/usr/bin/env python3
"""Builds TTL-8, an 8-bit computer made of 7400-series chips.

Writes computer.ron (the circuit), microcode0-2.hex (the control ROMs) and
program.hex (the program ROM, assembled from program.s) next to this file.
Run it again after changing the microcode or the program.

The CPU
-------
One 8-bit data bus, driven by 74541 tri-state buffers, and a 16-bit
address bus from the program counter or the memory address register.

* A, X: 74377 registers, each with a 74541 onto the bus.
* T, B: 74377 registers feeding the two 74181 ALUs (T is the A input).
  The ALU result goes onto the bus through a 74541; a 74688 tests it for
  zero.
* Flags: a 74377 holding not-zero and not-carry (the 74181's active-low
  carry out), loaded with an ALU result.
* PC: four 74161 counters, counting or loading from the memory address
  register; two 74541s put it on the data bus (for JSR).
* MAR: two 74377s loaded from the data bus.
* Address bus: four 74157 multiplexers pick PC or MAR.
* IR: a 74377.
* Control: a 74161 step counter, clocked on the falling edge, and three
  8-bit microcode ROMs addressed by step, instruction and flags. A 74138
  picks what drives the bus and a 74154 what loads from it.

Registers load on the rising clock edge; the step counter moves on the
falling edge, so each step's control signals settle in the low half.

Memory map (a 74138 decodes A13-A15):
  $0000-$1FFF  program ROM (8 KiB)
  $4000-$43E7  text screen, 40 x 25, write only
  $6000        keyboard: bit 7 set when a key waits, bits 0-6 its code;
               reading takes the key
  $8000-$FFFF  RAM (32 KiB); JSR keeps its return address at $FF00/$FFFF
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# ---- Control word -----------------------------------------------------------

# Bus sources (74138 outputs) and destinations (74154 outputs).
OUT = {"none": 0, "A": 1, "X": 2, "ALU": 3, "MEM": 4, "PCL": 5, "PCH": 6}
IN = {"none": 0, "A": 1, "X": 2, "T": 3, "B": 4, "IR": 5, "MARL": 6, "MARH": 7, "MEM": 8}

# 74181 settings, active-high data: (S3..S0, M, Cn). Cn is an active-low
# carry in.
ALU = {
    "ADD": (0b1001, 0, 1),  # T plus B
    "SUB": (0b0110, 0, 0),  # T minus B
    "INC": (0b0000, 0, 0),  # T plus 1
    "DEC": (0b1111, 0, 1),  # T minus 1
    "AND": (0b1011, 1, 1),
    "ORA": (0b1110, 1, 1),
    "XOR": (0b0110, 1, 1),
    "T": (0b1111, 1, 1),  # pass T
    "B": (0b1010, 1, 1),  # pass B
    "ZERO": (0b0011, 1, 1),
    "ONES": (0b1100, 1, 1),
}


def word(out="none", into="none", alu="T", flags=False, pc_inc=False, pc_load=False, addr_mar=False, reset=False):
    """The 24-bit control word, as stored (active-low bits inverted)."""
    s, m, cn = ALU[alu]
    w = OUT[out] | IN[into] << 3 | (not flags) << 7
    w |= s << 8 | m << 12 | cn << 13 | pc_inc << 14 | (not pc_load) << 15
    w |= addr_mar << 16 | (not reset) << 17
    return w


FETCH = dict(out="MEM", into="IR", pc_inc=True)


def imm(dest):
    return dict(out="MEM", into=dest, pc_inc=True)


ABS = [imm("MARL"), imm("MARH")]
# Indexed: the low byte plus X, within the page.
ABS_X = [imm("T"), dict(out="X", into="B"), dict(out="ALU", alu="ADD", into="MARL"), imm("MARH")]
READ_B = dict(addr_mar=True, out="MEM", into="B")
NOT_TAKEN = [dict(pc_inc=True), dict(pc_inc=True, reset=True)]
JUMP = ABS + [dict(pc_load=True, reset=True)]


def alu_to(dest, op):
    d = dict(out="ALU", alu=op, flags=True, reset=True)
    if dest:
        d["into"] = dest
    return d


# Instructions: name -> (opcode, operand bytes, steps after the fetch). Steps
# may be a function of the flags (z, c).
OPS = {}


def op(name, code, size, steps):
    OPS[name] = (code, size, steps)


op("NOP", 0x00, 0, [dict(reset=True)])
op("LDA#", 0x01, 1, [imm("B"), alu_to("A", "B")])
op("LDA", 0x02, 2, ABS + [READ_B, alu_to("A", "B")])
op("LDA,X", 0x03, 2, ABS_X + [READ_B, alu_to("A", "B")])
op("LDX#", 0x04, 1, [imm("B"), alu_to("X", "B")])
op("LDX", 0x05, 2, ABS + [READ_B, alu_to("X", "B")])
op("STA", 0x06, 2, ABS + [dict(addr_mar=True, out="A", into="MEM", reset=True)])
op("STA,X", 0x07, 2, ABS_X + [dict(addr_mar=True, out="A", into="MEM", reset=True)])
op("STX", 0x08, 2, ABS + [dict(addr_mar=True, out="X", into="MEM", reset=True)])
op("TAX", 0x09, 0, [dict(out="A", into="X", reset=True)])
op("TXA", 0x0A, 0, [dict(out="X", into="A", reset=True)])
op("INX", 0x0B, 0, [dict(out="X", into="T"), alu_to("X", "INC")])
op("DEX", 0x0C, 0, [dict(out="X", into="T"), alu_to("X", "DEC")])
for i, name in enumerate(["ADD", "SUB", "AND", "ORA", "XOR", "CMP"]):
    dest = None if name == "CMP" else "A"
    alu = "SUB" if name == "CMP" else name
    op(name + "#", 0x10 + 2 * i, 1, [dict(out="A", into="T"), imm("B"), alu_to(dest, alu)])
    op(name, 0x11 + 2 * i, 2, [dict(out="A", into="T")] + ABS + [READ_B, alu_to(dest, alu)])
op("CPX#", 0x1C, 1, [dict(out="X", into="T"), imm("B"), alu_to(None, "SUB")])
op("JMP", 0x20, 2, JUMP)
op("JZ", 0x21, 2, lambda z, c: JUMP if z else NOT_TAKEN)
op("JNZ", 0x22, 2, lambda z, c: NOT_TAKEN if z else JUMP)
op("JC", 0x23, 2, lambda z, c: JUMP if c else NOT_TAKEN)
op("JNC", 0x24, 2, lambda z, c: NOT_TAKEN if c else JUMP)
# One level of subroutine: the return address goes to $FFFF (high) and
# $FF00 (low).
op(
    "JSR",
    0x25,
    2,
    [
        imm("T"),
        imm("B"),
        dict(out="ALU", alu="ONES", into="MARH"),
        dict(out="ALU", alu="ONES", into="MARL"),
        dict(addr_mar=True, out="PCH", into="MEM"),
        dict(out="ALU", alu="ZERO", into="MARL"),
        dict(addr_mar=True, out="PCL", into="MEM"),
        dict(out="ALU", alu="T", into="MARL"),
        dict(out="ALU", alu="B", into="MARH"),
        dict(pc_load=True, reset=True),
    ],
)
op(
    "RTS",
    0x26,
    0,
    [
        dict(out="ALU", alu="ONES", into="MARH"),
        dict(out="ALU", alu="ONES", into="MARL"),
        dict(addr_mar=True, out="MEM", into="T"),
        dict(out="ALU", alu="ZERO", into="MARL"),
        dict(addr_mar=True, out="MEM", into="MARL"),
        dict(out="ALU", alu="T", into="MARH"),
        dict(pc_load=True, reset=True),
    ],
)


def microcode():
    """The three ROM images: address = step | opcode << 4 | nz << 12 | nc << 13."""
    by_code = {code: steps for code, _, steps in OPS.values()}
    roms = [[0] * (1 << 14) for _ in range(3)]
    for addr in range(1 << 14):
        step, code = addr & 15, addr >> 4 & 0xFF
        z, c = not (addr >> 12 & 1), not (addr >> 13 & 1)
        steps = by_code.get(code, [dict(reset=True)])
        if callable(steps):
            steps = steps(z, c)
        steps = [FETCH] + steps
        assert len(steps) <= 16
        w = word(**steps[step]) if step < len(steps) else word(reset=True)
        for i in range(3):
            roms[i][addr] = w >> (8 * i) & 0xFF
    return roms


# ---- Assembler --------------------------------------------------------------


def assemble(text):
    """Two passes over program.s. Returns the bytes from address 0."""
    lines = []
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.split(";")[0].strip()
        if line:
            lines.append((n, line))
    consts = {}

    def value(expr, labels, strict):
        expr = expr.strip()
        total = 0
        for sign, term in re.findall(r"([+-]?)\s*([^+-]+)", expr):
            term = term.strip()
            if re.fullmatch(r"'.'", term):
                v = ord(term[1])
            elif term.startswith("$"):
                v = int(term[1:], 16)
            elif term.isdigit():
                v = int(term)
            elif term.startswith("<") or term.startswith(">"):
                v = value(term[1:], labels, strict)
                v = v & 0xFF if term[0] == "<" else v >> 8 & 0xFF
            elif term in consts:
                v = consts[term]
            elif term in labels:
                v = labels[term]
            elif strict:
                raise SystemExit(f"program.s: unknown name {term!r}")
            else:
                v = 0
            total += -v if sign == "-" else v
        return total

    def parse(labels, strict):
        pc = 0
        out = {}
        for n, line in lines:
            m = re.match(r"(\w+):\s*(.*)", line)
            if m:
                labels[m.group(1)] = pc
                line = m.group(2)
                if not line:
                    continue
            m = re.match(r"(\w+)\s*=\s*(.+)", line)
            if m:
                consts[m.group(1)] = value(m.group(2), labels, strict)
                continue
            mnemonic, _, operand = line.partition(" ")
            mnemonic, operand = mnemonic.upper(), operand.strip()
            if mnemonic == ".ORG":
                pc = value(operand, labels, strict)
                continue
            if mnemonic == ".BYTE":
                for part in re.findall(r'"[^"]*"|[^,]+', operand):
                    part = part.strip()
                    data = [ord(ch) for ch in part[1:-1]] if part.startswith('"') else [value(part, labels, strict)]
                    for b in data:
                        out[pc] = b & 0xFF
                        pc += 1
                continue
            if operand.startswith("#"):
                name, operand = mnemonic + "#", operand[1:]
            elif operand.upper().endswith(",X"):
                name, operand = mnemonic + ",X", operand[:-2]
            else:
                name = mnemonic
            if name not in OPS:
                raise SystemExit(f"program.s:{n}: unknown instruction {line!r}")
            code, size, _ = OPS[name]
            v = value(operand, labels, strict) if size else 0
            out[pc] = code
            for i in range(size):
                out[pc + 1 + i] = v >> (8 * i) & 0xFF
            pc += 1 + size
        return out

    labels = {}
    parse(labels, False)
    image = parse(labels, True)
    end = max(image) + 1 if image else 0
    return [image.get(a, 0) for a in range(end)]


def hex_image(words, comment):
    lines = [f"# {comment}"]
    # Runs of one word are written as N*word.
    i = 0
    row = []
    while i < len(words):
        j = i
        while j < len(words) and words[j] == words[i]:
            j += 1
        row.append(f"{j - i}*{words[i]:02x}" if j - i > 3 else " ".join(f"{words[i]:02x}" for _ in range(j - i)))
        i = j
        if len(row) >= 16:
            lines.append(" ".join(row))
            row = []
    if row:
        lines.append(" ".join(row))
    return "\n".join(lines) + "\n"


# ---- Circuit ----------------------------------------------------------------


class Board:
    def __init__(self):
        self.nets = {}
        self.parts = []

    def net(self, name, width=1):
        self.nets.setdefault(name, width)
        return name

    def part(self, name, kind, pins, pos, comment=None):
        for net in pins.values():
            self.net(net)
        self.parts.append((name, kind, pins, pos, comment))

    def chip(self, name, chip, pins, pos, comment=None):
        self.part(name, f'Chip(name: "{chip}")', pins, pos, comment)

    def ron(self):
        out = []
        out.append('    nets: {')
        items = list(self.nets.items())
        for i in range(0, len(items), 8):
            out.append("        " + " ".join(f'"{n}": {w},' for n, w in items[i : i + 8]))
        out.append("    },")
        out.append("    parts: {")
        for name, kind, pins, pos, comment in self.parts:
            if comment:
                out.append("")
                out.append(f"        // {comment}")
            pin_text = ", ".join(f'"{p}": "{n}"' for p, n in pins.items())
            out.append(f'        "{name}": (kind: {kind}, pins: {{ {pin_text} }}, pos: {pos}),')
        out.append("    },")
        return "\n".join(out)


def bits(prefix, n):
    return [f"{prefix}{i}" for i in range(n)]


def build_circuit():
    b = Board()
    for n in bits("bus", 8) + bits("a", 16):
        b.net(n)
    # Buses of the memories and devices, declared first: a net named
    # first in a pin list is one bit wide.
    for n, w in [("rom_a", 13), ("rom_q", 8), ("ram_a", 15), ("ram_q", 8), ("data", 8), ("scr_a", 10),
                 ("kbd_data", 8), ("uaddr", 14), ("ucode0", 8), ("ucode1", 8), ("ucode2", 8), ("addr", 16)]:
        b.net(n, w)
    b.part("vcc", 'Constant(value: "1")', {"out": "vcc"}, (0, 0), "Supplies, clock and reset.")
    b.part("gnd", 'Constant(value: "0")', {"out": "gnd"}, (0, 4))
    b.part("clock", 'Clock(frequency: "1MHz")', {"out": "clk"}, (0, 8))
    b.part("reset_button", "Button", {"out": "reset"}, (0, 14))
    b.chip(
        "inv",
        "7404",
        {"1A": "clk", "1Y": "nclk", "2A": "reset", "2Y": "nreset"},
        (8, 8),
    )

    def register(name, d, q, enable, pos, comment=None):
        pins = {"~E": enable, "CLK": "clk"}
        for i in range(8):
            pins[f"{i + 1}D"] = d[i]
            pins[f"{i + 1}Q"] = q[i]
        b.chip(name, "74377", pins, pos, comment)

    def buffer(name, a, y, oe1, oe2, pos, comment=None):
        pins = {"~OE1": oe1, "~OE2": oe2}
        for i in range(8):
            pins[f"A{i + 1}"] = a[i]
            pins[f"Y{i + 1}"] = y[i]
        b.chip(name, "74541", pins, pos, comment)

    bus = bits("bus", 8)
    # Registers.
    register("a_reg", bus, bits("ra", 8), "n_a_in", (30, 0), "The accumulator and the index register.")
    buffer("a_out", bits("ra", 8), bus, "n_a_out", "gnd", (44, 0))
    register("x_reg", bus, bits("rx", 8), "n_x_in", (30, 12))
    buffer("x_out", bits("rx", 8), bus, "n_x_out", "gnd", (44, 12))

    register("t_reg", bus, bits("rt", 8), "n_t_in", (30, 26), "The ALU: T and B in, the result onto the bus.")
    register("b_reg", bus, bits("rb", 8), "n_b_in", (30, 38))
    f = bits("f", 8)
    for k, (lo, carry_in, carry_out) in enumerate([(0, "alu_cn", "alu_c4"), (4, "alu_c4", "alu_c8")]):
        pins = {"Cn": carry_in, "M": "alu_m", "Cn+4": carry_out}
        for i in range(4):
            pins[f"A{i}"] = f"rt{lo + i}"
            pins[f"B{i}"] = f"rb{lo + i}"
            pins[f"F{i}"] = f[lo + i]
            pins[f"S{i}"] = f"alu_s{i}"
        b.chip(f"alu{k}", "74181", pins, (44, 26 + 14 * k))
    buffer("alu_out", f, bus, "n_alu_out", "gnd", (58, 26))
    pins = {"~G": "gnd", "~P=Q": "alu_nz"}
    for i in range(8):
        pins[f"P{i}"] = f[i]
        pins[f"Q{i}"] = "gnd"
    b.chip("zero", "74688", pins, (58, 40))
    flags_d = ["alu_nz", "alu_c8"] + ["gnd"] * 6
    flags_q = ["flag_nz", "flag_nc"] + [f"flags_q{i}" for i in range(2, 8)]
    register("flags", flags_d, flags_q, "n_flags_in", (72, 40))

    # Program counter.
    pc = bits("pc", 16)
    mar = bits("mar", 16)
    for k in range(4):
        pins = {"~CLR": "nreset", "CLK": "clk", "ENP": "pc_inc", "ENT": "vcc" if k == 0 else f"pc_rco{k - 1}",
                "~LOAD": "n_pc_load", "RCO": f"pc_rco{k}"}
        for i, (d, q) in enumerate(zip("ABCD", ["QA", "QB", "QC", "QD"])):
            pins[d] = mar[4 * k + i]
            pins[q] = pc[4 * k + i]
        b.chip(f"pc{k}", "74161", pins, (2 + 10 * k, 54), "The program counter." if k == 0 else None)
    a = bits("a", 16)
    buffer("pc_bus_lo", pc[:8], bus, "n_pcl_out", "gnd", (26, 68))
    buffer("pc_bus_hi", pc[8:], bus, "n_pch_out", "gnd", (38, 68))

    register("mar_lo", bus, mar[:8], "n_marl_in", (2, 82), "The memory address register.")
    register("mar_hi", bus, mar[8:], "n_marh_in", (14, 82))
    # The address: PC or MAR, through multiplexers, so the two never
    # drive it at once.
    for k in range(4):
        pins = {"S": "addr_mar", "~G": "gnd"}
        for i in range(4):
            n = 4 * k + i
            pins[f"{i + 1}A"] = pc[n]
            pins[f"{i + 1}B"] = mar[n]
            pins[f"{i + 1}Y"] = a[n]
        b.chip(f"addr_mux{k}", "74157", pins, (26 + 12 * k, 82) if k < 2 else (2 + 12 * (k - 2), 96),
               "The address bus: PC or MAR." if k == 0 else None)

    # Control.
    ir = bits("ir", 8)
    register("ir", bus, ir, "n_ir_in", (72, 0), "Control: the instruction, the step and the microcode.")
    step = bits("step", 4)
    pins = {"~CLR": "nreset", "CLK": "nclk", "ENP": "vcc", "ENT": "vcc", "~LOAD": "n_step_reset",
            "A": "gnd", "B": "gnd", "C": "gnd", "D": "gnd", "RCO": "step_rco"}
    for i, q in enumerate(["QA", "QB", "QC", "QD"]):
        pins[q] = step[i]
    b.chip("step", "74161", pins, (72, 12))
    uaddr = step + ir + ["flag_nz", "flag_nc"]
    b.net("uaddr", 14)
    b.part(
        "uaddr_merge",
        f"Merge(fields: [{', '.join(['1'] * 14)}])",
        {**{f"in{i}": n for i, n in enumerate(uaddr)}, "out": "uaddr"},
        (86, 12),
    )
    control = [
        ["out0", "out1", "out2", "in0", "in1", "in2", "in3", "n_flags_in"],
        ["alu_s0", "alu_s1", "alu_s2", "alu_s3", "alu_m", "alu_cn", "pc_inc", "n_pc_load"],
        ["addr_mar", "n_step_reset"] + [f"ucode2_b{i}" for i in range(2, 8)],
    ]
    for k in range(3):
        b.net(f"ucode{k}", 8)
        b.part(
            f"microcode{k}",
            f'Rom(addr_width: 14, data_width: 8, image: "microcode{k}.hex")',
            {"addr": "uaddr", "oe": "vcc", "data": f"ucode{k}"},
            (92, 4 + 12 * k),
        )
        b.part(
            f"ucode{k}_split",
            f"Split(fields: [{', '.join(['1'] * 8)}])",
            {"in": f"ucode{k}", **{f"out{i}": n for i, n in enumerate(control[k])}},
            (104, 4 + 12 * k),
        )
    outs = ["n_none_out", "n_a_out", "n_x_out", "n_alu_out", "n_mem_out", "n_pcl_out", "n_pch_out", "n_out7"]
    pins = {"A": "out0", "B": "out1", "C": "out2", "G1": "vcc", "~G2A": "gnd", "~G2B": "gnd"}
    pins.update({f"~Y{i}": n for i, n in enumerate(outs)})
    b.chip("out_decoder", "74138", pins, (112, 0))
    ins = ["n_none_in", "n_a_in", "n_x_in", "n_t_in", "n_b_in", "n_ir_in", "n_marl_in", "n_marh_in", "n_mem_in"]
    ins += [f"n_in{i}" for i in range(9, 16)]
    pins = {"A": "in0", "B": "in1", "C": "in2", "D": "in3", "~G1": "gnd", "~G2": "gnd"}
    pins.update({f"~Y{i}": n for i, n in enumerate(ins)})
    b.chip("in_decoder", "74154", pins, (112, 12))

    # Memory and devices.
    sel = ["n_rom_sel", "n_sel1", "n_scr_sel", "n_kbd_sel", "n_sel4", "n_sel5", "n_sel6", "n_sel7"]
    pins = {"A": "a13", "B": "a14", "C": "a15", "G1": "vcc", "~G2A": "gnd", "~G2B": "gnd"}
    pins.update({f"~Y{i}": n for i, n in enumerate(sel)})
    b.chip("decoder", "74138", pins, (58, 54), "Memory: address decoding, then each device and its buffer.")
    # A chip of its own: through one package, the address bus would loop
    # back to its own enable.
    b.chip("ram_select", "7404", {"1A": "a15", "1Y": "nram_sel"}, (72, 74))
    b.chip(
        "gates",
        "7402",
        {"1A": "n_mem_in", "1B": "nram_sel", "1Y": "ram_we", "2A": "n_mem_in", "2B": "n_scr_sel", "2Y": "scr_we"},
        (72, 54),
    )
    b.chip("or", "7432", {"1A": "n_mem_out", "1B": "n_kbd_sel", "1Y": "kbd_ack"}, (72, 64))

    def merge(name, nets, out, width, pos):
        b.net(out, width)
        b.part(name, f"Merge(fields: [{', '.join(['1'] * len(nets))}])",
               {**{f"in{i}": n for i, n in enumerate(nets)}, "out": out}, pos)

    def split(name, src, nets, width, pos):
        b.net(src, width)
        b.part(name, f"Split(fields: [{', '.join(['1'] * len(nets))}])",
               {"in": src, **{f"out{i}": n for i, n in enumerate(nets)}}, pos)

    merge("rom_addr", a[:13], "rom_a", 13, (58, 68))
    b.part("rom", 'Rom(addr_width: 13, data_width: 8, image: "program.hex")',
           {"addr": "rom_a", "oe": "vcc", "data": "rom_q"}, (64, 68))
    split("rom_split", "rom_q", bits("rom_q", 8), 8, (76, 68))
    buffer("rom_out", bits("rom_q", 8), bus, "n_mem_out", "n_rom_sel", (82, 68))

    merge("ram_addr", a[:15], "ram_a", 15, (58, 82))
    merge("data_merge", bus, "data", 8, (58, 92))
    b.part("ram", "Ram(addr_width: 15, data_width: 8)",
           {"addr": "ram_a", "d": "data", "we": "ram_we", "clk": "clk", "oe": "vcc", "q": "ram_q"}, (64, 82))
    split("ram_split", "ram_q", bits("ram_q", 8), 8, (76, 82))
    # The RAM's buffer is enabled while A15 is high: nram_sel is low.
    buffer("ram_out", bits("ram_q", 8), bus, "n_mem_out", "nram_sel", (82, 82))

    merge("screen_addr", a[:10], "scr_a", 10, (58, 96))
    b.part("screen", 'Chip(name: "text_screen")',
           {"addr": "scr_a", "clk": "clk", "d": "data", "we": "scr_we", "cs": "vcc"}, (64, 96))

    b.part("keyboard", 'Chip(name: "keyboard", params: { "upper": "1" })',
           {"data": "kbd_data", "strobe": "kbd_strobe", "ack": "kbd_ack"}, (64, 112))
    b.net("kbd_data", 8)
    split("kbd_split", "kbd_data", bits("kbd", 7) + ["kbd_bit7"], 8, (76, 112))
    buffer("kbd_out", bits("kbd", 7) + ["kbd_strobe"], bus, "n_mem_out", "n_kbd_sel", (82, 112))

    merge("addr_merge", a, "addr", 16, (26, 96))
    return b


HEADER = """\
// TTL-8: an 8-bit computer whose CPU is 7400-series chips (74181 ALUs,
// 74161 counters, 74377 registers, 74541 buffers, 74138 / 74154 decoders)
// and microcode ROMs, with RAM, a program ROM, a 40 x 25 text screen and a
// keyboard. Generated by build.py, which describes the design; the
// program is program.s.
//
// Run it at "1 s/s (real time)", click the screen and type.
Circuit(
    format_version: 2,
    name: "ttl8",
    description: "8-bit computer built from 7400-series chips",
"""


def main():
    roms = microcode()
    for k, rom in enumerate(roms):
        with open(os.path.join(HERE, f"microcode{k}.hex"), "w") as f:
            f.write(hex_image(rom, f"TTL-8 microcode ROM {k}, generated by build.py"))
    with open(os.path.join(HERE, "program.s")) as f:
        program = assemble(f.read())
    if len(program) > 0x2000:
        raise SystemExit("program.s does not fit in the 8 KiB ROM")
    with open(os.path.join(HERE, "program.hex"), "w") as f:
        f.write(hex_image(program, "TTL-8 program ROM, assembled from program.s by build.py"))
    board = build_circuit()
    with open(os.path.join(HERE, "computer.ron"), "w") as f:
        f.write(HEADER + board.ron() + "\n)\n")
    chips = sum(1 for p in board.parts if p[1].startswith('Chip(name: "7'))
    print(f"{len(program)} program bytes, {chips} TTL chips")


if __name__ == "__main__":
    sys.exit(main())
