#!/usr/bin/env python3
"""Builds the 8008 board's two images:

- program.bin: the RAM's first bytes, the program. It shows the data
  switches on the hex digits (INP 0, OUT 9) and runs a light along the
  LEDs (OUT 8), keeping the light's pattern in RAM at 0800 so that every
  pass reads and writes memory through H and L.
- decode.bin: the decode PROM. Its address is the byte the processor sent
  at T2 (the cycle's kind in D7 D6, then the high address bits, or for an
  I/O cycle the instruction), bit 8 the T3 window and bit 9 "this cycle
  answers an interrupt"; each data bit enables one thing on the bus.

Run it from anywhere: python3 build.py
"""

from pathlib import Path

# The 8008's own mnemonics, as Intel wrote them.
REGS = "ABCDEHLM"
ALU = ["AD", "AC", "SU", "SB", "ND", "XR", "OR", "CP"]
CONDS = "CZSP"


def encode(op, arg):
    """One instruction's first byte, and how many bytes follow (0 to 2)."""
    if len(op) == 3 and op[0] == "L" and op[1] in REGS and op[2] in REGS:
        return 0xC0 | REGS.index(op[1]) << 3 | REGS.index(op[2]), 0
    if len(op) == 3 and op[0] == "L" and op[2] == "I":
        return 0x06 | REGS.index(op[1]) << 3, 1
    if op[:2] in ("IN", "DC") and len(op) == 3 and op[2] in REGS[1:7]:
        return (0x00 if op[:2] == "IN" else 0x01) | REGS.index(op[2]) << 3, 0
    if op[:2] in ALU and len(op) == 3:
        p = ALU.index(op[:2])
        if op[2] == "I":
            return 0x04 | p << 3, 1
        return 0x80 | p << 3 | REGS.index(op[2]), 0
    simple = {"RLC": 0x02, "RRC": 0x0A, "RAL": 0x12, "RAR": 0x1A, "RET": 0x07, "HLT": 0xFF}
    if op in simple:
        return simple[op], 0
    if op in ("JMP", "CAL"):
        return 0x44 if op == "JMP" else 0x46, 2
    if op[0] in "JC" and op[1] in "TF" and len(op) == 3:
        call = 2 if op[0] == "C" else 0
        true = 0x20 if op[1] == "T" else 0
        return 0x40 | true | CONDS.index(op[2]) << 3 | call, 2
    if op[0] == "R" and op[1] in "TF" and len(op) == 3:
        true = 0x20 if op[1] == "T" else 0
        return 0x03 | true | CONDS.index(op[2]) << 3, 0
    if op == "RST":
        return 0x05 | arg << 3, 0
    if op == "INP":
        return 0x41 | arg << 1, 0
    if op == "OUT":
        return 0x41 | arg << 1, 0
    raise ValueError(op)


PROGRAM = [
    "start",
    ("LHI", 0x08), ("LLI", 0x00),
    ("LMI", 0x01),              # the light starts on LED 0
    "loop",
    ("INP", 0), ("OUT", 9),     # the switches to the hex digits
    ("LHI", 0x08), ("LLI", 0x00),
    ("LAM",), ("OUT", 8),       # the light to the LEDs
    ("RLC",), ("LMA",),         # moved on, and back in memory
    ("CAL", "delay"),
    ("JMP", "loop"),
    "delay",                    # about 0.1 s: 6 x 256 x 16 states of 4 us
    ("LDI", 6),
    "outer",
    ("LCI", 0),
    "inner",
    ("DCC",), ("JFZ", "inner"),
    ("DCD",), ("JFZ", "outer"),
    ("RET",),
]


def assemble(program):
    def size(item):
        return 1 + encode(item[0], item[1] if len(item) > 1 and isinstance(item[1], int) else 0)[1]

    labels, at = {}, 0
    for item in program:
        if isinstance(item, str):
            labels[item] = at
        else:
            at += size(item)
    out = bytearray()
    for item in program:
        if isinstance(item, str):
            continue
        op, *args = item
        arg = args[0] if args else 0
        value = labels[arg] if isinstance(arg, str) else arg
        first, extra = encode(op, value if op in ("RST", "INP", "OUT") else 0)
        out.append(first)
        if extra == 1:
            out.append(value & 0xFF)
        elif extra == 2:
            out += bytes([value & 0xFF, value >> 8 & 0x3F])
    return out


# The decode PROM's outputs.
MEM_OE, MEM_WE, IN0, OUT8, OUT9, JAM = (1 << n for n in range(6))
INP0, OUT8_IR, OUT9_IR = 0x41, 0x51, 0x53


def decode():
    rom = bytearray(1024)
    for addr in range(1024):
        t2, t3, interrupted = addr & 0xFF, addr >> 8 & 1, addr >> 9 & 1
        if not t3:
            continue
        kind = t2 >> 6
        out = 0
        if interrupted:
            out |= JAM
        elif kind in (0b00, 0b10):
            out |= MEM_OE
        if kind == 0b11:
            out |= MEM_WE
        if t2 == INP0:
            out |= IN0
        if t2 == OUT8_IR:
            out |= OUT8
        if t2 == OUT9_IR:
            out |= OUT9
        rom[addr] = out
    return rom


def main():
    here = Path(__file__).resolve().parent
    program = assemble(PROGRAM)
    (here / "program.bin").write_bytes(program)
    (here / "decode.bin").write_bytes(decode())
    print(f"wrote program.bin ({len(program)} bytes) and decode.bin (1024 bytes)")


if __name__ == "__main__":
    main()
