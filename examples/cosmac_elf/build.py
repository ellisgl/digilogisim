#!/usr/bin/env python3
"""Builds memory.bin, the 4 KiB the COSMAC ELF starts with, and the tape
picture.wav.

The program turns the Pixie display on and then loops: it reads the data
switches with INP 4, shows them on the hex display with OUT 4, and lights
Q while IN is held. Every field the 1861 interrupts, and the routine points
R0, the DMA pointer, back at the picture.

The picture is 64 x 32 with each line stored four times, which fills the
1861's 128 lines and gives pixels near enough square on a television.

Started with the data switches at 01, the program first records the picture
on tape, and with 02 it first reads one. Q is the sound for the tape: a bit
is high for 230 us if it is a 0 and for 470 us if it is a 1, then low for
at least as long. A tape has a second of ones, a 0, the picture, and the sum
of its bytes. The picture is not shown meanwhile, as the 1861's DMA would
upset the timing, but the hex display has the page. picture.wav is a tape
with another picture.

Run it from anywhere: python3 build.py
"""

import struct
from pathlib import Path

# The program, by address. A text ending in a colon names a place, and one
# that starts with @ is the low byte of its address.
PROGRAM = {
    # Reset starts here with P = 0. Set up the interrupt routine in R1,
    # the stack in R2 and the main program in R3, then switch to R3 so
    # that R0 is left free to be the DMA pointer.
    0x0000: [
        0xF8, 0x00,  # LDI 00
        0xB1,        # PHI 1
        0xB2,        # PHI 2
        0xB3,        # PHI 3
        0xF8, 0x32,  # LDI 32
        0xA1,        # PLO 1       R1 = 0032, the interrupt routine
        0xF8, 0xFF,  # LDI FF
        0xA2,        # PLO 2       R2 = 00FF, the stack
        0xF8, "@main",  # LDI
        0xA3,        # PLO 3       R3 = the main program
        0xD3,        # SEP 3
    ],
    0x0048: [
        "main:",
        0xE2,        # SEX 2
        0x6C,        # INP 4       D and M(R2) = the data switches
        0xFB, 0x01,  # XRI 01
        0xC2, 0x01, 0x00,  # LBZ 0100   01: write the tape
        0xF0,        # LDX
        0xFB, 0x02,  # XRI 02
        0xC2, 0x02, 0x00,  # LBZ 0200   02: read it
        "demo:",
        0x69,        # INP 1       display on
        "loop:",
        0x6C,        # INP 4
        0x64,        # OUT 4       M(R2) to the hex display, R2 + 1
        0x22,        # DEC 2       R2 back
        0x37, "@held",  # B4       IN held: go and set Q
        0x7A,        # REQ
        0x30, "@loop",  # BR
        "held:",
        0x7B,        # SEQ
        0x30, "@loop",  # BR
    ],
    # The interrupt comes two lines before the picture. The routine saves
    # D and the old X and P, points R0 at the picture, and returns. It has
    # to outlast the two-line interrupt request, or it runs twice and the
    # top of the picture repeats: hence the NOPs.
    0x0030: [
        0x72,        # LDXA        restore D
        0x70,        # RET         and X and P, interrupts back on
        0x22,        # DEC 2       the interrupt starts here
        0x78,        # SAV         T, the old X and P
        0x22,        # DEC 2
        0x52,        # STR 2       D
        0xF8, 0x04,  # LDI 04
        0xB0,        # PHI 0
        0xF8, 0x00,  # LDI 00
        0xA0,        # PLO 0       R0 = 0400, the picture
        0xC4,        # NOP
        0xC4,        # NOP
        0xC4,        # NOP
        0x30, 0x30,  # BR 30       out through the restore
    ],
    # Records the picture. R4 is the routine that writes a bit, R5 where
    # the next byte is, R6 counts bits, R7.1 is the byte, R8 counts the
    # ones before it all, and R9.0 is the sum.
    0x0100: [
        0xF8, 0x01,  # LDI 01
        0xB4,        # PHI 4
        0xF8, "@write",  # LDI
        0xA4,        # PLO 4
        0xF8, 0x04,  # LDI 04
        0xB5,        # PHI 5       R5 = 0400
        0xB8,        # PHI 8       R8 = 0400
        0xF8, 0x00,  # LDI 00
        0xA5,        # PLO 5
        0xA8,        # PLO 8
        0xA9,        # PLO 9
        "ones:",
        0xF8, 0xFF,  # LDI FF
        0xFE,        # SHL         DF = 1
        0xD4,        # SEP 4       write it
        0x28,        # DEC 8
        0x98,        # GHI 8
        0x3A, "@ones",  # BNZ
        0xFE,        # SHL         DF = 0
        0xD4,        # SEP 4
        "byte:",
        0x95,        # GHI 5       the page to the hex display
        0x52,        # STR 2
        0x64,        # OUT 4
        0x22,        # DEC 2
        0x45,        # LDA 5
        0xB7,        # PHI 7
        0x52,        # STR 2
        0x89,        # GLO 9
        0xF4,        # ADD
        0xA9,        # PLO 9
        0xF8, 0x08,  # LDI 08
        0xA6,        # PLO 6
        "bit:",
        0x97,        # GHI 7
        0xFE,        # SHL
        0xB7,        # PHI 7
        0xD4,        # SEP 4
        0x26,        # DEC 6
        0x86,        # GLO 6
        0x3A, "@bit",  # BNZ
        0x95,        # GHI 5
        0xFB, 0x08,  # XRI 08      up to 0800
        0x3A, "@byte",  # BNZ
        0x89,        # GLO 9       the sum
        0xB7,        # PHI 7
        0xF8, 0x08,  # LDI 08
        0xA6,        # PLO 6
        "sumbit:",
        0x97,        # GHI 7
        0xFE,        # SHL
        0xB7,        # PHI 7
        0xD4,        # SEP 4
        0x26,        # DEC 6
        0x86,        # GLO 6
        0x3A, "@sumbit",  # BNZ
        0xC0, 0x00, "@demo",  # LBR
        # Writes the bit in DF.
        "written:",
        0xD3,        # SEP 3       back, with R4 at the start again
        "write:",
        0xF8, 0x08,  # LDI 08
        0x3B, "@zero",  # BNF
        0xF8, 0x11,  # LDI 11
        "zero:",
        0xBA,        # PHI A
        0xAA,        # PLO A
        0x7B,        # SEQ
        "high:",
        0x2A,        # DEC A
        0x8A,        # GLO A
        0x3A, "@high",  # BNZ
        0x7A,        # REQ
        0x9A,        # GHI A
        0xAA,        # PLO A
        "low:",
        0x2A,        # DEC A
        0x8A,        # GLO A
        0x3A, "@low",  # BNZ
        0x30, "@written",  # BR
    ],
    # Reads a picture, with the registers as above.
    0x0200: [
        0xF8, 0x02,  # LDI 02
        0xB4,        # PHI 4
        0xF8, "@read",  # LDI
        0xA4,        # PLO 4
        0xF8, 0x04,  # LDI 04
        0xB5,        # PHI 5
        0xF8, 0x00,  # LDI 00
        0xA5,        # PLO 5
        0xA9,        # PLO 9
        "leader:",
        0xF8, 0x40,  # LDI 40      64 ones in a row
        0xA8,        # PLO 8
        "lead:",
        0xD4,        # SEP 4
        0x3B, "@leader",  # BNF
        0x28,        # DEC 8
        0x88,        # GLO 8
        0x3A, "@lead",  # BNZ
        "rest:",
        0xD4,        # SEP 4       the others, and the 0
        0x33, "@rest",  # BDF
        "rbyte:",
        0xF8, 0x08,  # LDI 08
        0xA6,        # PLO 6
        "rbit:",
        0xD4,        # SEP 4
        0x97,        # GHI 7
        0x7E,        # SHLC
        0xB7,        # PHI 7
        0x26,        # DEC 6
        0x86,        # GLO 6
        0x3A, "@rbit",  # BNZ
        0x95,        # GHI 5
        0xFB, 0x08,  # XRI 08      that was the sum if they are all in
        0x32, "@check",  # BZ
        0x95,        # GHI 5
        0x52,        # STR 2
        0x64,        # OUT 4
        0x22,        # DEC 2
        0x97,        # GHI 7
        0x55,        # STR 5
        0x15,        # INC 5
        0x52,        # STR 2
        0x89,        # GLO 9
        0xF4,        # ADD
        0xA9,        # PLO 9
        0x30, "@rbyte",  # BR
        "check:",
        0x97,        # GHI 7
        0x52,        # STR 2
        0x89,        # GLO 9
        0xF3,        # XOR
        0xC2, 0x00, "@demo",  # LBZ
        0xF8, 0xEE,  # LDI EE      wrong: EE on the hex display
        0x52,        # STR 2
        0x64,        # OUT 4
        "stay:",
        0x30, "@stay",  # BR
        # Reads a bit to DF, by how long the sound is high.
        "done:",
        0xD3,        # SEP 3
        "read:",
        0xF8, 0x00,  # LDI 00
        0xAA,        # PLO A
        "wait:",
        0x3D, "@wait",  # BN2      while it is low
        "count:",
        0x1A,        # INC A
        0x35, "@count",  # B2      18 us each time round
        0x8A,        # GLO A
        0xFF, 0x13,  # SMI 13
        0x30, "@done",  # BR
    ],
}

