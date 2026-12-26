#!/usr/bin/env python3
"""Puts keys.s in BASIC's ROM (basic.bin), in place of what was there.

Run it from anywhere, after changing keys.s: python3 build.py
Then run ../BE-6502-SD/build.py, whose ROM is made from this one.
It needs ca65 and ld65, from cc65.
"""
import pathlib
import struct
import subprocess
import tempfile

HERE = pathlib.Path(__file__).parent
ROM = 0x8000
KEYS = 0xF3B5
SIZE = 256

# Where the ROM comes to each routine of keys.s, in the order of its jumps:
# the instruction, and what was there in the ROM without it.
PLACES = [
    (0xF374, 0x20, "2076f2"),
    (0xF04E, 0x4C, "a591c9"),
    (0xF070, 0x4C, "a5c6f0"),
    (0xF398, 0x4C, "a9082c"),
]

data = bytearray((HERE / "basic.bin").read_bytes())
with tempfile.TemporaryDirectory() as tmp:
    obj, out, config = f"{tmp}/keys.o", f"{tmp}/keys.bin", pathlib.Path(tmp, "keys.cfg")
    config.write_text(
        "MEMORY { ROM: start = $%X, size = %d; }\nSEGMENTS { CODE: load = ROM, type = ro; }\n" % (KEYS, SIZE)
    )
    subprocess.run(["ca65", "-o", obj, HERE / "keys.s"], check=True)
    subprocess.run(["ld65", "-C", config, "-o", out, obj], check=True)
    code = pathlib.Path(out).read_bytes()
for i, (address, instruction, was) in enumerate(PLACES):
    at = address - ROM
    now = struct.pack("<BH", instruction, KEYS + 3 * i)
    if data[at:at + 3] not in (bytes.fromhex(was), now):
        raise SystemExit(f"the ROM is not the expected one at {address:04X}")
    data[at:at + 3] = now
data[KEYS - ROM:KEYS - ROM + SIZE] = code.ljust(SIZE, b"\0")
(HERE / "basic.bin").write_bytes(data)
