#!/usr/bin/env python3
"""Writes eprommint.ron from the EPROMINT schematics.

The schematics are not kept here: pass a checkout of
https://github.com/majsterkowanieinietylko/EPROMINT with --source. KiCad
keeps connections in geometry, so the netlist comes from the symbol
libraries cached beside each board (pin places), the wires, the junctions
and the labels. The four boards are joined by signal name, as their
connectors join them.

    ./build.py --source ~/src/EPROMINT > eprommint.ron
"""

import argparse
import io
import os
import re
import sys
from collections import defaultdict

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from wire_colors import colored  # noqa: E402

# ---- Reading KiCad ------------------------------------------------------


def read_lib(path):
    """Symbol name -> [(pin number, pin name, x, y, unit)]."""
    symbols, name, pins = {}, None, []
    for line in open(path, encoding="utf-8", errors="replace"):
        f = line.split()
        if not f:
            continue
        if f[0] == "DEF":
            name, pins = f[1].lstrip("~"), []
        elif f[0] == "X" and name and len(f) > 9:
            pins.append((f[2], f[1], int(f[3]), int(f[4]), int(f[9])))
        elif f[0] == "ENDDEF" and name:
            symbols[name] = pins
            # A cache library prefixes a name with its library's, sometimes
            # more than once: 74xx_74HCT574 is 74xx:74HCT574 in the sheet,
            # Memory_EPROM_27C512 is 27C512. Longest first, so it wins.
            rest = name
            while "_" in rest:
                rest = rest.split("_", 1)[1]
                symbols.setdefault(rest, pins)
            name = None
    return symbols


def read_sch(path):
    """(components, wires, labels, junctions) of one sheet."""
    comps, wires, labels, junctions = [], [], [], []
    lines = open(path, encoding="utf-8", errors="replace").read().splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        if line.startswith("$Comp"):
            comp = {"ref": None, "value": None, "lib": None, "unit": 1, "pos": (0, 0), "mat": (1, 0, 0, -1)}
            i += 1
            while i < len(lines) and not lines[i].startswith("$EndComp"):
                f = lines[i].split()
                if f and f[0] == "L":
                    comp["lib"], comp["ref"] = f[1].split(":")[-1], f[2]
                elif f and f[0] == "U":
                    comp["unit"] = int(f[1])
                elif f and f[0] == "P" and len(f) >= 3:
                    comp["pos"] = (int(f[1]), int(f[2]))
                elif f and f[0] == "F" and len(f) >= 3 and f[1] == "1":
                    comp["value"] = lines[i].split('"')[1]
                elif len(f) == 4 and all(x.lstrip("-").isdigit() for x in f):
                    comp["mat"] = tuple(int(x) for x in f)
                i += 1
            comps.append(comp)
        elif line.startswith("Wire Wire Line"):
            f = lines[i + 1].split()
            wires.append(((int(f[0]), int(f[1])), (int(f[2]), int(f[3]))))
            i += 1
        elif line.startswith("Connection ~"):
            f = line.split()
            junctions.append((int(f[2]), int(f[3])))
        elif re.match(r"^Text (Label|GLabel|HLabel)", line):
            f = line.split()
            labels.append(((int(f[2]), int(f[3])), lines[i + 1].strip()))
            i += 1
        i += 1
    return comps, wires, labels, junctions


def pin_at(comp, pin):
    """Where a pin lands on the sheet, from the symbol's own coordinates."""
    (px, py), (a, b, c, d) = comp["pos"], comp["mat"]
    return (px + a * pin[2] + b * pin[3], py + c * pin[2] + d * pin[3])


class Union:
    def __init__(self):
        self.up = {}

    def find(self, a):
        self.up.setdefault(a, a)
        while self.up[a] != a:
            self.up[a] = self.up[self.up[a]]
            a = self.up[a]
        return a

    def join(self, a, b):
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.up[ra] = rb


def on_segment(p, a, b):
    """True if p is on the (always orthogonal) segment a-b."""
    (x, y), (x1, y1), (x2, y2) = p, a, b
    if (x2 - x1) * (y - y1) != (y2 - y1) * (x - x1):
        return False
    return min(x1, x2) <= x <= max(x1, x2) and min(y1, y2) <= y <= max(y1, y2)


