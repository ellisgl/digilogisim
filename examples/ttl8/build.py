#!/usr/bin/env python3
"""Builds TTL-8, an 8-bit computer made of 7400-series chips.

Writes ttl8.ron (the circuit), microcode0-2.hex (the control ROMs) and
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
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, ".."))

from wire_colors import colored  # noqa: E402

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
#
# The schematic has a frame for each section of the computer: clock,
# registers, ALU, control, program counter, address and memory. A signal
# that goes from one section to another is a tunnel: a short stub at each
# pin it reaches, labelled with its name. Wires stay inside a section,
# and the memories and the address bus go through bus taps.
#
# The geometry is the editor's, in grid units: where each part's pins are,
# so that stubs and bus taps line up with them.

# Chips: width, height, and the pins down the left and the right side, 2
# units apart from y = 1 ("-" leaves a gap).
CHIPS = {
    "7402": (6, 16, "1A 1B 2A 2B 3A 3B 4A 4B", "- - 1Y 2Y 3Y 4Y"),
    "7404": (6, 12, "1A 2A 3A 4A 5A 6A", "1Y 2Y 3Y 4Y 5Y 6Y"),
    "7432": (6, 16, "1A 1B 2A 2B 3A 3B 4A 4B", "- - 1Y 2Y 3Y 4Y"),
    "74138": (8, 16, "- A B C ~G2A ~G2B G1", "~Y7 ~Y6 ~Y5 ~Y4 ~Y3 ~Y2 ~Y1 ~Y0"),
    "74154": (8, 32, "- - - - - ~G1 ~G2 D C B A", " ".join(f"~Y{i}" for i in range(16))),
    "74157": (7, 20, "S 1A 1B 2A 2B 3B 3A 4B 4A ~G", "- - - 1Y 2Y 3Y 4Y"),
    "74161": (9, 18, "~CLR CLK A B C D ENP ~LOAD ENT", "- - QD QC QB QA RCO"),
    "74181": (8, 28, "B0 A0 S3 S2 S1 S0 Cn M B3 A3 B2 A2 B1 A1", "- - - F0 F1 F2 F3 A=B ~P Cn+4 ~G"),
    "74377": (7, 20, "~E 1D 2D 3D 4D CLK 5D 6D 7D 8D", "- 1Q 2Q 3Q 4Q 5Q 6Q 7Q 8Q"),
    "74541": (8, 20, "~OE1 A1 A2 A3 A4 A5 A6 A7 A8 ~OE2", "- Y8 Y7 Y6 Y5 Y4 Y3 Y2 Y1"),
    "74688": (8, 34, "~G " + " ".join(f"P{i} Q{i}" for i in range(8)), "- - - - - - - - ~P=Q"),
}


def chip_geom(chip):
    w, h, left, right = CHIPS[chip]
    pins = {}
    for names, x, side in ((left, 0, "L"), (right, w, "R")):
        for i, n in enumerate(names.split()):
            if n != "-":
                pins[n] = (x, 1 + 2 * i, side)
    return w, h, pins


SOURCE = (3, 2, {"out": (3, 1, "R")})
ROM = (6, 2, {"addr": (0, 1, "L"), "data": (6, 1, "R"), "oe": (3, 2, "B")})
RAM = (5, 6, {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"),
              "we": (1, 6, "B"), "oe": (3, 6, "B")})
SCREEN = (13, 8, {"addr": (0, 1, "L"), "clk": (0, 3, "L"), "d": (0, 5, "L"), "cs": (0, 7, "L"),
                  "vblank": (13, 4, "R"), "we": (6, 8, "B")})
KEYBOARD = (11, 4, {"ack": (0, 2, "L"), "data": (11, 1, "R"), "strobe": (11, 3, "R")})


def fan_geom(fields, merge):
    """A bus tap drawn as a fan: the bus at the top, on the left (on the
    right for a merge, mirrored), a field every 2 units below it."""
    pins = {"bus": (2 if merge else 0, 1, "R" if merge else "L")}
    for i in range(fields):
        pins[f"f{i}"] = (0 if merge else 2, 3 + 2 * i, "L" if merge else "R")
    return 2, 2 * fields + 2, pins


def tunnel_width(label):
    return max(3, -(-(len(label) + 3) // 2))


# Widths of the buses; every other signal is one bit.
WIDTHS = {"addr": 16, "data": 8, "uaddr": 14, "ucode0": 8, "ucode1": 8, "ucode2": 8, "rom_a": 13,
          "rom_q": 8, "ram_a": 15, "ram_q": 8, "scr_a": 10, "kbd_data": 8}
WIDTHS.update({f"addr_nibble{k}": 4 for k in range(4)})

# Signals wired within a section rather than through tunnels.
LOCAL = {"uaddr", "ucode0", "ucode1", "ucode2", "rom_a", "rom_q", "ram_a", "ram_q", "scr_a", "kbd_data",
         "sel_a13", "sel_a14", "sel_a15"}
LOCAL.update(f"r{r}{i}" for r in "ax" for i in range(8))
LOCAL.update(f"{p}{i}" for p in ("rom_q", "ram_q", "kbd") for i in range(8))
LOCAL.update(f"addr_nibble{k}" for k in range(4))
LOCAL.update(f"a{i}" for i in range(16))


def clean(pin):
    return pin.replace("~", "n").replace("=", "eq").replace("+", "p")


class Part:
    def __init__(self, name, kind, geom, conns, extra="", named=()):
        self.name, self.kind, self.conns, self.extra = name, kind, conns, extra
        self.w, self.h, self.pins = geom
        # Pins whose stub is on the signal's own net, which keeps its name.
        self.named = set(named)

    def ext(self, side):
        """How far the part's stubs reach out from its side."""
        if side == "B":
            # A row for each stub below.
            n = sum(1 for pin, net in self.conns.items()
                    if net is not None and net not in LOCAL and self.pins[pin][2] == "B")
            return 2 + 2 * n if n else 0
        reach = 0
        for pin, net in self.conns.items():
            if net is not None and net not in LOCAL and self.pins[pin][2] == side:
                reach = max(reach, 2 + (3 if net in ("vcc", "gnd") else tunnel_width(net)))
        return reach

    def label_room(self):
        return 0 if "label: Hidden" in self.extra else 2


