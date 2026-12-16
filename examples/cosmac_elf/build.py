#!/usr/bin/env python3
"""Builds memory.bin, the 4 KiB the COSMAC ELF starts with.

The program turns the Pixie display on and then loops: it reads the data
switches with INP 4, shows them on the hex display with OUT 4, and lights
Q while IN is held. Every field the 1861 interrupts, and the routine points
R0, the DMA pointer, back at the picture.

The picture is 64 x 32 with each line stored four times, which fills the
1861's 128 lines and gives pixels near enough square on a television.

Run it from anywhere: python3 build.py
"""

from pathlib import Path

# The program, by address.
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
        0xF8, 0x10,  # LDI 10
        0xA3,        # PLO 3       R3 = 0010, the main program
        0xD3,        # SEP 3
    ],
    0x0010: [
        0xE2,        # SEX 2
        0x69,        # INP 1       display on
        0x6C,        # INP 4       D and M(R2) = the data switches
        0x64,        # OUT 4       M(R2) to the hex display, R2 + 1
        0x22,        # DEC 2       R2 back
        0x37, 0x1A,  # B4 1A       IN held: go and set Q
        0x7A,        # REQ
        0x30, 0x12,  # BR 12
        0x7B,        # SEQ
        0x30, 0x12,  # BR 12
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
    " ": ["....."] * 7,
}


def picture():
    """The 64 x 32 picture: a frame round two lines of text."""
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

    text("COSMAC", 6)
    text("ELF 1802", 18)
    return pixels


def main():
    memory = bytearray(SIZE)
    for at, code in PROGRAM.items():
        memory[at:at + len(code)] = bytes(code)
    for y, row in enumerate(picture()):
        line = bytes(
            sum(row[byte * 8 + bit] << (7 - bit) for bit in range(8)) for byte in range(8)
        )
        for repeat in range(4):
            at = PICTURE + (y * 4 + repeat) * 8
            memory[at:at + 8] = line
    out = Path(__file__).resolve().parent / "memory.bin"
    out.write_bytes(memory)
    print(f"wrote {out} ({len(memory)} bytes)")


if __name__ == "__main__":
    main()