def netlist(sch, lib, board):
    """{net name: [(ref, pin number)]} for one board.

    A net with no label is named after the board, so that two boards'
    unnamed nets stay apart when the boards are joined.
    """
    comps, wires, labels, junctions = sch
    u = Union()
    pins = []
    for c in comps:
        for pin in lib.get(c["lib"], []):
            if pin[4] in (0, c["unit"]):
                pins.append((pin_at(c, pin), c["ref"], pin[0]))
    for a, b in wires:
        u.join(a, b)
    # Pins, junctions and labels join a wire they sit on, not only its ends.
    touching = [p for p, _, _ in pins] + junctions + [p for p, _ in labels]
    for a, b in wires:
        for p in touching:
            if p != a and p != b and on_segment(p, a, b):
                u.join(p, a)
    supply = []
    for c in comps:
        if c["ref"].startswith("#PWR"):
            for pin in lib.get(c["lib"], []):
                supply.append((pin_at(c, pin), c["value"]))
    # A resistor between two signals damps or delays one; the simulation
    # has no use for either, so its ends become one net. A resistor with
    # the supply or ground at one end is a pull-up, a pull-down or part of
    # the reset's timing, and its ends stay apart.
    # The supply reaches a net either by a power symbol or by a label.
    rails = {u.find(p) for p, text in supply + list(labels) if text in SUPPLY}
    for c in comps:
        if not re.fullmatch(r"R\d+", c["ref"]):
            continue
        ends = [pin_at(c, pin) for pin in lib.get(c["lib"], []) if pin[4] in (0, c["unit"])]
        if len(ends) == 2 and not any(u.find(e) in rails for e in ends):
            u.join(*ends)
    # A net may carry more than one label: the sequencer names its
    # microcode outputs both by what they control and as the bus it can
    # put them on. Every name of a net is reported, so that the boards'
    # nets of each of those names become one.
    named, together = {}, defaultdict(set)
    for p, text in list(labels) + supply:
        named.setdefault(u.find(p), text)
        together[u.find(p)].add(text)
    nets, seen, anon = defaultdict(list), {}, 0
    for p, ref, number in pins:
        if ref.startswith("#PWR"):
            continue
        root = u.find(p)
        if root not in seen:
            if root in named:
                seen[root] = named[root]
            else:
                # A net with no label is numbered; net_name puts the
                # board's name in front, so two boards stay apart.
                anon += 1
                seen[root] = str(anon)
        nets[seen[root]].append((ref, number))
    same = [names for names in together.values() if len(names) > 1]
    return dict(nets), same


# ---- The parts the chips become ----------------------------------------

# A board's chips, by the value printed on them in the schematic.
CHIPS = {
    "74HCT00": "7400", "74HCT02": "7402", "74HC14": "7414", "74AC14": "7414",
    "74HC74": "7474", "74HCT74": "7474", "74LS138": "74138", "74HCT138": "74138",
    "74LS139": "74139", "74HCT139": "74139", "74HCT151": "74151", "74HCT153": "74153",
    "74HCT238": "74238", "74HCT245": "74245", "74HC273": "74273", "74HCT273": "74273",
    "74HCT283": "74283", "74HCT541": "74541", "74HCT573": "74573", "74HCT574": "74574",
}
# The family each is asked for, where the schematic says.
FAMILY = {"74HC": "HC", "74HCT": "HCT", "74AC": "AC", "74LS": "LS"}