def chip(name, kind, conns):
    return Part(name, f'Chip(name: "{kind}")', chip_geom(kind), conns)


def fan(name, fields, conns, merge, named=()):
    """A bus tap: for a split (bus in, fields out) `conns` names its pins
    `in`, `out0`, `out1`, ...; for a merge (fields in, bus out) `in0`,
    `in1`, ..., `out`. A merge is mirrored, its bus on the right; the
    parts on its nets set which way signals go."""
    bus, field = ("out", "in") if merge else ("in", "out")

    def pin(p):
        return "bus" if p == bus else "f" + p[len(field):]

    conns = {pin(p): n for p, n in conns.items()}
    extra = ", fan: Left, label: Hidden" + (", mirror: true" if merge else "")
    return Part(name, f"Tap(fields: [{', '.join(map(str, fields))}])", fan_geom(len(fields), merge), conns,
                extra, {pin(p) for p in named})


def register(name, d, q, enable):
    conns = {"~E": enable, "CLK": "clk"}
    for i in range(8):
        conns[f"{i + 1}D"] = d[i]
        conns[f"{i + 1}Q"] = q[i]
    return chip(name, "74377", conns)


def buffer(name, a, y, oe1, oe2):
    conns = {"~OE1": oe1, "~OE2": oe2}
    for i in range(8):
        conns[f"A{i + 1}"] = a[i]
        conns[f"Y{i + 1}"] = y[i]
    return chip(name, "74541", conns)


