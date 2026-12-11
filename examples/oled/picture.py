#!/usr/bin/env python3
"""Writes picture.hex: the ROM of spi_picture.ron.

Each 10-bit word is one byte for the OLED (bits 0-7), its D/C bit (8:
0 command, 1 data) and a done bit (9) that stops the stream. The words
are the module's start-up commands, then 1024 bytes of picture in
horizontal addressing order: page by page, column by column, top row of
each page in bit 0. The letters come from the HD44780 font in
crates/dls-parts/src/io/font5x8.rs.

    python3 examples/oled/picture.py
"""

import math
import pathlib
import re

HERE = pathlib.Path(__file__).resolve().parent
FONT_RS = HERE / "../../crates/dls-parts/src/io/font5x8.rs"

INIT = [
    0xAE,              # display off
    0xD5, 0x80,        # clock
    0xA8, 0x3F,        # 64 rows
    0xD3, 0x00,        # no offset
    0x40,              # start line 0
    0x8D, 0x14,        # charge pump on
    0x20, 0x00,        # horizontal addressing
    0xA1, 0xC8,        # upright, as the module is mounted
    0xDA, 0x12,        # COM pins
    0x81, 0xCF,        # contrast
    0xD9, 0xF1,        # precharge
    0xDB, 0x40,        # VCOMH
    0xA4, 0xA6,        # show RAM, not inverted
    0x21, 0x00, 0x7F,  # columns 0 to 127
    0x22, 0x00, 0x07,  # pages 0 to 7
    0xAF,              # display on
]


def font():
    glyphs = re.findall(r"\[(0x[0-9a-f]{2}(?:, 0x[0-9a-f]{2}){4})\]", FONT_RS.read_text())
    return {0x20 + i: [int(v, 16) for v in g.split(", ")] for i, g in enumerate(glyphs)}


def picture():
    px = [[False] * 128 for _ in range(64)]
    glyphs = font()

    def text(s, x, y, scale):
        for ch in s:
            for cx, col in enumerate(glyphs[ord(ch)]):
                for cy in range(7):
                    if col >> cy & 1:
                        for dx in range(scale):
                            for dy in range(scale):
                                px[y + cy * scale + dy][x + cx * scale + dx] = True
            x += 6 * scale - (scale > 1)

    # The yellow band of a two-color module: the name, twice size.
    text("DIGILOGISIM", 4, 1, 2)
    # A frame round the blue part, a sine wave and a caption.
    for x in range(128):
        px[18][x] = px[63][x] = True
    for y in range(18, 64):
        px[y][0] = px[y][127] = True
    for x in range(2, 126):
        y = round(36 + 12 * math.sin(2 * math.pi * (x - 2) / 62))
        px[y][x] = True
    text("SSD1306 over SPI", 16, 53, 1)
    return px


def main():
    words = list(INIT)
    px = picture()
    for page in range(8):
        for x in range(128):
            byte = sum(px[page * 8 + b][x] << b for b in range(8))
            words.append(0x100 | byte)
    words.append(0x200 | 0xE3)  # done (a NOP, never sent)
    lines = ["# OLED stream for spi_picture.ron, written by picture.py."]
    lines += [" ".join(f"{w:03X}" for w in words[i : i + 16]) for i in range(0, len(words), 16)]
    (HERE / "picture.hex").write_text("\n".join(lines) + "\n")
    print(f"{len(words)} words")


main()