# Pin names by number, as this simulator's parts have them (pin 1 first).
PINOUTS = {
    "7400": "1A 1B 1Y 2A 2B 2Y GND 3Y 3A 3B 4Y 4A 4B VCC",
    "7402": "1Y 1A 1B 2Y 2A 2B GND 3A 3B 3Y 4A 4B 4Y VCC",
    "7414": "1A 1Y 2A 2Y 3A 3Y GND 4Y 4A 5Y 5A 6Y 6A VCC",
    "7474": "~1CLR 1D 1CLK ~1PRE 1Q ~1Q GND ~2Q 2Q ~2PRE 2CLK 2D ~2CLR VCC",
    "74138": "A B C ~G2A ~G2B G1 ~Y7 GND ~Y6 ~Y5 ~Y4 ~Y3 ~Y2 ~Y1 ~Y0 VCC",
    "74139": "~1G 1A 1B ~1Y0 ~1Y1 ~1Y2 ~1Y3 GND ~2Y3 ~2Y2 ~2Y1 ~2Y0 2B 2A ~2G VCC",
    "74151": "D3 D2 D1 D0 Y W ~G GND C B A D7 D6 D5 D4 VCC",
    "74153": "~1G B 1C3 1C2 1C1 1C0 1Y GND 2Y 2C0 2C1 2C2 2C3 A ~2G VCC",
    "74238": "A B C ~G2A ~G2B G1 Y7 GND Y6 Y5 Y4 Y3 Y2 Y1 Y0 VCC",
    "74245": "DIR A1 A2 A3 A4 A5 A6 A7 A8 GND B8 B7 B6 B5 B4 B3 B2 B1 ~OE VCC",
    "74273": "~CLR 1Q 1D 2D 2Q 3Q 3D 4D 4Q GND CLK 5Q 5D 6D 6Q 7Q 7D 8D 8Q VCC",
    "74283": "S2 B2 A2 S1 A1 B1 C0 GND C4 S4 B4 A4 S3 A3 B3 VCC",
    "74541": "~OE1 A1 A2 A3 A4 A5 A6 A7 A8 GND Y8 Y7 Y6 Y5 Y4 Y3 Y2 Y1 ~OE2 VCC",
    "74573": "~OE 1D 2D 3D 4D 5D 6D 7D 8D GND LE 8Q 7Q 6Q 5Q 4Q 3Q 2Q 1Q VCC",
    "74574": "~OE 1D 2D 3D 4D 5D 6D 7D 8D GND CLK 8Q 7Q 6Q 5Q 4Q 3Q 2Q 1Q VCC",
}

# Which lookup table sits in which socket. The sequencer's are told apart
# by what their latches drive: U4 holds the state machine (the only 64K
# one), U5 the data bus control, U8 the address bus control and U9 the
# values driven onto the bus.
ROMS = {
    ("sequencer", "U4"): ("seq_a.bin", 16),
    ("sequencer", "U5"): ("seq_c.bin", 15),
    ("sequencer", "U8"): ("seq_b.bin", 15),
    ("sequencer", "U9"): ("seq_d.bin", 15),
    ("alu", "U10"): ("alu_l.bin", 19),
    ("alu", "U13"): ("alu_h.bin", 19),
    ("address", "U3"): ("addr_lower.bin", 16),
    ("address", "U6"): ("addr_upper.bin", 17),
    # The memory board: the program EPROM below 0x8000 and the RAM above
    # it. The 27C040 holds half a megabyte, but this board puts its A15
    # and A16 at ground and its A17 and A18 at the supply, so the machine
    # can only ever read one 32K bank of it, which is the image here.
    ("memio", "U6"): ("splash.bin", 15),
    ("memio", "U5"): (None, 15),
}

# What a net of the supply or of ground is called in the schematics.
SUPPLY = {"5V", "+5V", "VCC", "GND"}

# (board, name) for each name a board shares with another through a
# connector of theirs, filled in by main().
BETWEEN_BOARDS = set()

# One name for each net that carries several, filled in by main().
ONE_NAME = {}

# Signals the boards spell differently at the connectors between them.
SAME = {"#RST_OUT": "#RST"}

BOARDS = {
    "sequencer": "Sequencer_board/Schematic/Sequencer_board",
    "alu": "ALU_board/Schematic/ALU_board",
    "address": "Address_board/Schematic/Address_board",
    "memio": "Memory_IO_board/Mem_IO_board",
}


def net_name(raw, board):
    """A net's name here: n_ for the # the schematics put on active-low.

    A name is shared only on the boards that have it on a connector, and
    only if another board has it too; anywhere else it is that board's
    own, whatever the name means elsewhere. The ALU board's A0 to A7 are
    its accumulator, not the address bus the other boards share.
    """
    raw = ONE_NAME.get(raw, raw)
    name = SAME.get(raw, raw)
    own = (board, name) not in BETWEEN_BOARDS and name not in SUPPLY
    name = name.replace("\\", "")
    if name in ("5V", "+5V", "VCC"):
        return "vcc"
    if name == "GND":
        return "gnd"
    if name.startswith("#"):
        name = "n_" + name[1:]
    name = name.replace("#", "_")
    return f"{board}_{name}" if own else name


