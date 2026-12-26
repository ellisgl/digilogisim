#!/usr/bin/env python3
"""Builds the ROM (rom.bin) and the card (card.img) of the 6502 computer
with an SD card.

Run it from anywhere: python3 build.py

* The ROM is the one of ../BE-6502-SER, with card.s assembled into the
  blank space at its start. BASIC calls LOAD, SAVE and what goes with them
  through a table at the end of the ROM, which is changed to lead there.
  It needs ca65 and ld65, from cc65.
* The card is a FAT16 volume of 2 MB, about as small as they come, with the
  programs of the folder card, each NAME.BAS there a NAME.PRG on the card: the program as BASIC keeps it
  in memory, after the two bytes of its address. That is the Commodore 64's
  format, as the BASIC is.
"""

import pathlib
import struct
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROM = 0x8000

# Where BASIC's memory starts, after what card.s uses, and its programs.
MEMORY = 0x0E40
PROGRAM = MEMORY + 1

# The keywords' codes, from 0x80.
KEYWORDS = """END FOR NEXT DATA INPUT# INPUT DIM READ LET GOTO RUN IF
RESTORE GOSUB RETURN REM STOP ON WAIT LOAD SAVE VERIFY DEF POKE PRINT# PRINT
CONT LIST CLR CMD SYS OPEN CLOSE GET NEW TAB( TO FN SPC( THEN NOT STEP + - *
/ ^ AND OR > = < SGN INT ABS USR FRE POS SQR RND LOG EXP COS SIN TAN ATN PEEK
LEN STR$ VAL ASC CHR$ LEFT$ RIGHT$ MID$ GO""".split()


def rom():
    """The ROM with card.s in it."""
    data = bytearray((HERE / "../BE-6502-SER/basic.bin").read_bytes())
    with tempfile.TemporaryDirectory() as tmp:
        obj, out = f"{tmp}/card.o", f"{tmp}/card.bin"
        subprocess.run(["ca65", "-o", obj, HERE / "card.s"], check=True)
        subprocess.run(["ld65", "-C", HERE / "card.cfg", "-o", out, obj], check=True)
        code = pathlib.Path(out).read_bytes()
    if any(data[:0x2000]):
        raise SystemExit("the start of the ROM is not blank")
    data[:len(code)] = code

    def patch(address, was, now):
        at = address - ROM
        if data[at:at + len(was)] != was:
            raise SystemExit(f"the ROM is not the expected one at {address:04X}")
        data[at:at + len(now)] = now

    # READST, SETLFS, SETNAM, LOAD and SAVE: each did nothing but fail.
    for i, vector in enumerate([0xFFB7, 0xFFBA, 0xFFBD, 0xFFD5, 0xFFD8]):
        patch(vector, b"\x4c\x4a\xf0", b"\x4c" + struct.pack("<H", ROM + 3 * i))
    # PLOT, which did nothing.
    patch(0xFFF0, b"\x4c\x4d\xf0", b"\x4c" + struct.pack("<H", ROM + 15))
    # Where BASIC's memory starts: ldx #<$0BD1, ldy #>$0BD1.
    patch(0xF00F, b"\xa2\xd1\xa0\x0b", bytes([0xA2, MEMORY & 255, 0xA0, MEMORY >> 8]))
    # TAB(, SPC( and the comma in PRINT move the cursor of a C64 right, which
    # shows nothing on a terminal: lda #$1D. Now they print spaces.
    patch(0xAB42, b"\xa9\x1d", b"\xa9\x20")
    return bytes(data)


def tokenize(text):
    """A line of BASIC, without its number, as BASIC keeps it."""
    out, quoted, data = bytearray(), False, False
    while text:
        c = text[0]
        word = None if quoted or data else next((k for k in KEYWORDS if text.startswith(k)), None)
        if word == "REM":
            return bytes(out) + b"\x8f" + text[3:].encode("ascii")
        if word:
            out.append(0x80 + KEYWORDS.index(word))
            data = word == "DATA"
            text = text[len(word):]
            continue
        if c == '"':
            quoted = not quoted
        if c == ":" and not quoted:
            data = False
        out.append(0x99 if c == "?" and not quoted and not data else ord(c))
        text = text[1:]
    return bytes(out)


def program(source):
    """A program file, from its listing."""
    out = bytearray(struct.pack("<H", PROGRAM))
    for line in source.splitlines():
        number, _, text = line.partition(" ")
        code = struct.pack("<H", int(number)) + tokenize(text.strip()) + b"\0"
        out += struct.pack("<H", PROGRAM + len(out) - 2 + 2 + len(code)) + code
    return bytes(out + b"\0\0")


def volume(files, blocks=4352, reserved=1, entries=512):
    """A FAT16 volume of clusters of one block, with `files`."""
    fat_blocks = -(-(blocks + 2) // 256)
    boot = struct.pack("<3s8sHBHBHHBHHHII", b"\xeb\x3c\x90", b"DIGILOGI", 512, 1, reserved, 2, entries,
                       blocks, 0xF8, fat_blocks, 32, 64, 0, 0)
    boot += struct.pack("<BBBI11s8s", 0x80, 0, 0x29, 0x65020816, b"BE 6502    ", b"FAT16   ")
    boot = boot.ljust(510, b"\0") + b"\x55\xaa"

    date = 1 << 5 | 1  # 1 January 1980, as card.s has it
    fat, data = [0xFFF8, 0xFFFF], bytearray()
    root = bytearray(struct.pack("<11sB10xHHHI", b"BE 6502    ", 8, 0, date, 0, 0))
    for name, content in files:
        stem, _, ext = name.partition(".")
        first, count = len(fat), -(-len(content) // 512)
        fat += [*range(first + 1, first + count), 0xFFFF]
        data += content.ljust(count * 512, b"\0")
        root += struct.pack("<8s3sB4xHHHHHHI", stem.ljust(8).encode(), ext.ljust(3).encode(), 0x20,
                            date, date, 0, 0, date, first, len(content))
    fat = struct.pack(f"<{len(fat)}H", *fat).ljust(fat_blocks * 512, b"\0")
    image = boot.ljust(reserved * 512, b"\0") + fat * 2 + root.ljust(entries * 32, b"\0") + data
    return image.ljust(blocks * 512, b"\0")


if __name__ == "__main__":
    (HERE / "rom.bin").write_bytes(rom())
    programs = sorted((HERE / "card").glob("*.BAS"))
    (HERE / "card.img").write_bytes(volume([(p.stem + ".PRG", program(p.read_text())) for p in programs]))
