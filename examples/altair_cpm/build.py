#!/usr/bin/env python3
"""Generates an Altair 8800 that starts CP/M 2.2 from a floppy disk
(altair_cpm.ron), its boot ROM (boot.bin, from boot.asm) and the disk
(cpm.dsk).

Run it from anywhere: python3 build.py

The machine is the one of altair8800/build.py, with more in it:

* Memory: 64 KiB. The top 256 bytes are the boot ROM, over the RAM there.
* An 88-DCDD floppy disk controller at ports 08 to 0A, and two drives.

The disk has:

* On tracks 0 and 1 the system: start.asm, then CP/M's CCP and BDOS,
  assembled from Digital Research's own source in cpm/, and our bios.asm.
* The files in cpm/ and disk/ that DISK_FILES names. cpm/ is Digital
  Research's, under the terms in cpm/LICENSE; disk/ is ours.
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(HERE))

from altair import (  # noqa: E402
    RAM, build_panel, clock_section, io_section, jam_section, lamps_section, processor_section, run_section, steps,
    switches_section, writes,
)
from asm8080 import Program  # noqa: E402
from schematic import WIDTHS, Board, Part, constant, gate, inverter, local, source, tap  # noqa: E402
from wire_colors import colored  # noqa: E402

# ---- The disk ---------------------------------------------------------------

CCP = 0xE000
BIOS = CCP + 0x1600
TRACKS, SECTORS = 77, 32
# Where each of CP/M's sectors is on the track, as in the BIOS.
SKEW = [n * 8 % 32 + s + h for h in (0, 1) for s in (0, 2, 4, 6) for n in range(4)]
DISK_FILES = [f"cpm/{n}.COM" for n in "STAT PIP ED ASM LOAD DDT SUBMIT XSUB DUMP".split()]
DISK_FILES += ["cpm/DUMP.ASM", "disk/FORMAT.COM", "disk/FORMAT.ASM", "disk/HELLO.ASM"]


def text(name):
    with open(os.path.join(HERE, name), encoding="latin-1", newline="") as f:
        return f.read().replace("\r\n", "\n")


def write(name, data):
    with open(os.path.join(HERE, name), "wb") as f:
        f.write(data)


def system():
    """What goes on tracks 0 and 1."""
    parts = [Program(text(f"cpm/{n}.ASM"), n, base=CCP).image(CCP + at, size)
             for n, at, size in (("OS2CCP", 0, 0x800), ("OS3BDOS", 0x800, 0xE00))]
    # The BIOS has the length of it all in it, but is as long with any.
    given = {"CCP": CCP, "BIOS": BIOS, "LENGTH": 0}
    bios = Program(text("bios.asm"), "bios.asm", given=given)
    if bios.names["ENDING"] > 0xFD00:
        raise SystemExit("the BIOS is too long")
    size = max(bios.bytes) + 1 - BIOS
    given["LENGTH"] = -(-(0x80 + BIOS - CCP + size) // 256) * 256
    if given["LENGTH"] > 2 * SECTORS * 128:
        raise SystemExit("the system does not fit on two tracks")
    start = Program(text("start.asm"), "start.asm", given=given).image(0, 0x80)
    bios = Program(text("bios.asm"), "bios.asm", given=given).image(BIOS, size)
    whole = start + b"".join(parts) + bios
    return whole.ljust(given["LENGTH"], b"\0")


def file_bytes(name):
    """A file as it is on the disk: text has CP/M's line ends and end."""
    if name == "disk/FORMAT.COM":
        program = Program(text("disk/FORMAT.ASM"), "FORMAT.ASM")
        return program.image(0x100, max(program.bytes) - 0xFF)
    if name.endswith(".COM"):
        with open(os.path.join(HERE, name), "rb") as f:
            return f.read()
    return text(name).rstrip("\x1a").replace("\n", "\r\n").encode() + b"\x1a"