class Board:
    def __init__(self):
        self.nets = {}
        self.parts = []
        self.boxes = []
        self.drawings = []
        self.where = {}
        # Wires drawn by hand: the pin a wire ends at, and its corners.
        self.wires = {}

    def net(self, name, width=None):
        self.nets.setdefault(name, width or WIDTHS.get(name, 1))
        return name

    def add(self, p, x, y):
        """Places `p` with its top left at (x, y), and a stub at each pin
        whose signal comes from another section."""
        pins = {}
        # Stubs below the part go a row lower for each pin further right.
        bottom = sorted((p.pins[pin][0], pin) for pin, n in p.conns.items()
                        if n is not None and n not in LOCAL and p.pins[pin][2] == "B")
        depth = {pin: 2 + 2 * j for j, (_, pin) in enumerate(bottom)}
        for pin, signal in p.conns.items():
            if signal is None:
                continue
            if signal in LOCAL:
                pins[pin] = self.net(signal)
                continue
            px, py, side = p.pins[pin]
            net = signal if pin in p.named else f"{p.name}_{clean(pin)}"
            pins[pin] = self.net(net, WIDTHS.get(signal, 1))
            self.stub(f"{p.name}_{clean(pin)}", signal, net, x + px, y + py, side, depth.get(pin, 0))
        self.parts.append((p.name, p.kind, pins, (x, y), p.extra))
        self.where[p.name] = (x, y)
        self.boxes.append((p.name, x, y - p.label_room(), x + p.w, y + p.h))

    def stub(self, name, signal, net, px, py, side, depth=0):
        if signal in ("vcc", "gnd"):
            kind = f'Constant(value: "{int(signal == "vcc")}")'
            w, turn, extra = 3, {"L": 0, "R": 180, "B": 0}[side], ", label: Hidden"
        else:
            width = WIDTHS.get(signal, 1)
            kind = f'Tunnel(label: "{signal}"' + (f", width: {width})" if width > 1 else ")")
            w, turn, extra = tunnel_width(signal), {"L": 180, "R": 0, "B": 180}[side], ""
        if side == "L":
            x, y, box = px - 2 - w, py - 1, (px - 2 - w, py - 1, px - 2, py + 1)
        elif side == "R":
            x, y, box = px + 2, py - 1, (px + 2, py - 1, px + 2 + w, py + 1)
        else:
            # Below the pin and to its left, its wire turning the corner.
            x, y, box = px - 2 - w, py + depth, (px - 2 - w, py + depth, px - 2, py + depth + 2)
        if turn:
            extra = f", rotation: {turn}" + extra
        self.parts.append((name, kind, {"out" if signal in ("vcc", "gnd") else "p": net}, (x, y), extra))
        self.boxes.append((name, *box))

    def row(self, items, x, y, gap=3):
        """Places parts left to right, each (part, dy) at y + dy; returns the
        right edge."""
        for p, dy in items:
            x += p.ext("L")
            self.add(p, x, y + dy + p.label_room())
            x += p.w + p.ext("R") + gap
        return x - gap

    def column(self, parts, x, y, gap=3):
        """Stacks parts top to bottom, their left edges in line; returns the
        right edge."""
        left = max(p.ext("L") for p in parts)
        for p in parts:
            self.add(p, x + left, y + p.label_room())
            y += p.label_room() + p.h + p.ext("B") + gap
        return x + left + max(p.w + p.ext("R") for p in parts)

    def section(self, title, build, x, y):
        """Builds a section with `build(x, y)` and frames it; returns the
        frame's right and bottom edges."""
        first = len(self.boxes)
        build(x, y + 5)
        boxes = self.boxes[first:]
        x0, y0 = min(b[1] for b in boxes) - 2, min(b[2] for b in boxes) - 2
        x1, y1 = max(b[3] for b in boxes) + 2, max(b[4] for b in boxes) + 2
        self.drawings.append(f'(shape: Text(text: "{title}", size: 1.5), pos: ({x0}, {y0 - 3}))')
        self.drawings.append(f"(shape: Rect(size: ({x1 - x0}, {y1 - y0})), pos: ({x0}, {y0}), color: \"grey\")")
        return x1, y1

    def check(self):
        """Fails if any two parts overlap."""
        boxes = sorted(self.boxes, key=lambda b: b[1])
        for i, a in enumerate(boxes):
            for b in boxes[i + 1 :]:
                if b[1] >= a[3]:
                    break
                if a[2] < b[4] and b[2] < a[4]:
                    raise SystemExit(f"{a[0]} overlaps {b[0]}")

    def ron(self):
        out = ["    nets: {"]
        items = list(self.nets.items())
        for i in range(0, len(items), 6):
            out.append("        " + " ".join(f'"{n}": {w},' for n, w in items[i : i + 6]))
        out.append("    },")
        out.append("    parts: {")
        for name, kind, pins, pos, extra in self.parts:
            pin_text = ", ".join(f'"{p}": "{n}"' for p, n in pins.items())
            out.append(f'        "{name}": (kind: {kind}, pins: {{ {pin_text} }}, pos: {pos}{extra}),')
        out.append("    },")
        out.append("    wires: {")
        for pin, via in self.wires.items():
            out.append(f'        "{pin}": (via: [{", ".join(f"({x}, {y})" for x, y in via)}]),')
        out.append("    },")
        out.append("    drawings: [")
        out.extend(f"        {d}," for d in self.drawings)
        out.append("    ],")
        return "\n".join(out)


def bits(prefix, n):
    return [f"{prefix}{i}" for i in range(n)]