PICTURE = 0x0400
SIZE = 0x1000

FONT = {
    "C": [".###.", "#...#", "#....", "#....", "#....", "#...#", ".###."],
    "O": [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
    "S": [".####", "#....", "#....", ".###.", "....#", "....#", "####."],
    "M": ["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"],
    "A": [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
    "E": ["#####", "#....", "#....", "####.", "#....", "#....", "#####"],
    "L": ["#....", "#....", "#....", "#....", "#....", "#....", "#####"],
    "F": ["#####", "#....", "#....", "####.", "#....", "#....", "#...."],
    "1": ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."],
    "8": [".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###."],
    "0": [".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###."],
    "2": [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"],
    "H": ["#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
    "P": ["####.", "#...#", "#...#", "####.", "#....", "#....", "#...."],
    "R": ["####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#"],
    "T": ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."],
    " ": ["....."] * 7,
}


def assemble():
    """The program's bytes, by the address of each part."""
    names, parts = {}, {}
    for at, code in PROGRAM.items():
        parts[at] = [b for b in code if not str(b).endswith(":")]
        for b in code:
            if str(b).endswith(":"):
                names[b[:-1]] = at & 0xFF
            else:
                at += 1
    ends = 0
    for at in sorted(parts):
        end = at + len(parts[at])
        assert ends <= at and (end - 1) >> 8 == at >> 8, f"the part at {at:04X} does not fit"
        ends = end
    return {at: bytes(names[b[1:]] if isinstance(b, str) else b for b in part) for at, part in parts.items()}


def picture(above, below):
    """A 64 x 32 picture, each line four times: a frame round two lines of
    text."""
    pixels = [[False] * 64 for _ in range(32)]
    for x in range(64):
        pixels[0][x] = pixels[31][x] = True
    for y in range(32):
        pixels[y][0] = pixels[y][63] = True

    def text(s, top):
        width = len(s) * 6 - 1
        left = (64 - width) // 2
        for i, ch in enumerate(s):
            for dy, row in enumerate(FONT[ch]):
                for dx, c in enumerate(row):
                    if c == "#":
                        pixels[top + dy][left + i * 6 + dx] = True

    text(above, 6)
    text(below, 18)
    out = b""
    for row in pixels:
        out += 4 * bytes(sum(row[byte * 8 + bit] << (7 - bit) for bit in range(8)) for byte in range(8))
    return out


def tape(data):
    """A WAV file with `data` as the program writes it."""
    bits = [1] * 768 + [0]
    for byte in data + bytes([sum(data) & 0xFF]):
        bits += [byte >> i & 1 for i in range(7, -1, -1)]
    rate, us = 22050, 0
    level = []  # what each sample's time has of the high level
    for bit in bits:
        for high, length in ((1, 473 if bit else 227), (0, 590 if bit else 350)):
            us, start = us + length, us
            first, last = start * rate / 1e6, us * rate / 1e6
            level += [0.0] * (int(last) + 1 - len(level))
            for i in range(int(first), int(last) + 1):
                level[i] += high * (min(last, i + 1) - max(first, i))
    samples = bytes(64 + round(128 * v) for v in level)
    samples += b"\x40" * (len(samples) % 2)
    form = struct.pack("<4sIHHIIHH", b"fmt ", 16, 1, 1, rate, rate, 1, 8)
    body = b"WAVE" + form + struct.pack("<4sI", b"data", len(samples)) + samples
    return struct.pack("<4sI", b"RIFF", len(body)) + body


def main():
    memory = bytearray(SIZE)
    for at, code in assemble().items():
        memory[at:at + len(code)] = code
    shown = picture("COSMAC", "ELF 1802")
    memory[PICTURE:PICTURE + len(shown)] = shown
    here = Path(__file__).resolve().parent
    (here / "memory.bin").write_bytes(memory)
    (here / "picture.wav").write_bytes(tape(picture("FROM", "THE TAPE")))


if __name__ == "__main__":
    main()