def files():
    """The blocks of the disk, 2 KiB each: the directory, and what is in
    the files."""
    entries, blocks = [], []
    for name in DISK_FILES:
        data = file_bytes(name)
        data = data.ljust(-(-len(data) // 128) * 128, b"\x1a")
        base, extension = os.path.basename(name).split(".")
        # An entry has up to 8 blocks: 16 KiB.
        for extent in range(0, len(data), 0x4000):
            part = data[extent:extent + 0x4000]
            used = [part[i:i + 2048].ljust(2048, b"\xe5") for i in range(0, len(part), 2048)]
            numbers = bytes(range(2 + len(blocks), 2 + len(blocks) + len(used)))
            blocks += used
            entries.append(bytes([0]) + f"{base:8}{extension:3}".encode() + bytes([extent // 0x4000, 0, 0])
                           + bytes([len(part) // 128]) + numbers.ljust(16, b"\0"))
    if len(blocks) > 148 or len(entries) > 64:
        raise SystemExit("the files do not fit on the disk")
    return b"".join(entries).ljust(4096, b"\xe5") + b"".join(blocks)


def disk():
    """The whole disk, sector by sector as it turns."""
    boot, data = system(), files().ljust((TRACKS - 2) * SECTORS * 128, b"\xe5")
    out = bytearray()
    for track in range(TRACKS):
        sectors = {}
        for n in range(SECTORS):
            if track < 2:
                at = (track * SECTORS + n) * 128
                sectors[(2 * n) % 32 + n // 16] = boot[at:at + 128].ljust(128, b"\0")
            else:
                at = ((track - 2) * SECTORS + n) * 128
                place = SKEW[n] if track < 6 else SKEW[n] * 17 % 32
                sectors[place] = data[at:at + 128]
        for place in range(SECTORS):
            d = sectors[place]
            if track < 6:
                s = bytes([0x80 | track, len(boot) & 0xFF, len(boot) >> 8]) + d + bytes([0xFF, sum(d) & 0xFF])
            else:
                s = bytes([0x80 | track, place * 17 % 32, 0, 0, sum(d) & 0xFF, 0, 0]) + d + b"\xff"
            out += s.ljust(137, b"\0")
    return bytes(out)


# ---- The machine ------------------------------------------------------------

WIDTHS.update({"rom_a": 8, "top": 8, "ones": 8, "block": 6, "disk_reg": 2, "disk_port": 6, "disk_at": 6,
               "to_drives": 10, "from_drives": 4})
COMPARE = {"a": (0, 2, "L"), "b": (0, 4, "L"), "eq": (4, 3, "R")}


def comparator(name, a, b, eq):
    return Part(name, f"Comparator(width: {WIDTHS[a]})", (4, 6), COMPARE, {"a": a, "b": b, "eq": eq}, "", ["eq"])


def memory_section(b, x, y):
    local("top", "ones")
    x1 = b.row([(tap("rom_tap", "addr", [("rom_a", 8), ("top", 8)]), 0)], x, y)
    b.row([(constant("top_page", "0xff", "ones"), 2), (comparator("rom_compare", "top", "ones", "rom_sel"), -3),
           (inverter("ram_sel_inv", "rom_sel", "ram_sel"), 0)], x1 + 3, y + 5)
    x2 = x1 + 48
    b.row([(Part("ram", "Ram(addr_width: 16, data_width: 8)", (5, 6), RAM,
                 {"addr": "addr", "d": "data", "clk": "phi2", "q": "data", "we": "ram_we", "oe": "ram_oe"}), 0)],
          x2, y)
    x3 = x2 + 34
    rom = {"addr": (0, 2, "L"), "data": (6, 2, "R"), "oe": (3, 4, "B")}
    b.row([(Part("boot_rom", 'Rom(addr_width: 8, data_width: 8, image: "boot.bin")', (6, 4), rom,
                 {"addr": "rom_a", "data": "data", "oe": "rom_oe"}), 0)], x3, y)
    b.row([(gate("rom_oe_gate", "And", ["memr", "dbin", "rom_sel", "not_panel"], "rom_oe"), 0)], x3, y + 15)
    writes(b, x3 + 32, y)


def disk_section(b, x, y):
    local("disk_port", "disk_at")
    x1 = b.row([(tap("disk_tap", "addr", [("disk_reg", 2), ("disk_port", 6), ("", 8)]), 0)], x, y)
    x1 = b.row([(constant("disk_ports", "2", "disk_at"), 2),
                (comparator("disk_compare", "disk_port", "disk_at", "at_disk"), -3)], x1 + 3, y + 5)
    left = {"rs": 1, "rw": 3, "e": 5, "cs": 7, "inte": 9, "from_drives": 11}
    right = {"d": 4, "int_n": 6, "to_drives": 8}
    pins = {**{p: (0, r, "L") for p, r in left.items()}, **{p: (15, r, "R") for p, r in right.items()}}
    x2 = b.row([(Part("controller", 'Chip(name: "88-DCDD")', (15, 12), pins,
                      {"rs": "disk_reg", "rw": "inp", "e": "strobe", "cs": "at_disk", "inte": "inte",
                       "from_drives": "from_drives", "d": "data", "int_n": "irq_n", "to_drives": "to_drives"}, "",
                      ["to_drives"]), 0)], x1 + 5, y)
    drive = {"to_drives": (0, 1, "L"), "from_drives": (15, 1, "R")}
    for i, letter in enumerate("ab"):
        params = 'params: { "image": "cpm.dsk" }' if i == 0 else 'params: { "address": "1" }'
        b.row([(Part(f"drive_{letter}", f'Chip(name: "FD-400", {params})', (15, 2), drive,
                     {"to_drives": "to_drives", "from_drives": "from_drives"}), 0)], x2 + 5, y + 7 * i)
    b.column([source("irq_pull", "PullUp()", "irq_n")], x2 + 48, y)


def build_circuit():
    b = Board()
    b.sections([
        [("Clock: two phases of 2 MHz", clock_section), ("Processor", processor_section),
         ("Lamps", lamps_section)],
        [("Front panel: switches and keys", lambda b, x, y: switches_section(b, x, y, "0xff00")),
         ("Front panel: run, step and ready", run_section)],
        [("Front panel: examine and deposit", jam_section)],
        [("Memory: 64 KiB, its protection, and the boot ROM", memory_section)],
        [("Sense switches and serial port", io_section)],
        [("Floppy disks", disk_section)],
    ])
    return b


HEADER = """\
// A MITS Altair 8800 that starts CP/M 2.2 from a floppy disk: an 8080 at
// 2 MHz with a front panel that works like the real one, 64 KiB of RAM, a
// boot ROM, an 88-2SIO serial port with a terminal, and an 88-DCDD
// controller with two 8-inch drives. Generated by build.py, which
// describes the design.
//
// Press P for the front panel and use the Interact tool. The switches are
// at FF00, where the boot ROM is: press EXAMINE, then RUN. CP/M is there
// after about a second, and shows its prompt, A>, in the terminal. Type
// DIR to see what is on the disk. README.md has more.
//
// Each section of the machine has a frame. Signals are tunnels: the stubs
// labelled with their names.
Circuit(
    format_version: 5,
    name: "altair_cpm",
    description: "MITS Altair 8800 that starts CP/M 2.2 from floppy disks: an 8080, 64 KiB of RAM and a front panel",
"""


def build_tests(rom):
    at_start = ("", 'Run("20us")')
    tests = {
        "examine shows the boot ROM": steps(
            at_start, ("press", "examine"), ("at", 0xFF00, rom[0]), ("press", "examine_next"), ("at", 0xFF01, rom[1])),
        "the boot ROM cannot be written": steps(
            at_start, ("press", "examine"), ("sw", 0xFF55), ("press", "deposit"), ("sw", 0xFF00), ("press", "examine"),
            ("at", 0xFF00, rom[0])),
        "memory can be written": steps(
            at_start, ("sw", 0x8000), ("press", "examine"), ("sw", 0x55), ("press", "deposit"), ("at", 0x8000, 0x55)),
        "the boot ROM starts drive A": steps(
            at_start, ("press", "examine"), ("press", "run"),
            ("", 'Until(name: "to_drives", value: "0x090", within: "50ms")')),
    }
    lines = ["    tests: ["]
    for name, items in tests.items():
        lines += ["        Script(", f'            name: "{name}",', "            steps: ["]
        lines += [f"                {i}," for i in items] + ["            ],", "        ),"]
    return "\n".join(lines + ["    ],"]) + "\n"


def main():
    rom = Program(text("boot.asm"), "boot.asm").image(0xFF00, 0x100)
    write("boot.bin", rom)
    write("cpm.dsk", disk())
    board = build_circuit()
    drives = [('"drive_a"', "DRIVE A"), ('"drive_b"', "DRIVE B")]
    drives = [f'{name}: (pos: (63, {8 + 13 * i}), label: "{label}", label_at: Above),'
              for i, (name, label) in enumerate(drives)]
    with open(os.path.join(HERE, "altair_cpm.ron"), "w") as f:
        f.write(colored(HEADER + board.ron() + "\n" + build_panel(drives) + build_tests(rom) + ")\n", "altair_cpm"))
    print(f"{len(system())} bytes of system, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
