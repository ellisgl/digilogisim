#!/usr/bin/env python3
"""A small assembler for the EPROMINT CPU.

Only the instructions the programs here use, taken from the instruction
set summary in their user manual. Labels, `.byte`, and `.times N` ...
`.end` around lines to repeat (no labels inside). Numbers are decimal,
hex (`0x`) or a character (`'A'`); `;` starts a comment.

    ./asm.py programs/splash.asm roms/splash.bin
"""

import re
import sys

# mnemonic -> (opcode, operand form). The forms:
#   ""   no operand
#   "n"  one byte
#   "nn" two bytes, low byte first
#   "d"  one byte, counted from the address after the instruction
#   "ns" two bytes, the value first and the I/O selector second
OPCODES = {
    "nop": (0x00, ""),
    "ld a, b": (0x01, ""),
    "ld a, c": (0x02, ""),
    "ld a, d": (0x03, ""),
    "ld b, a": (0x04, ""),
    "ld c, a": (0x07, ""),
    "ld d, a": (0x0A, ""),
    "ld a,": (0x0D, "n"),
    "ld b,": (0x0E, "n"),
    "ld c,": (0x0F, "n"),
    "ld d,": (0x10, "n"),
    "ld a, (dp)": (0x11, ""),
    "ld a, (nn)": (0x1C, "nn"),
    "ld (nn), a": (0x2B, "nn"),
    "push a": (0x3C, ""),
    "push f": (0x3E, ""),
    "pop a": (0x44, ""),
    "ld dp,": (0x36, "nn"),
    "ld sp,": (0x37, "nn"),
    "or a, d": (0x81, ""),
    "or a,": (0x82, "n"),
    "add a,": (0x4E, "n"),
    "sub a,": (0x5D, "n"),
    "mul a,": (0x90, "n"),
    "inc a": (0x70, ""),
    "dec a": (0x71, ""),
    "dec (nn)": (0x75, "nn"),
    "inc dp": (0x9E, ""),
    "cp a, c": (0x8D, ""),
    "cp a,": (0xA7, "n"),
    "cp b,": (0xA8, "n"),
    "jp": (0xC5, "nn"),
    "jp z,": (0xC8, "nn"),
    "jr": (0xCF, "d"),
    "jr z,": (0xD3, "d"),
    "jr nz,": (0xDB, "d"),
    "jr eq,": (0xD6, "d"),
    "djnz": (0xE2, "d"),
    "call": (0xE3, "nn"),
    "ret": (0xE6, ""),
    "out a,": (0xE8, "n"),
    "out": (0xEC, "ns"),
}


def number(text, labels, where):
    """A number or a label, or a label plus or minus a number."""
    text = text.strip()
    if m := re.fullmatch(r"'(.)'", text):
        return ord(m.group(1))
    if m := re.fullmatch(r"(\w+)\s*([-+])\s*(\w+)", text):
        return number(m.group(1), labels, where) + (1 if m.group(2) == "+" else -1) * number(
            m.group(3), labels, where
        )
    if re.fullmatch(r"-?(0x[0-9a-fA-F]+|\d+)", text):
        return int(text, 0)
    if text in labels:
        return labels[text]
    raise SystemExit(f"{where}: {text!r} is not a number or a label")


def unroll(text):
    """`.times N` ... `.end` repeated, for a loop whose counter would cost
    a register the body needs."""
    out, repeat = [], None
    for line in text.splitlines():
        word = line.split(";")[0].strip().lower()
        if word.startswith(".times"):
            if repeat is not None:
                raise SystemExit(".times inside .times")
            repeat, body = int(word.split()[1], 0), []
        elif word == ".end":
            if repeat is None:
                raise SystemExit(".end without .times")
            out += body * repeat
            repeat = None
        elif repeat is None:
            out.append(line)
        else:
            body.append(line)
    if repeat is not None:
        raise SystemExit(".times without .end")
    return "\n".join(out)


def split(line):
    """One source line as (label, mnemonic key, operands)."""
    line = line.split(";")[0].strip()
    label = None
    if m := re.match(r"^(\w+):\s*(.*)$", line):
        label, line = m.group(1), m.group(2).strip()
    if not line:
        return label, None, None
    low = line.lower()
    # The two instructions that name a memory cell, whose address sits in
    # the middle of the instruction rather than at the end of it.
    for pattern, key in (
        (r"ld \((.+)\), a", "ld (nn), a"),
        (r"ld a, \((.+)\)", "ld a, (nn)"),
        (r"dec \((.+)\)", "dec (nn)"),
    ):
        if (m := re.fullmatch(pattern, low)) and m.group(1) != "dp":
            return label, key, m.group(1)
    # The longest key that the line starts with, so that "ld a, b" wins
    # over "ld a," and "jr nz," over "jr".
    for key in sorted(OPCODES, key=len, reverse=True):
        if low == key or low.startswith(key + " ") or (key.endswith(",") and low.startswith(key)):
            return label, key, line[len(key) :].strip()
    return label, line, None


def assemble(text):
    """The bytes of a program, in two passes so that labels can be used
    before they are written."""
    text = unroll(text)
    labels, out = {}, bytearray()
    for final in (False, True):
        out = bytearray()
        for n, line in enumerate(text.splitlines(), 1):
            where = f"line {n}"
            label, key, rest = split(line)
            if label:
                labels[label] = len(out)
            if key is None:
                continue
            if key.lower().startswith(".byte"):
                for item in key[len(".byte") :].split(","):
                    out.append(number(item, labels, where) & 0xFF)
                continue
            if key not in OPCODES:
                raise SystemExit(f"{where}: no instruction {key!r}")
            code, form = OPCODES[key]
            out.append(code)
            if form in ("n", "d"):
                value = number(rest, labels, where) if final else 0
                if form == "d":
                    value -= len(out) + 1
                    if final and not -128 <= value <= 127:
                        raise SystemExit(f"{where}: {rest} is {value} away, too far for a jump of this kind")
                out.append(value & 0xFF)
            elif form == "nn":
                value = number(rest, labels, where) if final else 0
                out += bytes([value & 0xFF, value >> 8 & 0xFF])
            elif form == "ns":
                value, select = (part.strip() for part in rest.split(","))
                out.append((number(value, labels, where) if final else 0) & 0xFF)
                out.append(number(select, labels, where) & 0xFF)
    return bytes(out)


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    source, out = sys.argv[1], sys.argv[2]
    with open(out, "wb") as f:
        f.write(assemble(open(source, encoding="utf-8").read()))


if __name__ == "__main__":
    main()
