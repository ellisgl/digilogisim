#!/usr/bin/env python3
"""Writes the test vectors of the Am2900 chips.

They come from the reference models of https://github.com/ellisgl/Am29XXX,
which were written from AMD's datasheets. Give it that repository's folder:

    scripts/am2900_vectors.py ../Am29XXX

The files go to crates/dls-parts/src/am2900/vectors; each starts with what
its lines hold. All numbers are hexadecimal.
"""

import importlib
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


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.dont_write_bytecode = True
    folder = pathlib.Path(sys.argv[1])
    for chip in (am2902,):
        chip(folder)