BUS = bits("bus", 8)


def clock_section(b, x, y):
    clock = Part("clock", 'Clock(frequency: "1MHz")', SOURCE, {"out": "clk"})
    button = Part("reset_button", "Button", SOURCE, {"out": "reset"})
    right = b.column([clock, button], x, y, gap=5)
    inv = chip("inv", "7404", {"1A": "clk", "1Y": "nclk", "2A": "reset", "2Y": "nreset"})
    b.row([(inv, 0)], right + 3, y)


def registers_section(b, x, y):
    for k, r in enumerate("ax"):
        reg = register(f"{r}_reg", BUS, bits(f"r{r}", 8), f"n_{r}_in")
        out = buffer(f"{r}_out", bits(f"r{r}", 8), BUS, f"n_{r}_out", "gnd")
        b.row([(reg, 0), (out, 0)], x, y + 26 * k)


def alu_section(b, x, y):
    t = register("t_reg", BUS, bits("rt", 8), "n_t_in")
    breg = register("b_reg", BUS, bits("rb", 8), "n_b_in")
    x = b.column([t, breg], x, y) + 3
    f = bits("f", 8)
    alus = []
    for k, (lo, carry_in, carry_out) in enumerate([(0, "alu_cn", "alu_c4"), (4, "alu_c4", "alu_c8")]):
        conns = {"Cn": carry_in, "M": "alu_m", "Cn+4": carry_out}
        for i in range(4):
            conns[f"A{i}"] = f"rt{lo + i}"
            conns[f"B{i}"] = f"rb{lo + i}"
            conns[f"F{i}"] = f[lo + i]
            conns[f"S{i}"] = f"alu_s{i}"
        alus.append(chip(f"alu{k}", "74181", conns))
    x = b.column(alus, x, y) + 3
    out = buffer("alu_out", f, BUS, "n_alu_out", "gnd")
    conns = {"~G": "gnd", "~P=Q": "alu_nz"}
    for i in range(8):
        conns[f"P{i}"] = f[i]
        conns[f"Q{i}"] = "gnd"
    zero = chip("zero", "74688", conns)
    x = b.column([out, zero], x, y) + 3
    flags_q = ["flag_nz", "flag_nc"] + [None] * 6
    b.column([register("flags", ["alu_nz", "alu_c8"] + ["gnd"] * 6, flags_q, "n_flags_in")], x, y)


def control_section(b, x, y):
    ir = register("ir", BUS, bits("ir", 8), "n_ir_in")
    conns = {"~CLR": "nreset", "CLK": "nclk", "ENP": "vcc", "ENT": "vcc", "~LOAD": "n_step_reset",
             "A": "gnd", "B": "gnd", "C": "gnd", "D": "gnd"}
    conns.update(zip(["QA", "QB", "QC", "QD"], bits("step", 4)))
    x = b.column([ir, chip("step", "74161", conns)], x, y) + 3
    # The microcode address: step, instruction and flags.
    uaddr = bits("step", 4) + bits("ir", 8) + ["flag_nz", "flag_nc"]
    merge = fan("uaddr_merge", [1] * 14, {**{f"in{i}": n for i, n in enumerate(uaddr)}, "out": "uaddr"}, True)
    x = b.row([(merge, 0)], x, y) + 4
    control = [
        ["out0", "out1", "out2", "in0", "in1", "in2", "in3", "n_flags_in"],
        ["alu_s0", "alu_s1", "alu_s2", "alu_s3", "alu_m", "alu_cn", "pc_inc", "n_pc_load"],
        ["addr_mar", "n_step_reset"] + [None] * 6,
    ]
    right = x
    for k in range(3):
        rom = Part(f"microcode{k}", f'Rom(addr_width: 14, data_width: 8, image: "microcode{k}.hex")', ROM,
                   {"addr": "uaddr", "oe": "vcc", "data": f"ucode{k}"})
        split = fan(f"ucode{k}_split", [1] * 8, {"in": f"ucode{k}", **{f"out{i}": n for i, n in enumerate(control[k])}},
                    False)
        right = max(right, b.row([(rom, 0), (split, 2)], x, y + 2 + 22 * k))
    outs = [None, "n_a_out", "n_x_out", "n_alu_out", "n_mem_out", "n_pcl_out", "n_pch_out", None]
    conns = {"A": "out0", "B": "out1", "C": "out2", "G1": "vcc", "~G2A": "gnd", "~G2B": "gnd"}
    conns.update({f"~Y{i}": n for i, n in enumerate(outs)})
    ins = [None, "n_a_in", "n_x_in", "n_t_in", "n_b_in", "n_ir_in", "n_marl_in", "n_marh_in", "n_mem_in"]
    conns2 = {"A": "in0", "B": "in1", "C": "in2", "D": "in3", "~G1": "gnd", "~G2": "gnd"}
    conns2.update({f"~Y{i}": n for i, n in enumerate(ins)})
    b.column([chip("out_decoder", "74138", conns), chip("in_decoder", "74154", conns2)], right + 3, y)


