#!/usr/bin/env python3
"""Generates the Altair 8800 (altair8800.ron) and the 8 KiB its memory
starts with (memory.bin, assembled from program.asm).

Run it from anywhere: python3 build.py

The machine has the parts of a MITS Altair 8800 of 1975, on cards on one
bus. This one has simpler glue than the TTL of the real one:

* Processor: an 8080 at 2 MHz. A latch keeps the status word that comes
  with SYNC. Pull-ups hold the buses when nothing drives them, so a halt
  lights every address lamp and an interrupt with nothing on the bus
  reads FF, a RST 7.
* Front panel: it works the processor through READY. With RUN off, READY
  is 0 and the processor waits in the middle of a machine cycle, with its
  address, data and status standing on the lamps.
    - SINGLE STEP lets one machine cycle go by.
    - EXAMINE takes the bus from the memory for three cycles and gives
      the processor a JMP to the address on the switches. EXAMINE NEXT
      gives it a NOP. Either way the processor's own program counter
      then has the address.
    - DEPOSIT puts the low eight switches on the bus and writes the
      memory, while the processor waits. DEPOSIT NEXT examines the next
      address first.
  Everything on the panel moves as phi1 rises.
* Memory: 8 KiB at 0000-1FFF, each 1 KiB of which PROTECT write-protects.
* Input and output: the sense switches (A15 to A8) at port FF, and an
  88-2SIO's 6850 at ports 10 and 11, with its interrupt.
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# ---- Assembler --------------------------------------------------------------

REGS = "B C D E H L M A".split()
PAIRS = {"B": 0, "D": 1, "H": 2, "SP": 3, "PSW": 3}
CONDS = "NZ Z NC C PO PE P M".split()
ALU = "ADD ADC SUB SBB ANA XRA ORA CMP".split()
ALU_IMM = "ADI ACI SUI SBI ANI XRI ORI CPI".split()
PLAIN = {
    "NOP": 0x00, "RLC": 0x07, "RRC": 0x0F, "RAL": 0x17, "RAR": 0x1F, "DAA": 0x27, "CMA": 0x2F, "STC": 0x37,
    "CMC": 0x3F, "HLT": 0x76, "RET": 0xC9, "XTHL": 0xE3, "PCHL": 0xE9, "XCHG": 0xEB, "DI": 0xF3, "SPHL": 0xF9,
    "EI": 0xFB,
}
ADDRESS = {"SHLD": 0x22, "LHLD": 0x2A, "STA": 0x32, "LDA": 0x3A, "JMP": 0xC3, "CALL": 0xCD}
PAIRED = {"DAD": 0x09, "INX": 0x03, "DCX": 0x0B, "STAX": 0x02, "LDAX": 0x0A, "POP": 0xC1, "PUSH": 0xC5}


def encode(op, args):
    """An instruction's first byte, and what follows it: a value of one or
    two bytes, as (text, bytes), or None."""
    if op in PLAIN:
        return PLAIN[op], None
    if op in ADDRESS:
        return ADDRESS[op], (args[0], 2)
    if op in PAIRED:
        return PAIRED[op] | PAIRS[args[0]] << 4, None
    if op in ALU:
        return 0x80 | ALU.index(op) << 3 | REGS.index(args[0]), None
    if op in ALU_IMM:
        return 0xC6 | ALU_IMM.index(op) << 3, (args[0], 1)
    if op == "MOV":
        return 0x40 | REGS.index(args[0]) << 3 | REGS.index(args[1]), None
    if op == "MVI":
        return 0x06 | REGS.index(args[0]) << 3, (args[1], 1)
    if op == "LXI":
        return 0x01 | PAIRS[args[0]] << 4, (args[1], 2)
    if op in ("INR", "DCR"):
        return (0x04 if op == "INR" else 0x05) | REGS.index(args[0]) << 3, None
    if op in ("IN", "OUT"):
        return 0xDB if op == "IN" else 0xD3, (args[0], 1)
    if op == "RST":
        return 0xC7 | int(args[0]) << 3, None
    if op[0] in "JCR" and op[1:] in CONDS:
        base, size = {"J": (0xC2, 2), "C": (0xC4, 2), "R": (0xC0, 0)}[op[0]]
        return base | CONDS.index(op[1:]) << 3, (args[0], 2) if size else None
    raise ValueError(op)


def split_args(text):
    return [a.strip() for a in re.findall(r"""(?:"[^"]*"|'[^']*'|[^,"'])+""", text)]