# ---- Writing the circuit ------------------------------------------------


def ron_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def pins_ron(pins):
    return "{ " + ", ".join(f"{ron_str(k)}: {ron_str(v)}" for k, v in pins.items()) + " }"


class Circuit:
    """The parts and nets being gathered, and where to put them."""

    def __init__(self):
        self.parts = {}
        self.nets = {}
        self.at = {}

    def net(self, name, width=1):
        self.nets[name] = max(width, self.nets.get(name, 1))
        return name

    def part(self, name, kind, pins, pos, extra=""):
        for net in pins.values():
            self.net(net)
        self.parts[name] = (kind, pins, pos, extra)
        return name

    def tap(self, name, lines, bus, pos, width=None):
        """A bus tap joining single lines to a bus net, either way."""
        fields = ", ".join("1" for _ in lines)
        pins = {f"f{i}": line for i, line in enumerate(lines)}
        pins["bus"] = bus
        self.net(bus, len(lines) if width is None else width)
        self.part(name, f"Tap(fields: [{fields}])", pins, pos, ", fan: Left, label: Hidden")
        return bus

    def write(self, out, name, description, drawings, panel=None):
        print("// Generated by build.py from the EPROMINT schematics; see README.md.", file=out)
        print("Circuit(", file=out)
        print("    format_version: 4,", file=out)
        print(f"    name: {ron_str(name)},", file=out)
        print(f"    description: {ron_str(description)},", file=out)
        print("    nets: {", file=out)
        for net in sorted(self.nets):
            print(f"        {ron_str(net)}: {self.nets[net]},", file=out)
        print("    },", file=out)
        print("    parts: {", file=out)
        for part in sorted(self.parts):
            kind, pins, pos, extra = self.parts[part]
            print(
                f"        {ron_str(part)}: (kind: {kind}, pins: {pins_ron(pins)}, "
                f"pos: ({pos[0]}, {pos[1]}){extra}),",
                file=out,
            )
        print("    },", file=out)
        if drawings:
            print("    drawings: [", file=out)
            for shape, pos, size in drawings:
                print(f"        (shape: Text(text: {ron_str(shape)}, size: {size}), pos: ({pos[0]}, {pos[1]})),", file=out)
            print("    ],", file=out)
        if panel:
            color, parts, texts = panel
            print("    panel: (", file=out)
            print(f"        color: {ron_str(color)},", file=out)
            print("        parts: {", file=out)
            for part, (pos, label, at) in parts.items():
                print(
                    f"            {ron_str(part)}: (pos: ({pos[0]}, {pos[1]}), "
                    f"label: {ron_str(label)}, label_at: {at}),",
                    file=out,
                )
            print("        },", file=out)
            print("        drawings: [", file=out)
            for text, pos, size in texts:
                print(
                    f"            (shape: Text(text: {ron_str(text)}, size: {size}), "
                    f"pos: ({pos[0]}, {pos[1]})),",
                    file=out,
                )
            print("        ],", file=out)
            print("    ),", file=out)
        print(")", file=out)