def pc_section(b, x, y):
    pc, mar = bits("pc", 16), bits("mar", 16)
    counters = []
    for k in range(4):
        conns = {"~CLR": "nreset", "CLK": "clk", "ENP": "pc_inc", "ENT": "vcc" if k == 0 else f"pc_rco{k - 1}",
                 "~LOAD": "n_pc_load", "RCO": f"pc_rco{k}" if k < 3 else None}
        for i, (d, q) in enumerate(zip("ABCD", ["QA", "QB", "QC", "QD"])):
            conns[d] = mar[4 * k + i]
            conns[q] = pc[4 * k + i]
        counters.append(chip(f"pc{k}", "74161", conns))
    x = b.column(counters[:2], x, y) + 3
    x = b.column(counters[2:], x, y) + 3
    b.column([buffer("pc_bus_lo", pc[:8], BUS, "n_pcl_out", "gnd"),
              buffer("pc_bus_hi", pc[8:], BUS, "n_pch_out", "gnd")], x, y)


def address_section(b, x, y):
    pc, mar = bits("pc", 16), bits("mar", 16)
    mars = [register("mar_lo", BUS, mar[:8], "n_marl_in"), register("mar_hi", BUS, mar[8:], "n_marh_in")]
    x = b.column(mars, x, y) + 3
    # PC or MAR, through multiplexers, so the two never drive the address
    # at once; each one's four lines join into the 16-bit address bus.
    right = x
    for k in range(4):
        conns = {"S": "addr_mar", "~G": "gnd"}
        for i in range(4):
            n = 4 * k + i
            conns.update({f"{i + 1}A": pc[n], f"{i + 1}B": mar[n], f"{i + 1}Y": f"a{n}"})
        mux = chip(f"addr_mux{k}", "74157", conns)
        nibble = fan(f"addr_nibble{k}_merge", [1] * 4,
                     {**{f"in{i}": f"a{4 * k + i}" for i in range(4)}, "out": f"addr_nibble{k}"}, True)
        right = b.row([(mux, 0), (nibble, 6)], x, y + 24 * k)
    merge = fan("addr_merge", [4] * 4, {**{f"in{k}": f"addr_nibble{k}" for k in range(4)}, "out": "addr"}, True,
                named={"out"})
    b.row([(merge, 0)], right + 6, y + 40)
    # The lowest four lines, drawn beside the merge rather than over the
    # other groups' wires.
    (nx, ny), (mx, my) = b.where["addr_nibble0_merge"], b.where["addr_merge"]
    b.wires["addr_merge.f0"] = [(mx - 1, ny + 1), (mx - 1, my + 3)]