def assemble(text):
    """The bytes of `text`, by address: two passes."""
    names = {}

    def value(s):
        if re.fullmatch(r"'.'", s):
            return ord(s[1])
        if re.fullmatch(r"\d[0-9A-F]*H", s):
            return int(s[:-1], 16)
        if s.isdigit():
            return int(s)
        return names[s]

    out = {}
    for last in (False, True):
        at = 0
        for n, raw in enumerate(text.splitlines(), 1):
            line = re.match(r"""(?:"[^"]*"|'.'|[^;"'])*""", raw)[0].rstrip()
            m = re.match(r"(\w+)\s+EQU\s+(\S+)", line)
            if m:
                names[m[1]] = value(m[2])
                continue
            m = re.match(r"(?:(\w+):)?\s*(?:(\w+)\s*(.*))?$", line)
            if m is None:
                raise SystemExit(f"program.asm:{n}: cannot read {raw!r}")
            label, op, args = m[1], m[2], split_args(m[3] or "")
            if label:
                names[label] = at
            if op == "ORG":
                at = value(args[0])
            elif op == "DB":
                for a in args:
                    for b in a[1:-1].encode() if a[0] == '"' else [value(a)]:
                        out[at] = b
                        at += 1
            elif op:
                try:
                    code, rest = encode(op, args)
                    v = value(rest[0]) if rest and last else 0
                except (ValueError, KeyError) as e:
                    raise SystemExit(f"program.asm:{n}: {e} in {raw.strip()!r}") from None
                out[at] = code
                at += 1
                for i in range(rest[1] if rest else 0):
                    out[at] = v >> 8 * i & 0xFF
                    at += 1
    return out


# ---- Schematic --------------------------------------------------------------
#
# A frame for each section of the machine. A signal is a tunnel: a short
# stub at each pin it reaches, labelled with its name. Only what goes
# straight from one part to the next beside it is a wire.

WIDTHS = {
    "addr": 16, "data": 8, "phase": 2, "status": 8, "low": 8, "high": 8, "sw": 16, "sw_lo": 8, "sw_hi": 8,
    "keys": 7, "now": 7, "was": 7, "not_was": 7, "pressed": 7, "seq": 2, "jam_sel": 2, "jam_byte": 8,
    "ram_a": 13, "page": 3, "block": 3, "port": 7, "jmp": 8, "nop_code": 8,
    "ff": 8, "sio": 7, "top_lamps": 18, "low_lamps": 18, "one2": 2,
}

# Signals drawn as wires.
LOCAL = set()

GATE = {n: {**{f"in{i}": (0, 1 + 2 * i, "L") for i in range(n)}, "out": (4, n, "R")} for n in (2, 3, 4)}


def local(*names):
    LOCAL.update(names)


def tunnel_width(label):
    return max(3, -(-(len(label) + 3) // 2))


class Part:
    def __init__(self, name, kind, size, pins, conns, extra="", named=()):
        self.name, self.kind, self.conns, self.extra = name, kind, conns, extra
        (self.w, self.h), self.pins = size, pins
        # Pins whose stub is on the signal's own net, which keeps its name.
        self.named = set(named)

    def stubs(self, side):
        return [n for p, n in self.conns.items() if n not in LOCAL and self.pins[p][2] == side]

    def ext(self, side):
        """How far the part's stubs reach out from its side."""
        n = self.stubs(side)
        if side == "B":
            return 2 + 2 * len(n) if n else 0
        reach = [2 + (3 if s in ("one", "zero") else tunnel_width(s)) for s in n]
        if side == "L":
            # The stubs below go out to the left too.
            reach += [2 + tunnel_width(s) - self.pins[p][0] for p, s in self.conns.items()
                      if s not in LOCAL and self.pins[p][2] == "B"]
        return max(reach, default=0)

    def room(self):
        return 0 if "label: Hidden" in self.extra else 2


def gate(name, kind, inputs, out):
    n = len(inputs)
    count = f"inputs: {n}" if n > 2 else ""
    conns = {f"in{i}": s for i, s in enumerate(inputs)}
    return Part(name, f"{kind}({count})", (4, 2 * n), GATE[n], {**conns, "out": out}, ", label: Hidden", ["out"])


def inverter(name, a, y):
    w = WIDTHS.get(a, 1)
    return Part(name, f"Not({f'width: {w}' if w > 1 else ''})", (3, 2), {"in": (0, 1, "L"), "out": (3, 1, "R")},
                {"in": a, "out": y}, ", label: Hidden", ["out"])


def flipflop(name, d, clk, q):
    pins = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 1, "R")}
    return Part(name, 'DFlipFlop(initial: "0")', (5, 4), pins, {"d": d, "clk": clk, "q": q}, "", ["q"])


def register(name, d, clk, q, en=None):
    pins = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (5, 2, "R"), "en": (1, 4, "B")}
    conns = {"d": d, "clk": clk, "q": q}
    if en:
        conns["en"] = en
    return Part(name, f'Register(width: {WIDTHS[q]}, initial: "0")', (5, 4), pins, conns, "", ["q"])


