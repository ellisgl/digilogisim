#!/usr/bin/env python3
"""Writes oled.hex and nokia.hex: the ROMs of oled_picture.ron and
nokia_picture.ron.

Each 10-bit word is one byte for the display (bits 0-7), its D/C bit (8:
0 command, 1 data) and a done bit (9) that stops the stream. The words
are the module's start-up commands, then the picture in horizontal
addressing order: bank by bank, column by column, top row of each bank
in bit 0. The letters come from the HD44780 font in
crates/dls-parts/src/io/font5x8.rs.

    python3 examples/displays/picture.py
"""

import math
import pathlib
import re

HERE = pathlib.Path(__file__).resolve().parent
FONT_RS = HERE / "../../crates/dls-parts/src/io/font5x8.rs"

OLED_INIT = [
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

NOKIA_INIT = [
    0x21,              # extended instructions
    0xBF,              # operating voltage (contrast)
    0x04,              # temperature coefficient
    0x14,              # bias
    0x20,              # basic instructions, horizontal addressing
    0x0C,              # normal display
    0x80, 0x40,        # column 0, bank 0
]


def font():
    glyphs = re.findall(r"\[(0x[0-9a-f]{2}(?:, 0x[0-9a-f]{2}){4})\]", FONT_RS.read_text())
    return {0x20 + i: [int(v, 16) for v in g.split(", ")] for i, g in enumerate(glyphs)}


class Canvas:
    def __init__(self, width, height):
        self.width, self.height = width, height
        self.px = [[False] * width for _ in range(height)]
        self.glyphs = font()

    def text(self, s, x, y, scale=1):
        for ch in s:
            for cx, col in enumerate(self.glyphs[ord(ch)]):
                for cy in range(7):
                    if col >> cy & 1:
                        for dx in range(scale):
                            for dy in range(scale):
                                self.px[y + cy * scale + dy][x + cx * scale + dx] = True
            x += 6 * scale - (scale > 1)

    def frame(self, top, bottom):
        for x in range(self.width):
            self.px[top][x] = self.px[bottom][x] = True
        for y in range(top, bottom + 1):
            self.px[y][0] = self.px[y][self.width - 1] = True

    def wave(self, middle, height, period):
        for x in range(2, self.width - 2):
            self.px[round(middle + height * math.sin(2 * math.pi * (x - 2) / period))][x] = True

    def words(self, init):
        words = list(init)
        for bank in range(self.height // 8):
            for x in range(self.width):
                words.append(0x100 | sum(self.px[bank * 8 + b][x] << b for b in range(8)))
        words.append(0x200 | 0xE3)  # done (never sent)
        return words


def write(name, words):
    lines = [f"# Display stream for {name}_picture.ron, written by picture.py."]
    lines += [" ".join(f"{w:03X}" for w in words[i : i + 16]) for i in range(0, len(words), 16)]
    (HERE / f"{name}.hex").write_text("\n".join(lines) + "\n")
    print(f"{name}.hex: {len(words)} words")


def main():
    # The OLED: the name, twice size, in the yellow band of a two-color
    # module; a frame round the blue part, a sine wave and a caption.
    oled = Canvas(128, 64)
    oled.text("DIGILOGISIM", 4, 1, 2)
    oled.frame(18, 63)
    oled.wave(36, 12, 62)
    oled.text("SSD1306 over SPI", 16, 53)
    write("oled", oled.words(OLED_INIT))
    # The Nokia LCD: the same, smaller.
    nokia = Canvas(84, 48)
    nokia.text("DIGILOGISIM", 9, 2)
    nokia.frame(12, 47)
    nokia.wave(25, 8, 40)
    nokia.text("PCD8544", 21, 37)
    write("nokia", nokia.words(NOKIA_INIT))


main()
