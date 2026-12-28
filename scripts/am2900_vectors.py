#!/usr/bin/env python3
"""Writes the test vectors of the Am2900 chips.

They come from the reference models of https://github.com/ellisgl/Am29XXX,
which were written from AMD's datasheets. Give it that repository's folder:

    scripts/am2900_vectors.py ../Am29XXX

The files go to crates/dls-parts/src/am2900/vectors; each starts with what
its lines hold. All numbers are hexadecimal.
"""

import contextlib
import importlib
import io
import pathlib
import random
import sys

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/dls-parts/src/am2900/vectors"


def model(repo, chip):
    sys.path.insert(0, str(repo / chip / "tools"))
    return importlib.import_module(chip.lower() + "_model")


def bits(*levels):
    """Levels as a number, the first the least significant bit."""
    return sum(level << i for i, level in enumerate(levels))


def write(name, about, lines):
    text = "".join(f"# {line}\n" for line in about) + "".join(line + "\n" for line in lines)
    (OUT / f"{name}.txt").write_text(text)
    print(f"{name}: {len(text)} bytes")


def printed(generate, *args):
    """The numbers on each line that a model's generator prints."""
    text = io.StringIO()
    with contextlib.redirect_stdout(text):
        generate(*args)
    return [[int(n, 16) for n in line.split()] for line in text.getvalue().splitlines()]


def am2909(repo):
    m = model(repo, "Am2909")
    for name, joined, width, cycles in (
        ("am2909", False, 4, 1500),
        ("am2911", True, 4, 1000),
        ("am2909_cascade", False, 12, 1000),
        ("am2911_cascade", True, 12, 1000),
    ):
        lines = []
        s = m.Seq(width)
        digits = width // 4
        for given in printed(m.gen, cycles, 2909, width, joined):
            o = s.cycle(*given)
            select, fe_n, pup, re_n, r, d, ori, zero_n, _, cn = given
            controls = bits(fe_n, pup, re_n, zero_n, cn)
            words = " ".join(f"{n:0{digits}x}" for n in (r, d, ori))
            lines.append(f"{select:x} {controls:02x} {words} {o['Y']:0{digits}x} {o['CN4']:x}")
        chips = f"{'One' if width == 4 else 'Three'} {'Am2911' if joined else 'Am2909'}{'s' * (width > 4)}"
        about = [
            f"{chips}, a line for each clock pulse. Given: S, controls",
            "(~FE, PUP, ~RE, ~ZERO, Cn from bit 0 up), R, D, OR. Expected before the rise:",
            "Y, carry out.",
        ]
        write(name, about, lines)


def am2910(repo):
    m = model(repo, "Am2910")
    for depth in (9, 5):
        lines = []
        s = m.Am2910(depth)
        for i, cc_n, ccen_n, rld_n, ci, _, d in printed(m.gen, 3000, 2910):
            o = s.comb(i, cc_n, ccen_n, d)
            controls = bits(cc_n, ccen_n, rld_n, ci)
            flags = bits(*(o[k] for k in ("FULL_n", "PL_n", "MAP_n", "VECT_n")))
            lines.append(f"{i:x} {controls:x} {d:03x} {o['Y']:03x} {flags:x}")
            s.clock(i, cc_n, ccen_n, rld_n, ci, d, o["Y"])
        about = [
            f"Am2910 with a stack of {depth} words, a line for each clock pulse. Given: I, controls",
            "(~CC, ~CCEN, ~RLD, CI from bit 0 up), D. Expected before the rise: Y, flags",
            "(~FULL, ~PL, ~MAP, ~VECT).",
        ]
        write(f"am2910_{depth}", about, lines)


def am2902(repo):
    m = model(repo, "Am2902")
    lines = []
    for cn in (0, 1):
        for g in range(16):
            row = (m.am2902(cn, g, p) for p in range(16))
            lines.append(" ".join(f"{bits(*(o[k] for k in m.OUTS)):02x}" for o in row))
    about = [
        "Am2902: a line for each Cn and ~G3..~G0, counting up, Cn the high bit;",
        "in it, for ~P3..~P0 from 0 to f: Cn+x, Cn+y, Cn+z, ~G, ~P from bit 0 up.",
    ]
    write("am2902", about, lines)


