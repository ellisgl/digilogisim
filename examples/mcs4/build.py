#!/usr/bin/env python3
"""Builds program.bin, the 4001 ROM's 256 bytes for the MCS-4 trainer.

The program waits for a key on the hex keypad, which TEST reports, and
reads it through ROM 0's input port. It shows the key on the hex digit
through RAM 0's output port, then fills the bar graph to the key's value:
ten bits through ROM 1's output port into the 4003 shift register, data on
io1, clocked by io0. Then it waits for the key to be let go, and starts
again.

Run it from anywhere: python3 build.py
"""

from pathlib import Path

# The instructions this program uses, by how they are written.
ONE_WORD = {
    "SRC": (0x21, "pair"), "JIN": (0x31, "pair"), "FIN": (0x30, "pair"),
    "INC": (0x60, "reg"), "ADD": (0x80, "reg"), "SUB": (0x90, "reg"),
    "LD": (0xA0, "reg"), "XCH": (0xB0, "reg"),
    "BBL": (0xC0, "data"), "LDM": (0xD0, "data"),
    "WRM": (0xE0, None), "WMP": (0xE1, None), "WRR": (0xE2, None),
    "RDM": (0xE9, None), "RDR": (0xEA, None),
    "CLB": (0xF0, None), "CLC": (0xF1, None), "IAC": (0xF2, None),
    "CMC": (0xF3, None), "CMA": (0xF4, None), "RAL": (0xF5, None),
    "RAR": (0xF6, None), "TCC": (0xF7, None), "DAC": (0xF8, None),
    "TCS": (0xF9, None), "STC": (0xFA, None), "DAA": (0xFB, None),
    "KBP": (0xFC, None), "DCL": (0xFD, None), "NOP": (0x00, None),
}

# JCN conditions: C1 inverts, C2 accumulator zero, C3 carry, C4 TEST = 0.
NO_KEY = 0x1  # TEST is 0: no key held
KEY_HELD = 0x9  # not (TEST is 0)

PROGRAM = [
    ("FIM", 0, 0x00),           # P0 = 00: ROM 0's port, RAM 0
    ("FIM", 1, 0x10),           # P1 = 10: ROM 1's port
    "wait",
    ("JCN", NO_KEY, "wait"),    # until a key is pressed
    ("SRC", 0),
    ("RDR",),                   # the key, from ROM 0's input lines
    ("WMP",),                   # to RAM 0's output port: the hex digit
    ("XCH", 4),                 # R4 = the key
    ("LDM", 9), ("XCH", 5),     # R5 = 9: the bar's places, top first
    ("LDM", 6), ("XCH", 6),     # R6 counts ten places up to 0
    "place",
    ("LD", 4),
    ("STC",), ("SUB", 5),       # key - place - 1: a carry if key > place
    ("TCC",), ("RAL",),         # the carry to io1, with io0 (the clock) 0
    ("SRC", 1),
    ("WRR",),                   # the bit, the clock low
    ("IAC",), ("WRR",),         # the clock high: the 4003 shifts it in
    ("LD", 5), ("DAC",), ("XCH", 5),
    ("ISZ", 6, "place"),
    "held",
    ("JCN", KEY_HELD, "held"),  # until the key is let go
    ("JUN", "wait"),
]


def assemble(program):
    """The bytes of `program`, a list of instructions and labels."""
    def size(ins):
        return 2 if ins[0] in ("FIM", "JCN", "JUN", "JMS", "ISZ") else 1

    labels, at = {}, 0
    for item in program:
        if isinstance(item, str):
            labels[item] = at
        else:
            at += size(item)

    def address(v):
        return labels[v] if isinstance(v, str) else v

    out = bytearray()
    for item in program:
        if isinstance(item, str):
            continue
        op, *args = item
        if op == "FIM":
            out += bytes([0x20 | args[0] << 1, args[1]])
        elif op == "JCN":
            out += bytes([0x10 | args[0], address(args[1]) & 0xFF])
        elif op == "ISZ":
            out += bytes([0x70 | args[0], address(args[1]) & 0xFF])
        elif op in ("JUN", "JMS"):
            a = address(args[0])
            out += bytes([(0x40 if op == "JUN" else 0x50) | a >> 8, a & 0xFF])
        else:
            code, kind = ONE_WORD[op]
            if kind == "pair":
                code |= args[0] << 1
            elif kind is not None:
                code |= args[0]
            out.append(code)
    return out


def main():
    rom = assemble(PROGRAM)
    rom += bytes(256 - len(rom))
    out = Path(__file__).resolve().parent / "program.bin"
    out.write_bytes(rom)
    print(f"wrote {out} ({len(rom)} bytes)")


if __name__ == "__main__":
    main()