def memory_section(b, x, y):
    # Decoding: A13-A15 pick a device.
    sel = ["n_rom_sel", None, "n_scr_sel", "n_kbd_sel", None, None, None, None]
    conns = {"A": "sel_a13", "B": "sel_a14", "C": "sel_a15", "G1": "vcc", "~G2A": "gnd", "~G2B": "gnd"}
    conns.update({f"~Y{i}": n for i, n in enumerate(sel)})
    top = fan("addr_top", [13, 1, 1, 1], {"in": "addr", "out1": "sel_a13", "out2": "sel_a14", "out3": "sel_a15"},
              False)
    decoder = chip("decoder", "74138", conns)
    # A chip of its own: through one package, the address bus would loop
    # back to its own enable.
    ram_select = chip("ram_select", "7404", {"1A": "sel_a15", "1Y": "nram_sel"})
    right = b.row([(top, 0), (decoder, 0)], x, y + 2)
    b.add(ram_select, b.where["decoder"][0], y + 26)
    gates = chip("gates", "7402", {"1A": "n_mem_in", "1B": "nram_sel", "1Y": "ram_we", "2A": "n_mem_in",
                                   "2B": "n_scr_sel", "2Y": "scr_we"})
    ors = chip("or", "7432", {"1A": "n_mem_out", "1B": "n_kbd_sel", "1Y": "kbd_ack"})
    data = fan("data_merge", [1] * 8, {**{f"in{i}": n for i, n in enumerate(BUS)}, "out": "data"}, True,
               named={"out"})
    x = b.column([gates, ors, data], right + 3, y) + 6

    # The devices, each with its buffer onto the data bus.
    rom = Part("rom", 'Rom(addr_width: 13, data_width: 8, image: "program.hex")', ROM,
               {"addr": "rom_a", "oe": "vcc", "data": "rom_q"})
    split = fan("rom_split", [1] * 8, {"in": "rom_q", **{f"out{i}": f"rom_q{i}" for i in range(8)}}, False)
    b.row([(fan("rom_addr", [13, 3], {"in": "addr", "out0": "rom_a"}, False), 0), (rom, 0), (split, 2),
           (buffer("rom_out", bits("rom_q", 8), BUS, "n_mem_out", "n_rom_sel"), 0)], x, y)

    ram = Part("ram", "Ram(addr_width: 15, data_width: 8)", RAM,
               {"addr": "ram_a", "d": "data", "we": "ram_we", "clk": "clk", "oe": "vcc", "q": "ram_q"})
    split = fan("ram_split", [1] * 8, {"in": "ram_q", **{f"out{i}": f"ram_q{i}" for i in range(8)}}, False)
    # The RAM's buffer is enabled while A15 is high: nram_sel is low.
    b.row([(fan("ram_addr", [15, 1], {"in": "addr", "out0": "ram_a"}, False), 0), (ram, 0), (split, 4),
           (buffer("ram_out", bits("ram_q", 8), BUS, "n_mem_out", "nram_sel"), 2)], x, y + 28)

    screen = Part("screen", 'Chip(name: "text_screen")', SCREEN,
                  {"addr": "scr_a", "clk": "clk", "d": "data", "we": "scr_we", "cs": "vcc"})
    b.row([(fan("screen_addr", [10, 6], {"in": "addr", "out0": "scr_a"}, False), 0), (screen, 0)], x, y + 56)

    keyboard = Part("keyboard", 'Chip(name: "keyboard", params: { "upper": "1" })', KEYBOARD,
                    {"data": "kbd_data", "strobe": "kbd_strobe", "ack": "kbd_ack"})
    split = fan("kbd_split", [1] * 8, {"in": "kbd_data", **{f"out{i}": f"kbd{i}" for i in range(7)}}, False)
    b.row([(keyboard, 0), (split, 2),
           (buffer("kbd_out", bits("kbd", 7) + ["kbd_strobe"], BUS, "n_mem_out", "n_kbd_sel"), 0)], x, y + 76)


def build_circuit():
    b = Board()
    gap = 8
    x, bottom = 0, 0
    for title, build in [("Clock and reset", clock_section), ("Registers A and X", registers_section),
                         ("ALU and flags", alu_section), ("Control: instruction, step and microcode", control_section)]:
        right, low = b.section(title, lambda x, y: build(b, x, y), x, 0)
        x, bottom = right + gap, max(bottom, low)
    x, y = 0, bottom + gap
    for title, build in [("Program counter", pc_section), ("Memory address and the address bus", address_section),
                         ("Memory: ROM, RAM, screen and keyboard", memory_section)]:
        right, _ = b.section(title, lambda x, y: build(b, x, y), x, y)
        x = right + gap
    b.check()
    return b


HEADER = """\
// TTL-8: an 8-bit computer whose CPU is 7400-series chips (74181 ALUs,
// 74161 counters, 74377 registers, 74541 buffers, 74138 / 74154 decoders)
// and microcode ROMs, with RAM, a program ROM, a 40 x 25 text screen and a
// keyboard. Generated by build.py, which describes the design; the
// program is program.s.
//
// Each section of the computer has a frame. Signals going from one
// section to another are tunnels: the stubs labelled with their names.
//
// Run it at "1 s/s (real time)", click the screen and type.
Circuit(
    format_version: 4,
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
    with open(os.path.join(HERE, "ttl8.ron"), "w") as f:
        f.write(colored(HEADER + board.ron() + "\n)\n", "ttl8"))
    chips = sum(1 for p in board.parts if p[1].startswith('Chip(name: "7'))
    print(f"{len(program)} program bytes, {chips} TTL chips")


if __name__ == "__main__":
    sys.exit(main())