def am2901(repo):
    m = model(repo, "Am2901")
    lines = []
    for function in range(8):
        for cn in (0, 1):
            row = ""
            for rs in range(256):
                f, cn4, ovr, p_n, g_n = m.alu(m.FUNCS[function], rs & 15, rs >> 4, cn)
                row += f"{f | bits(cn4, ovr, p_n, g_n) << 4:02x}"
            lines.append(row)
    about = [
        "Am2901's ALU: a line for each function and Cn, counting up, Cn the low bit;",
        "in it, for S and R from 00 to ff, R the low digit: Cn+4, OVR, ~P, ~G from bit 4",
        "up, and F below them.",
    ]
    write("am2901_alu", about, lines)

    # The registers loaded from D, every instruction word, and random ones.
    rng = random.Random(2901)
    words = [0o337] * 16 + rng.sample(range(512), 512) + [rng.randrange(512) for _ in range(1500)]
    lines = []
    s = m.Slice()
    for n, i in enumerate(words):
        a, b, d = (rng.randrange(16) for _ in range(3))
        b = n if n < 16 else b
        cn, r0, r3, q0, q3 = (rng.randrange(2) for _ in range(5))
        o = s.comb(i, a, b, d, cn)
        pins = ("RAM0", "RAM3", "Q0", "Q3")
        # What the chip leaves to others, the test drives.
        drives = bits(*(o[p + "_oe"] for p in pins))
        out = bits(*(o[p + "_oe"] & o[p + "_out"] for p in pins))
        flags = bits(o["CN4"], o["OVR"], o["P_n"], o["G_n"], o["F_ZERO"])
        inputs = f"{i:03x} {a:x} {b:x} {d:x} {cn:x} {bits(r0, r3, q0, q3):x}"
        lines.append(f"{inputs} {o['Y']:x} {o['F']:x} {flags:02x} {drives:x} {out:x}")
        s.clock(i, b, o["F"], r0, r3, q0, q3)
    about = [
        "One Am2901, a line for each clock pulse. Given: I, A, B, D, Cn, and the levels",
        "RAM0, RAM3, Q0, Q3 (from bit 0 up) for the pins it does not drive. Expected",
        "before the rise: Y, F, flags (Cn+4, OVR, ~P, ~G, F=0), which of those four pins",
        "it drives, and their levels.",
    ]
    write("am2901", about, lines)

    # Four slices.
    words = [0o337] * 16 + rng.sample(range(512), 512) + [rng.randrange(512) for _ in range(500)]
    lines = []
    s = [m.Slice() for _ in range(4)]
    for n, i in enumerate(words):
        a, b, d = rng.randrange(16), rng.randrange(16), rng.randrange(65536)
        b = n if n < 16 else b
        cn, r0, r15, q0, q15 = (rng.randrange(2) for _ in range(5))
        o = m.cascade_cycle(s, i, a, b, d, cn, r0, r15, q0, q15)
        pins = ("RAM0", "RAM15", "Q0", "Q15")
        drives = bits(*(o[p + "_oe"] for p in pins))
        out = bits(*(o[p + "_oe"] & o[p + "_out"] for p in pins))
        flags = bits(o["CN16"], o["OVR"], o["F15"], o["F_ZERO"])
        inputs = f"{i:03x} {a:x} {b:x} {d:04x} {cn:x} {bits(r0, r15, q0, q15):x}"
        lines.append(f"{inputs} {o['Y']:04x} {flags:x} {drives:x} {out:x}")
    about = [
        "Four Am2901s, a line for each clock pulse, as for one, but D and Y have 16 bits,",
        "the pins are RAM0, RAM15, Q0, Q15, and the flags Cn+16, OVR, F15, F=0; no F.",
    ]
    write("am2901_cascade", about, lines)


def small(name, about, given, step):
    """The vectors of a chip in a package: for each line's inputs, one bit
    each, `step` gives groups of outputs, None if they are let go."""
    lines = []
    for levels in given:
        out = " ".join("-" if v is None else f"{v:x}" for v in step(levels))
        lines.append(f"{bits(*levels):x} {out}")
    write(name, about + ["`-` is for outputs that are let go."], lines)


def number(n, width):
    return [n >> i & 1 for i in range(width)]


def am2918(repo):
    m = model(repo, "Am2918")
    s = m.Am2918()
    small(
        "am2918",
        ["Am2918, a line for each clock pulse: D0 to D3 and ~OE from bit 0 up; Q, Y before", "the rise."],
        [number(d, 4) + [oe_n] for d, oe_n in printed(m.gen, 300, 2918)],
        lambda v: s.step(dict(D=bits(*v[:4]), OE_n=v[4]))[:2],
    )


def am2920(repo):
    m = model(repo, "Am2920")
    s = m.Am2920()
    small(
        "am2920",
        ["Am2920, a line for each clock pulse: D0 to D7, ~E, ~CLR, ~OE from bit 0 up; Y", "before the rise."],
        [number(d, 8) + [e_n, clr_n, oe_n] for clr_n, e_n, oe_n, d in printed(m.gen, 800, 2920)],
        lambda v: s.step(dict(D=bits(*v[:8]), E_n=v[8], CLR_n=v[9], OE_n=v[10]))[:1],
    )


def am2921(repo):
    m = model(repo, "Am2921")
    small(
        "am2921",
        ["Am2921, every input: A, B, C, ~E1, ~E2, E3, E4, POL, ~OE1, ~OE2 from bit 0 up; Y."],
        [number(n, 10) for n in range(1024)],
        lambda v: [m.outputs(dict(zip(m.FIELDS, v)))["Y"]],
    )


def am2922(repo):
    m = model(repo, "Am2922")
    s = m.Am2922()
    small(
        "am2922",
        [
            "Am2922, a line for each clock pulse: D0 to D7, A, B, C, POL, ~RE, ~CLR, ~ME, ~OE",
            "from bit 0 up; Y before the rise.",
        ],
        [number(v[0], 8) + v[1:] for v in printed(m.gen, 1500, 2922)],
        lambda v: s.step(dict(zip(m.FIELDS, [bits(*v[:8])] + v[8:])))[:1],
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.dont_write_bytecode = True
    folder = pathlib.Path(sys.argv[1])
    for chip in (am2901, am2902, am2909, am2910, am2918, am2920, am2921, am2922):
        chip(folder)