def chip_pins(our_name, by_pin, ref):
    """A chip's pins mapped to nets, by pin number."""
    names = PINOUTS[our_name].split()
    pins = {}
    for number, net in by_pin.get(ref, {}).items():
        n = int(number)
        if n > len(names):
            continue
        name = names[n - 1].lstrip(">}%=")
        if name in ("VCC", "GND", "NC"):
            continue
        pins[name] = net
    return pins


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--source", required=True, help="a checkout of the EPROMINT repository")
    ap.add_argument("--out", default="-", help="where to write the circuit")
    args = ap.parse_args()

    circuit = Circuit()
    gnd, vcc = circuit.net("gnd"), circuit.net("vcc")
    circuit.part("gnd_source", 'Constant(value: "0")', {"out": gnd}, (0, 0), ", label: Hidden")
    circuit.part("vcc_source", 'Constant(value: "1")', {"out": vcc}, (0, 4), ", label: Hidden")

    # Each board is read, then its chips are laid out in a block of
    # columns of its own, with its name over it.
    drawings = []
    pulls = {}
    column_x = 10
    read = {}
    for board, path in BOARDS.items():
        base = f"{args.source}/{path}"
        lib = read_lib(base + "-cache.lib")
        sch = read_sch(base + ".sch")
        read[board] = (lib, sch, *netlist(sch, lib, board))
    # One name for each net that carries several, so that the nets of
    # every one of those names become one net here.
    names = Union()
    for *_, same in read.values():
        for group in same:
            first, *rest = sorted(group)
            for other in rest:
                names.join(first, other)
    for *_, same in read.values():
        for group in same:
            for name in group:
                ONE_NAME[name] = names.find(name)
    # A signal passes between boards on a connector, so a name that two
    # boards have on a connector of theirs is the same signal on both.
    # The sequencer calls its microcode outputs both ALU_OP0 and BUS4 and
    # the ALU board calls them ALU_OP0, so this counts the one name both
    # of them end up with.
    seen_on = defaultdict(set)
    for board, (_, _, nets, _) in read.items():
        for raw, pins in nets.items():
            if any(ref.startswith("J") for ref, _ in pins):
                seen_on[ONE_NAME.get(raw, raw)].add(board)
    BETWEEN_BOARDS.update(
        (board, raw) for raw, boards in seen_on.items() if len(boards) > 1 for board in boards
    )
    for board in BOARDS:
        lib, sch, nets, _ = read[board]
        by_pin = defaultdict(dict)
        for raw, pins in nets.items():
            for ref, number in pins:
                by_pin[ref][number] = circuit.net(net_name(raw, board))

        drawings.append((board.upper(), (column_x, 0), 2.0))
        placed, x, y = 0, column_x, 6
        done = set()
        for c in sorted(sch[0], key=lambda c: c["ref"] or ""):
            ref, value = c["ref"], c["value"]
            if ref in done:
                continue
            name = f"{board}_{ref}"
            pos = (x, y)

            if value == "74AHC1G125":
                # A single buffer, always enabled: pin 2 in, pin 4 out.
                done.add(ref)
                pins = by_pin[ref]
                if "2" in pins and "4" in pins:
                    circuit.part(name, "Buffer()", {"in": pins["2"], "out": pins["4"]}, pos)
                    placed += 1
                    y += 26
                continue

            if ref.startswith("SW"):
                # The reset switch puts the supply on the sequencer's
                # reset line, where a capacitor does the same at power-on.
                done.add(ref)
                pins = by_pin[ref]
                if "1" in pins:
                    circuit.part(
                        f"{board}_{value or ref}".lower(),
                        "Button()",
                        {"out": pins["1"]},
                        (0, 186),
                        ", label: Above",
                    )
                continue

            if ref.startswith("R"):
                # A resistor to the supply or to ground is a pull-up or a
                # pull-down; the rest are the power supply's own.
                ends = list(by_pin[ref].values())
                if len(ends) == 2:
                    for a, b in (ends, ends[::-1]):
                        if a in (vcc, gnd) and b not in (vcc, gnd):
                            kind = "PullUp()" if a == vcc else "PullDown()"
                            pulls[b] = kind
                done.add(ref)
                continue

            if (board, ref) in ROMS:
                image, width = ROMS[(board, ref)]
                done.add(ref)
                sym = lib[c["lib"]]
                nets_of = {p[1]: by_pin[ref].get(p[0]) for p in sym}
                addr = [nets_of.get(f"A{i}") or gnd for i in range(width)]
                # A RAM calls its data pins Q and its chip select ~CS.
                data = [nets_of.get(f"D{i}") or nets_of.get(f"Q{i}") or f"{name}_d{i}" for i in range(8)]
                write = nets_of.get("~WE")
                circuit.tap(f"{name}_addr", addr, f"{name}_a", (pos[0] - 6, pos[1]), width)
                circuit.tap(f"{name}_data", data, f"{name}_d", (pos[0] + 8, pos[1]), 8)
                # A RAM comes up with whatever the chip happens to hold,
                # arbitrary but settled; here an unwritten cell would be
                # unknown instead and would spread through the machine, so
                # the RAM starts as zeros.
                holds = f'image: "roms/{image}", ' if image else f'contents: "{1 << width}*00", '
                memory = "Ram" if write else "Rom"
                wiring = {
                    "a": f"{name}_a",
                    "d": f"{name}_d",
                    "ce_n": nets_of.get("~CE") or nets_of.get("~CS") or gnd,
                    "oe_n": nets_of.get("~OE") or gnd,
                }
                if write:
                    wiring["we_n"] = write
                circuit.part(
                    name,
                    f"{memory}(addr_width: {width}, data_width: 8, {holds}interface: Bus)",
                    wiring,
                    pos,
                )
            elif value in CHIPS:
                done.add(ref)
                our = CHIPS[value]
                family = next((f for p, f in FAMILY.items() if value.startswith(p)), "HCT")
                pins = chip_pins(our, by_pin, ref)
                if not pins:
                    continue
                circuit.part(
                    name,
                    f'Chip(name: "{our}", params: {{ "family": "{family}" }})',
                    pins,
                    pos,
                )
            else:
                continue

            placed += 1
            y += 26
            if y > 140:
                y, x = 6, x + 22
        column_x = x + 40
        print(f"{board}: {placed} chips", file=sys.stderr)

    for i, (net, kind) in enumerate(sorted(pulls.items())):
        circuit.part(f"pull_{net}", kind, {"out": net}, (0, 10 + 4 * i), ", label: Hidden")
    print(f"{len(pulls)} pull-ups and pull-downs", file=sys.stderr)
    return circuit, drawings


