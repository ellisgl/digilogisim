"""Lays out the schematics that the examples' build.py files generate.

A frame for each section of the machine. A signal is a tunnel: a short
stub at each pin it reaches, labelled with its name. Only what goes
straight from one part to the next beside it is a wire.
"""

import math

# Each signal's width, if it is more than 1: a generator adds its own.
WIDTHS = {}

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
    return Part(name, f'Register(width: {WIDTHS.get(q, 1)}, initial: "0")', (5, 4), pins, conns, "", ["q"])


def source(name, kind, out, h=2, **kw):
    return Part(name, kind, (3, h), {"out": (3, h // 2, "R")}, {"out": out}, kw.get("extra", ""),
                [] if kind.startswith("PullUp") else ["out"])


def key(name, out, color):
    """A momentary paddle."""
    return Part(f"{name}_key", "Button", (3, 4), {"out": (3, 2, "R")}, {"out": out},
                f', style: Paddle, color: "{color}"', ["out"])


def chip(name, kind, left, right, conns, named=(), below=(), params=None):
    """A library chip, drawn as the editor does: its inputs on the left,
    and its outputs and two-way pins on the right, in the order of its
    pins; `below` are those with names that go on the bottom edge."""
    longest = [max((len(p) for p in side), default=0) for side in (left, right)]
    w = max(4, 2 * len(below) + 1, math.ceil(sum(longest) * 0.45 + len(kind) * 0.55 + 2))
    h = 2 * max(len(left), len(right), 2 if below else 1)
    pins = {}
    for side, at, names in (("L", 0, left), ("R", w, right)):
        top = (h - 2 * len(names)) // 2 + 1
        pins.update({p: (at, top + 2 * i, side) for i, p in enumerate(names)})
    pins.update({p: (w * (i + 1) // (len(below) + 1), h, "B") for i, p in enumerate(below)})
    text = ", ".join(f'"{k}": "{v}"' for k, v in (params or {}).items())
    return Part(name, f'Chip(name: "{kind}"' + (f", params: {{ {text} }})" if text else ")"), (w, h), pins, conns, "",
                named)


def constant(name, value, out):
    w = WIDTHS.get(out, 1)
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

    def sections(self, rows, gap=6):
        """Lays out rows of sections, each (title, build), where
        `build(board, x, y)` builds one, and checks them all."""
        y = 0
        for row in rows:
            x, low = 0, 0
            for title, build in row:
                right, bottom = self.section(title, lambda x, y: build(self, x, y), x, y)
                x, low = right + gap, max(low, bottom)
            y = low + gap
        self.check()

    def check(self):
        """Fails if any two parts overlap or have the same name."""
        names = [p[0] for p in self.parts]
        twice = {n for n in names if names.count(n) > 1}
        if twice:
            raise SystemExit(f"more than one part named {', '.join(sorted(twice))}")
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