def source(name, kind, out, h=2, **kw):
    return Part(name, kind, (3, h), {"out": (3, h // 2, "R")}, {"out": out}, kw.get("extra", ""),
                [] if kind.startswith("PullUp") else ["out"])


def key(name, out, color):
    """A momentary paddle."""
    return Part(f"{name}_key", "Button", (3, 4), {"out": (3, 2, "R")}, {"out": out},
                f', style: Paddle, color: "{color}"', ["out"])


def constant(name, value, out):
    w = WIDTHS[out]
    return source(name, f'Constant(width: {w}, value: "{value}")', out, extra=", label: Hidden")


def buffer(name, a, en, y):
    pins = {"in": (0, 1, "L"), "out": (3, 1, "R"), "en": (1, 2, "B")}
    return Part(name, "TriState(width: 8)", (3, 2), pins, {"in": a, "en": en, "out": y})


def tap(name, bus, fields, merge=False):
    """A bus tap drawn as a fan, from (signal, width) fields, the least
    significant first and at the top. A merge is mirrored."""
    pins = {"bus": (2 if merge else 0, 1, "R" if merge else "L")}
    for i in range(len(fields)):
        pins[f"f{i}"] = (0 if merge else 2, 3 + 2 * i, "L" if merge else "R")
    conns = {"bus": bus, **{f"f{i}": s for i, (s, _) in enumerate(fields) if s}}
    named = ["bus"] if merge else [p for p in conns if p != "bus"]
    extra = ", fan: Left, label: Hidden" + (", mirror: true" if merge else "")
    kind = f"Tap(fields: [{', '.join(str(w) for _, w in fields)}])"
    return Part(name, kind, (2, 2 * len(fields) + 2), pins, conns, extra, named)


class Board:
    def __init__(self):
        self.nets, self.parts, self.boxes, self.drawings = {}, [], [], []

    def add(self, p, x, y):
        """Places `p` with its top left at (x, y), and a stub at each pin
        of a signal that is not a wire."""
        pins = {}
        # Stubs below the part go a row lower for each pin further right.
        below = sorted((p.pins[pin][0], pin) for pin, s in p.conns.items() if s not in LOCAL and p.pins[pin][2] == "B")
        depth = {pin: 2 + 2 * j for j, (_, pin) in enumerate(below)}
        for pin, signal in p.conns.items():
            wire = signal in LOCAL or pin in p.named
            net = signal if wire else f"{p.name}_{pin}_pin"
            pins[pin] = net
            self.nets.setdefault(net, WIDTHS.get(signal, 1))
            if signal not in LOCAL:
                px, py, side = p.pins[pin]
                # Tunnels go by the net of the first of them by name: the one
                # on the signal's own net, as `~` sorts last.
                self.stub(signal if pin in p.named else f"~{p.name}_{pin}", signal, net, x + px, y + py, side, depth.get(pin, 0))
        self.parts.append((p.name, p.kind, pins, (x, y), p.extra))
        self.boxes.append((p.name, x, y - p.room(), x + p.w, y + p.h))

    def stub(self, name, signal, net, px, py, side, depth):
        if signal in ("one", "zero"):
            kind, pin = f'Constant(value: "{int(signal == "one")}")', "out"
            w, turn, extra = 3, 180 * (side == "R"), ", label: Hidden"
        else:
            width = WIDTHS.get(signal, 1)
            kind, pin = f'Tunnel(label: "{signal}"' + (f", width: {width})" if width > 1 else ")"), "p"
            w, turn, extra = tunnel_width(signal), 180 * (side != "R"), ""
        x = px + 2 if side == "R" else px - 2 - w
        # Below the pin and to its left, its wire turning the corner.
        y = py + depth if side == "B" else py - 1
        if turn:
            extra = f", rotation: {turn}" + extra
        self.parts.append((name, kind, {pin: net}, (x, y), extra))
        self.boxes.append((name, x, y, x + w, y + 2))

    def row(self, items, x, y, gap=3):
        """Places parts left to right, each (part, dy) at y + dy; returns
        the right edge."""
        for p, dy in items:
            x += p.ext("L")
            self.add(p, x, y + dy + p.room())
            x += p.w + p.ext("R") + gap
        return x - gap

    def column(self, parts, x, y, gap=2):
        """Stacks parts, their left edges in line; returns the right edge."""
        left = max(p.ext("L") for p in parts)
        for p in parts:
            self.add(p, x + left, y + p.room())
            y += p.room() + p.h + p.ext("B") + gap
        return x + left + max(p.w + p.ext("R") for p in parts)

    def section(self, title, build, x, y):
        """Builds a section with `build(x, y)` and frames it, its corner at
        (x, y); returns the frame's right and bottom edges."""
        first = len(self.boxes)
        build(x + 2, y + 5)
        boxes = self.boxes[first:]
        right, bottom = max(b[3] for b in boxes) + 2, max(b[4] for b in boxes) + 2
        self.drawings.append(f'(shape: Text(text: "{title}", size: 1.5), pos: ({x}, {y}))')
        self.drawings.append(f'(shape: Rect(size: ({right - x}, {bottom - y - 3})), pos: ({x}, {y + 3}), color: "grey")')
        return right, bottom

    def check(self):
        """Fails if any two parts overlap."""
        boxes = sorted(self.boxes, key=lambda b: b[1])
        for i, a in enumerate(boxes):
            for b in boxes[i + 1:]:
                if b[1] >= a[3]:
                    break
                if a[2] < b[4] and b[2] < a[4]:
                    raise SystemExit(f"{a[0]} overlaps {b[0]}")

    def ron(self):
        out = ["    nets: {"]
        items = list(self.nets.items())
        for i in range(0, len(items), 6):
            out.append("        " + " ".join(f'"{n}": {w},' for n, w in items[i:i + 6]))
        out += ["    },", "    parts: {"]
        for name, kind, pins, pos, extra in self.parts:
            pin_text = ", ".join(f'"{p}": "{n}"' for p, n in pins.items())
            out.append(f'        "{name}": (kind: {kind}, pins: {{ {pin_text} }}, pos: {pos}{extra}),')
        out += ["    },", "    drawings: ["]
        out += [f"        {d}," for d in self.drawings]
        out.append("    ],")
        return "\n".join(out)


# ---- The machine ------------------------------------------------------------


def clock_section(b, x, y):
    # phi1 in the first quarter of each 500 ns, phi2 in the third. The
    # count starts in the last, so that phi1's first rise is a clean one.
    local("clk", "phase")
    counter = {"clk": (0, 3, "L"), "q": (7, 1, "R")}
    decoder = {"in": (0, 4, "L"), "out0": (5, 1, "R"), "out2": (5, 5, "R")}
    b.row([
        (source("clock", 'Clock(frequency: "8MHz")', "clk"), 2),
        (Part("phase_count", 'Counter(width: 2, initial: "3")', (7, 4), counter, {"clk": "clk", "q": "phase"}), 0),
        (Part("phases", "Decoder(select: 2)", (5, 8), decoder, {"in": "phase", "out0": "phi1", "out2": "phi2"},
              "", ["out0", "out2"]), 0),
    ], x, y)


def processor_section(b, x, y):
    local("status")
    left = {"phi1": 4, "phi2": 6, "ready": 8, "int": 12}
    right = {"d": 1, "a": 3, "sync": 5, "dbin": 7, "wr_n": 9, "wait": 11, "hlda": 13, "inte": 15}
    pins = {**{p: (0, y, "L") for p, y in left.items()}, **{p: (9, y, "R") for p, y in right.items()},
            "reset": (4, 16, "B")}
    nets = {p: p for p in pins}
    nets.update({"d": "data", "a": "addr"})
    b.row([(Part("cpu", 'Chip(name: "i8080")', (9, 16), pins, nets, "", right), 0)], x, y)
    b.column([source("data_pull", "PullUp(width: 8)", "data"), source("addr_pull", "PullUp(width: 16)", "addr"),
              inverter("wr_inv", "wr_n", "wr"), inverter("int_inv", "irq_n", "int")], x + 27, y)
    # The status word is on the data bus with SYNC.
    b.row([
        (register("status_latch", "data", "phi1", "status", en="sync"), 0),
        (tap("status_split", "status", [(s, 1) for s in "inta wo_n stack hlta out m1 inp memr".split()]), 1),
    ], x + 43, y)


def switches_section(b, x, y):
    sw = {"out": (48, 2, "R")}
    x1 = b.row([
        (Part("switches", 'Input(width: 16, initial: "0")', (48, 4), sw, {"out": "sw"},
              ", style: Toggle, spacing: 1.0", ["out"]), 0),
    ], x, y)
    b.row([(tap("sw_split", "sw", [("sw_lo", 8), ("sw_hi", 8)]), 0)], x1 + 4, y)
    # The keys, seen on one phi1 and the next: `pressed` is up for one
    # period as each goes down.
    local("keys", "not_was")
    names = "run stop step examine examine_next deposit deposit_next".split()
    y += 12
    for i, n in enumerate(names):
        b.add(key(n, f"key_{n}", "red" if n in ("run", "stop") else "white"), x + 18 * (i // 4), y + 7 * (i % 4))
    both = {"in0": (0, 1, "L"), "in1": (0, 3, "L"), "out": (4, 2, "R")}
    now = ["run_now", "stop_now", "", "", "", "dep_now", "depnext_now"]
    hits = ["", "", "step_hit", "ex_hit", "exnext_hit", "", "depnext_hit"]
    x = b.row([
        (tap("keys_join", "keys", [(f"key_{n}", 1) for n in names], merge=True), 0),
        (register("now_reg", "keys", "phi1", "now"), -2),
        (register("was_reg", "now", "phi1", "was"), -2),
        (inverter("not_was_inv", "was", "not_was"), 2),
        (Part("press_gate", "And(width: 7)", (4, 4), both, {"in0": "now", "in1": "not_was", "out": "pressed"},
              ", label: Hidden", ["out"]), 0),
        (tap("now_split", "now", [(n, 1) for n in now]), 0),
        (tap("was_split", "was", [("", 6), ("depnext_was", 1)]), 0),
        (tap("pressed_split", "pressed", [(n, 1) for n in hits]), 0),
    ], x + 38, y)
    for i, (n, net) in enumerate([("reset", "reset"), ("protect", "protect"), ("unprotect", "unprotect")]):
        b.add(key(n, net, "white"), x + 4, y + 7 * i)


def run_section(b, x, y):
    """READY: running, stepping, or taking the panel's own bytes."""
    local("stopping", "going", "not_stopping", "run_d", "step_on", "step_d", "nop_ask", "nop_set", "nop_on", "nop_d")
    b.row([(gate("stop_gate", "And", ["stop_now", "sync", "m1"], "stopping"), 0),
           (inverter("stopping_inv", "stopping", "not_stopping"), 2),
           (gate("run_gate", "And", ["not_stopping", "going"], "run_d"), 2),
           (flipflop("run_flop", "run_d", "phi2", "running"), 1)], x, y)
    b.add(gate("going_gate", "Or", ["run_now", "running"], "going"), x + 8, y + 9)
    y += 16
    b.row([(gate("step_hold", "And", ["stepping", "not_sync"], "step_on"), 0),
           (gate("step_gate", "Or", ["step_on", "step_hit"], "step_d"), 1),
           (flipflop("step_flop", "step_d", "phi1", "stepping"), 0)], x, y, gap=4)
    b.row([(gate("nop_ask_gate", "Or", ["exnext_hit", "depnext_hit"], "nop_ask"), 0),
           (gate("nop_set_gate", "And", ["nop_ask", "idle"], "nop_set"), 1),
           (gate("nop_gate", "Or", ["nop_set", "nop_on"], "nop_d"), 2),
           (flipflop("nop_flop", "nop_d", "phi1", "nop"), 1)], x, y + 9, gap=4)
    b.row([(gate("nop_hold", "And", ["nop", "not_sync"], "nop_on"), 0)], x + 9, y + 15)
    x += 58
    y -= 16
    b.column([gate("idle_gate", "And", ["wait", "m1"], "idle"), inverter("sync_inv", "sync", "not_sync"),
              gate("jam_gate", "Or", ["seq0", "seq1", "nop"], "jam"),
              gate("ready_gate", "Or", ["running", "stepping", "jam"], "ready")], x, y)


def jam_section(b, x, y):
    """The bytes the panel puts on the bus: a JMP to the switches, a NOP,
    or the byte to deposit."""
    local("seq_load", "seq_en", "seq", "dep_later", "deposit_any", "jam_byte", "one2", "nop_code", "jmp",
          "jam_en", "not_nop")
    counter = {"d": (0, 1, "L"), "clk": (0, 3, "L"), "q": (7, 1, "R"), "load": (1, 4, "B"), "en": (3, 4, "B")}
    b.column([constant("seq_first", "1", "one2")], x, y)
    seq = Part("jam_count", 'Counter(width: 2, initial: "0")', (7, 4), counter,
               {"d": "one2", "clk": "phi1", "q": "seq", "load": "ex_ok", "en": "seq_go"})
    x1 = b.row([(seq, 0), (tap("seq_split", "seq", [("seq0", 1), ("seq1", 1)]), 2)], x, y)
    b.column([gate("examine_gate", "And", ["ex_hit", "idle"], "ex_ok"),
              gate("seq_gate", "And", ["seq_any", "sync"], "seq_go"),
              gate("seq_any_gate", "Or", ["seq0", "seq1"], "seq_any")], x1 + 4, y)
    x = x1 + 28
    b.row([(inverter("nop_inv", "nop", "not_nop"), 6),
           (gate("deposit_later", "And", ["depnext_now", "depnext_was", "not_nop"], "dep_later"), 2),
           (gate("deposit_any_gate", "Or", ["dep_now", "dep_later"], "deposit_any"), 4),
           (gate("deposit_gate", "And", ["idle", "deposit_any"], "deposit"), 5),
           (gate("panel_gate", "Or", ["jam", "deposit"], "panel"), 5)], x, y)
    # The memory lets go of the bus as `panel` rises, and the panel takes
    # it from the next phi2: until then the memory may still be on it.
    right = b.row([(gate("sel_gate", "Or", ["seq1", "deposit"], "sel1"), 0),
                   (tap("sel_join", "jam_sel", [("seq0", 1), ("sel1", 1)], merge=True), 0),
                   (flipflop("panel_flop", "panel", "phi2", "panel_on"), -1),
                   (gate("jam_drive_gate", "And", ["dbin", "panel", "panel_on"], "jam_drive"), 0),
                   (gate("write_gate", "And", ["deposit", "panel_on"], "dep_write"), 0)], x, y + 14)
    x = right + 5
    b.column([constant("nop_byte", "0x00", "nop_code"), constant("jmp_byte", "0xc3", "jmp")], x, y, gap=0)
    mux = {**{f"in{i}": (0, 1 + 2 * i, "L") for i in range(4)}, "out": (5, 4, "R"), "sel": (2, 8, "B")}
    b.row([(Part("jam_mux", "Mux(width: 8, select: 2)", (5, 8), mux,
                 {"in0": "nop_code", "in1": "jmp", "in2": "sw_lo", "in3": "sw_hi", "sel": "jam_sel",
                  "out": "jam_byte"}), -2),
           (buffer("jam_buffer", "jam_byte", "jam_drive", "data"), 1)], x + 7, y)


def lamps_section(b, x, y):
    local("top_lamps", "low_lamps")
    lamps = 'Chip(name: "led_matrix", params: { "cols": "18", "order": "msb", "size": "3", "color": "red" })'
    pins = {"in": (0, 2, "L")}
    top = ["inta", "wo_n", "stack", "hlta", "out", "m1", "inp", "memr", "prot", "inte"]
    b.row([(tap("top_join", "top_lamps", [("data", 8)] + [(s, 1) for s in top], merge=True), 3),
           (Part("status_lamps", lamps, (57, 4), pins, {"in": "top_lamps"}), 0)], x, y)
    b.row([(tap("low_join", "low_lamps", [("addr", 16), ("hlda", 1), ("wait", 1)], merge=True), 3),
           (Part("address_lamps", lamps, (57, 4), pins, {"in": "low_lamps"}), 0)], x, y + 29)


def memory_section(b, x, y):
    local("page", "block", "store_cpu", "store")
    decoder = {"in": (0, 8, "L"), "out0": (5, 1, "R")}
    x1 = b.row([
        (tap("ram_tap", "addr", [("ram_a", 13), ("page", 3)]), 0),
        (Part("page_decode", "Decoder(select: 3)", (5, 16), decoder, {"in": "page", "out0": "ram_sel"}, "", ["out0"]),
         -2),
    ], x, y)
    ram = {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B"),
           "oe": (3, 6, "B")}
    b.row([(Part("ram", 'Ram(addr_width: 13, data_width: 8, image: "memory.bin")', (5, 6), ram,
                 {"addr": "ram_a", "d": "data", "clk": "phi2", "q": "data", "we": "ram_we", "oe": "ram_oe"}), 0)],
          x1 + 5, y)
    x2 = x1 + 34
    b.row([(inverter("out_inv", "out", "not_out"), 0), (inverter("prot_inv", "prot_bit", "writable"), 0),
           (inverter("panel_inv", "panel", "not_panel"), 0)], x2, y)
    b.row([(gate("store_cpu_gate", "And", ["wr", "not_out"], "store_cpu"), 0),
           (gate("store_gate", "Or", ["store_cpu", "dep_write"], "store"), 1),
           (gate("ram_we_gate", "And", ["store", "ram_sel", "writable"], "ram_we"), 2)], x2, y + 5)
    b.row([(gate("ram_oe_gate", "And", ["memr", "dbin", "ram_sel", "not_panel"], "ram_oe"), 0)], x2, y + 15)
    # A bit for each 1 KiB: PROTECT and UNPROTECT write it.
    x3 = x2 + 62
    b.row([(tap("block_tap", "addr", [("", 10), ("block", 3), ("", 3)]), 0),
           (Part("protection", 'Ram(addr_width: 3, data_width: 1, contents: "8*0")', (5, 6), ram,
                 {"addr": "block", "d": "protect", "clk": "phi2", "q": "prot_bit", "we": "prot_we", "oe": "one"},
                 "", ["q"]), 0)], x3, y)
    b.row([(gate("prot_key_gate", "Or", ["protect", "unprotect"], "prot_key"), 0),
           (gate("prot_we_gate", "And", ["prot_key", "idle"], "prot_we"), 0)], x3 + 34, y)
    b.row([(gate("prot_gate", "And", ["prot_bit", "ram_sel"], "prot"), 0)], x3 + 34, y + 7)


def io_section(b, x, y):
    local("low", "rxd", "txd", "ff", "sio", "port", "in_now", "out_now", "sense_en")
    compare = {"a": (0, 2, "L"), "b": (0, 4, "L"), "eq": (4, 3, "R")}
    b.row([(tap("low_tap", "addr", [("low", 8), ("", 8)]), 0)], x, y + 2)
    b.row([(constant("ff_port", "0xff", "ff"), 7),
           (Part("sense_compare", "Comparator(width: 8)", (4, 6), compare, {"a": "low", "b": "ff", "eq": "at_ff"},
                 "", ["eq"]), 0)], x + 12, y + 1)
    b.row([(tap("port_tap", "low", [("reg_sel", 1), ("port", 7)]), 0)], x + 14, y + 14)
    b.row([(constant("sio_port", "8", "sio"), 9),
           (Part("sio_compare", "Comparator(width: 7)", (4, 6), compare, {"a": "port", "b": "sio", "eq": "at_sio"},
                 "", ["eq"]), 1)], x + 20, y + 14)
    x += 46
    b.row([(gate("sense_gate", "And", ["inp", "dbin", "at_ff"], "sense_drive"), 0)], x, y)
    b.row([(buffer("sense_buffer", "sw_hi", "sense_drive", "data"), 0)], x + 22, y)
    b.row([(gate("in_gate", "And", ["inp", "dbin"], "in_now"), 0),
           (gate("strobe_gate", "Or", ["in_now", "out_now"], "strobe"), 2)], x, y + 12)
    b.row([(gate("out_gate", "And", ["out", "wr"], "out_now"), 0)], x, y + 18)
    x += 46
    left = {"rs": 1, "rw": 3, "rxd": 5, "e": 9, "cs0": 11}
    acia = {**{p: (0, r, "L") for p, r in left.items()}, "d": (9, 6, "R"), "irq_n": (9, 8, "R"), "txd": (9, 10, "R")}
    b.row([(Part("sio_chip", 'Chip(name: "6850", params: { "clock": "153.6kHz" })', (9, 18), acia,
                 {"rs": "reg_sel", "rw": "inp", "rxd": "from_term", "e": "strobe", "cs0": "at_sio", "d": "data",
                  "irq_n": "irq_n", "txd": "to_term"}, "", ["irq_n", "txd"]), 0),
           (Part("terminal", 'Chip(name: "serial", params: { "baud": "9600" })', (8, 2),
                 {"rx": (0, 1, "L"), "tx": (8, 1, "R")}, {"rx": "to_term", "tx": "from_term"}, "", ["tx"]), 9)], x, y)


def build_circuit():
    b = Board()
    gap = 6
    rows = [
        [("Clock: two phases of 2 MHz", clock_section), ("Processor", processor_section),
         ("Lamps", lamps_section)],
        [("Front panel: switches and keys", switches_section),
         ("Front panel: run, step and ready", run_section)],
        [("Front panel: examine and deposit", jam_section)],
        [("Memory: 8 KiB, and its protection", memory_section)],
        [("Sense switches and serial port", io_section)],
    ]
    y = 0
    for row in rows:
        x, low = 0, 0
        for title, build in row:
            right, bottom = b.section(title, lambda x, y: build(b, x, y), x, y)
            x, low = right + gap, max(low, bottom)
        y = low + gap
    b.check()
    return b


HEADER = """\
// The MITS Altair 8800 (1975): an 8080 at 2 MHz with a front panel that
// works like the real one, 8 KiB of RAM, and an 88-2SIO serial port with a
// terminal. Generated by build.py, which describes the design; the
// programs in its memory are in program.asm.
//
// Press P for the front panel and use the Interact tool. The Altair comes
// on stopped at 0000, so press RUN: a light runs along the lamps A15 to
// A8. Raise some of the switches A15 to A8, the sense switches, and their
// pattern runs instead.
//
//   RUN, STOP       starts and stops the processor.
//   SINGLE STEP     goes on by one machine cycle.
//   EXAMINE         goes to the address on the switches, and shows what
//                   is there on the lamps D7 to D0.
//   EXAMINE NEXT    goes to the next address.
//   DEPOSIT         writes the switches A7 to A0 at this address.
//   DEPOSIT NEXT    goes to the next address and writes them there.
//   RESET           goes back to 0000.
//   PROTECT         stops this 1 KiB of memory from being written, and
//                   UNPROTECT lets it be again. PROT shows which.
//
// Examining and depositing need the processor stopped at the start of an
// instruction, with M1 lit. RUN and STOP always leave it so; if single
// steps have not, make a few more.
//
// For the monitor: STOP, all switches down but A8, EXAMINE, RUN, then type
// in the terminal. "D 0100" shows memory, "S 1000 3E 2A" stores bytes and
// "G 1000" goes to a program.
//
// To key in a program of your own, this one adds the sense switches to a
// count on the data lamps: with A9 up alone, EXAMINE, then set each byte
// on A7 to A0 and press DEPOSIT for the first and DEPOSIT NEXT for the
// rest: DB FF 80 47 C3 00 02. Then EXAMINE 0200 again, and SINGLE STEP
// through it.
//
// Each section of the machine has a frame. Signals are tunnels: the stubs
// labelled with their names.
Circuit(
    format_version: 5,
    name: "altair8800",
    description: "MITS Altair 8800: an 8080 with a working front panel, 8 KiB of RAM and a serial port",
"""


def build_panel():
    """The front panel: two rows of eighteen lamps 3 apart, with the address
    switches under the address lamps, and the keys below."""
    parts, drawings = [], []

    def text(s, x, y, size=1.0, middle=True):
        """`s` with its middle near x, or starting there."""
        left = round(x - len(s) * size * 0.27) if middle else x
        drawings.append(f'(shape: Text(text: "{s}", size: {size}), pos: ({left}, {y}), color: "#e8e8e8"),')

    left = 3
    lamp = left + 3
    text("ALTAIR 8800 COMPUTER", left + 14, 1, 2.0)
    names = "INTE PROT MEMR INP M1 OUT HLTA STACK WO INTA D7 D6 D5 D4 D3 D2 D1 D0".split()
    for i, n in enumerate(names):
        text(n, lamp - 1 + 3 * i, 5, 0.9, middle=False)
    parts.append(f'"status_lamps": (pos: ({left}, 7), label: ""),')
    for i, n in enumerate(["WAIT", "HLDA"] + [f"A{15 - i}" for i in range(16)]):
        text(n, lamp - 1 + 3 * i, 13, 0.9, middle=False)
    parts.append(f'"address_lamps": (pos: ({left}, 15), label: ""),')
    parts.append(f'"switches": (pos: ({left + 8}, 22), label: ""),')
    text("SENSE SWITCHES", lamp + 6 + 10, 27)
    text("DATA", lamp + 30 + 10, 27)
    columns = [("run", "RUN", "stop", "STOP"), ("step", "SINGLE STEP", None, None),
               ("examine", "EXAMINE", "examine_next", "EXAMINE NEXT"),
               ("deposit", "DEPOSIT", "deposit_next", "DEPOSIT NEXT"), ("reset", "RESET", None, None),
               ("protect", "PROTECT", "unprotect", "UNPROTECT")]
    for i, (up, up_text, down, down_text) in enumerate(columns):
        x = left + 4 + 9 * i
        parts.append(f'"{up}_key": (pos: ({x}, 32), label: "{up_text}", label_at: Above),')
        if down:
            parts.append(f'"{down}_key": (pos: ({x}, 37), label: "{down_text}"),')
    lines = ["    panel: (", '        color: "#26343f",', "        parts: {"]
    lines += [f"            {p}" for p in parts] + ["        },", "        drawings: ["]
    lines += [f"            {d}" for d in drawings] + ["        ],", "    ),"]
    return "\n".join(lines) + "\n"


def steps(*items):
    """Test steps: `press` a key, set the `sw`itches, expect or wait."""
    out = []
    for kind, *args in items:
        if kind == "press":
            out += [f'Set({{ "{args[0]}_key": "1" }})', 'Run("20us")', f'Set({{ "{args[0]}_key": "0" }})',
                    'Run("20us")']
        elif kind == "sw":
            out.append(f'Set({{ "switches": "{args[0]:#06x}" }})')
        elif kind == "at":
            out.append(f'Expect({{ "addr": "{args[0]:#06x}", "data": "{args[1]:#04x}", "wait": "1" }})')
        else:
            out.append(args[0])
    return out


def build_tests():
    at_start = 'Run("20us")'
    examine = lambda a: [("sw", a), ("press", "examine")]  # noqa: E731
    keyed = [0xDB, 0xFF, 0x80, 0x47, 0xC3, 0x00, 0x02]
    key_in = examine(0x200) + [("sw", keyed[0]), ("press", "deposit")]
    for v in keyed[1:]:
        key_in += [("sw", v), ("press", "deposit_next")]
    tests = {
        "it comes on stopped at 0000": steps(("", at_start), ("at", 0, 0x21), ("", 'Expect({ "m1": "1" })')),
        "examine shows memory": steps(
            ("", at_start), *examine(0x100), ("at", 0x100, 0x31), ("press", "examine_next"), ("at", 0x101, 0),
            ("press", "examine_next"), ("at", 0x102, 0x20)),
        "single step goes on by a machine cycle": steps(
            ("", at_start), ("press", "step"), ("at", 1, 0), ("", 'Expect({ "m1": "0", "memr": "1" })'),
            ("press", "step"), ("at", 2, 0), ("press", "step"), ("at", 3, 1)),
        "deposit writes what the switches say": steps(
            ("", at_start), *key_in, ("at", 0x206, 2), *examine(0x200),
            *[s for i, v in enumerate(keyed) for s in ([("press", "examine_next")] if i else []) + [("at", 0x200 + i, v)]]),
        "a program keyed in runs": steps(
            ("", at_start), *key_in, *examine(0x200), ("sw", 0x0500), ("press", "run"), ("press", "stop"),
            ("", 'Expect({ "m1": "1", "wait": "1", "running": "0" })')),
        "protect keeps memory as it is": steps(
            ("", at_start), *examine(0x100), ("press", "protect"), ("", 'Expect({ "prot": "1" })'), ("sw", 0x55),
            ("press", "deposit"), ("at", 0x100, 0x31), ("press", "unprotect"), ("press", "deposit"),
            ("at", 0x100, 0x55)),
        "the light runs along the address lamps": steps(
            ("", at_start), ("press", "run"),
            *[("", f'Until(name: "addr", value: "{a:#06x}", within: "200ms")') for a in (0x8000, 0x4000, 0x2000)],
            ("press", "reset"), ("", 'Until(name: "addr", value: "0x8000", within: "200ms")')),
    }
    lines = ["    tests: ["]
    for name, items in tests.items():
        lines += ["        Script(", f'            name: "{name}",', "            steps: ["]
        lines += [f"                {i}," for i in items] + ["            ],", "        ),"]
    return "\n".join(lines + ["    ],"]) + "\n"


def main():
    with open(os.path.join(HERE, "program.asm")) as f:
        program = assemble(f.read())
    memory = bytearray(0x2000)
    for at, v in program.items():
        memory[at] = v
    with open(os.path.join(HERE, "memory.bin"), "wb") as f:
        f.write(memory)
    board = build_circuit()
    with open(os.path.join(HERE, "altair8800.ron"), "w") as f:
        f.write(HEADER + board.ron() + "\n" + build_panel() + build_tests() + ")\n")
    print(f"{len(program)} program bytes, {len(board.parts)} parts")


if __name__ == "__main__":
    sys.exit(main())