def surroundings(circuit, drawings):
    """What the boards plug into: the clock and the display.

    The real machine takes its clock and reset on a connector and writes
    to a 256 x 64 VFD; here an SSD1306 OLED behind a latch stands in for
    the display (see README.md).
    """
    gnd, vcc = "gnd", "vcc"
    x = 0
    drawings.append(("CLOCK, RESET AND DISPLAY", (x, 150), 2.0))

    circuit.part("clock", 'Clock(frequency: "1MHz")', {"out": "sequencer_CLK"}, (x, 156))
    # Nothing here asks the CPU to wait.
    circuit.part("wait_off", 'Constant(value: "1")', {"out": "sequencer_n_WAIT"}, (x, 172))

    # The display: a transparent latch on select line 2 (0x8020), which
    # only the memory board has, so it is one of that board's own names.
    # takes the byte as the write ends, and an OLED on four of its bits.
    circuit.part(
        "display_le",
        'Chip(name: "7402", params: { "family": "HCT" })',
        {"1A": "memio_n_S2", "1B": "n_WR_M", "1Y": "display_le"},
        (x + 14, 180),
    )
    latch = {"~OE": gnd, "LE": "display_le"}
    for i in range(8):
        latch[f"{i + 1}D"] = f"D{i}"
    for i, pin in enumerate(["oled_cs", "oled_dc", "oled_sck", "oled_mosi"]):
        latch[f"{i + 1}Q"] = pin
    circuit.part("display_latch", 'Chip(name: "74573", params: { "family": "HCT" })', latch, (x + 26, 180))
    circuit.part(
        "oled",
        'Chip(name: "oled", params: { "bus": "spi", "width": "128", "height": "64" })',
        {"cs": "oled_cs", "dc": "oled_dc", "sck": "oled_sck", "mosi": "oled_mosi"},
        (x + 40, 180),
    )
    # The front panel: what there is to look at and the one thing to
    # press. The reset button comes from the sequencer's own schematic.
    return (
        "#101418",
        {
            "oled": ((3, 5), "", "Below"),
            "sequencer_reset": ((3, 23), "RESET", "Right"),
        },
        [
            ("EPROMINT", (3, 1), 2.5),
            ("an 8-bit CPU made of EPROM lookup tables", (3, 3), 1.0),
        ],
    )


if __name__ == "__main__":
    circuit, drawings = main()
    panel = surroundings(circuit, drawings)
    out = sys.stdout
    args_out = sys.argv[sys.argv.index("--out") + 1] if "--out" in sys.argv else "-"
    if args_out != "-":
        out = open(args_out, "w", newline="\n")
    text = io.StringIO()
    circuit.write(
        text,
        "eprommint",
        "EPROMINT: an 8-bit CPU whose ALU, addressing and sequencing are EPROM lookup tables",
        drawings,
        panel,
    )
    out.write(colored(text.getvalue(), "eprommint"))
