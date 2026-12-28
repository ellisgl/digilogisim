"""Assembles SLICE-16's microcode, microcode.txt, which says how to read it.

`Microcode(text)` has the microwords, the map from each opcode to its
first microword, the vectors of the front panel, and the instructions with
the shape of their operands, which the assembler in asm.py goes by.
"""

import re

# The fields of a microword and their widths, the lowest bits first. A word
# of zeros is JZ, a jump to 0, and does nothing else that matters: it is
# what RESET leaves in the pipeline register.
FIELDS = [
    ("next", 12),  # the Am2910's D: an address to jump to, or a count
    ("seq", 4),  # the Am2910's instruction
    ("cond", 3),  # which condition the Am2922 picks
    ("pol", 1),  # 1 to take its opposite
    ("src", 3),  # the Am2901s' instruction: I2-I0, the operands
    ("fn", 3),  # I5-I3, the function
    ("dst", 3),  # I8-I6, where the result goes
    ("a", 4),  # the register at A, if a_sel is 0
    ("b", 4),  # the register at B, if b_sel is 0
    ("a_sel", 2),  # A: 0 the field, 1 the instruction's s, 2 its d
    ("b_sel", 1),  # B: 0 the field, 1 the instruction's d
    ("cn", 2),  # carry in: 0, 1, or 2 for the C flag
    ("d_sel", 2),  # the D bus: 0 memory, 1 switches, 2 displacement, 3 short
    ("shift", 2),  # what goes in at the top: 0, 1 C, 2 the sign, 3 the carry
    ("mul", 1),  # a step of a multiplication: add only if Q0 is 1
    ("flags", 2),  # 0 keep them, 1 load all, 2 C from the shift, 3 N and Z
    ("mar", 1),  # load the memory address register from Y
    ("ir", 1),  # load the instruction register from memory
    ("read", 1),  # read an input or output chip
    ("write", 1),  # write Y to memory
    ("show", 1),  # load the display register from Y
    ("set_run", 1),
    ("clr_run", 1),
]
WIDTH = sum(w for _, w in FIELDS)

SEQ = "JZ CJS JMAP CJP PUSH JSRP CJV JRP RFCT RPCT CRTN CJPP LDCT LOOP CONT TWB".split()
CONDITIONS = "n z c v lt key attn true".split()
WORDS = {
    "src": "AQ AB ZQ ZB ZA DA DQ DZ".split(),
    "fn": "ADD SUBR SUBS OR AND NOTRS EXOR EXNOR".split(),
    "dst": "QREG NOP RAMA RAMF RAMQD RAMD RAMQU RAMU".split(),
}
CHOICES = {
    "cn": ("cn", "0 1 c".split()),
    "d": ("d_sel", "mem switches disp short".split()),
    "shift": ("shift", "0 c sign carry".split()),
    "flags": ("flags", "keep all shift nz".split()),
}
STROBES = {"MUL": "mul", "MAR": "mar", "IR": "ir", "READ": "read", "WRITE": "write", "SHOW": "show",
           "SETRUN": "set_run", "CLRRUN": "clr_run"}
REGISTERS = {**{f"r{i}": i for i in range(16)}, "hi": 13, "sp": 14, "pc": 15}
KEYS = "run step examine examine_next deposit deposit_next stop".split()


class Microcode:
    def __init__(self, text):
        # (fields, the label of `next`, the source line) for each word.
        self.words, self.labels = [], {}
        # Opcode -> its first word, and (mnemonic, operands) -> opcode.
        self.starts, self.instructions = {}, {}
        # (RUN on, key) -> its first word.
        self.keys = {}
        for n, line in enumerate(text.splitlines(), 1):
            try:
                self.line(line)
            except (KeyError, ValueError) as e:
                raise SystemExit(f"microcode.txt line {n}: {e}: {line.strip()}") from None
        self.image = [self.encode(*w[:2]) for w in self.words]

    def line(self, line):
        code = line.split(";")[0].rstrip()
        if not code:
            return
        here = len(self.words)
        if code.startswith("op "):
            _, opcode, name, *operands = code.split()
            opcode = int(opcode, 16)
            if opcode in self.starts:
                raise ValueError(f"opcode {opcode:#x} twice")
            self.starts[opcode] = here
            self.instructions[name, operands[0] if operands else ""] = opcode
            return
        if code.startswith("key "):
            _, run, *names = code.split()
            for name in names:
                self.keys[{"stopped": 0, "running": 1}[run], name if name == "none" else KEYS.index(name)] = here
            return
        if m := re.match(r"(\w+):", code):
            if m[1] in self.labels:
                raise ValueError(f"label {m[1]} twice")
            self.labels[m[1]] = here
            code = code[m.end():]
        if not code.strip():
            return
        work, _, sequence = code.partition("|")
        # With nothing said, the slices pass B to Y and keep nothing.
        f = {"src": 3, "fn": 3, "dst": 1}
        for word in work.split():
            self.word(f, word)
        self.words.append((f, self.sequence(f, sequence.split()), " ".join(line.split())))

    def word(self, f, word):
        for field, names in WORDS.items():
            if word in names:
                f[field] = names.index(word)
                return
        if word in STROBES:
            f[STROBES[word]] = 1
            return
        name, _, value = word.partition("=")
        if name in CHOICES:
            field, values = CHOICES[name]
            f[field] = values.index(value)
        elif name in ("a", "b") and value in ("s", "d") and (name, value) != ("b", "s"):
            f[f"{name}_sel"] = {"s": 1, "d": 2 if name == "a" else 1}[value]
        elif name in ("a", "b"):
            f[name] = REGISTERS[value]
        else:
            raise ValueError(f"what is {word}?")

    def sequence(self, f, words):
        """What the Am2910 does: `CJP z there`, `CJP !z there`, `RPCT
        there`, `LDCT 15`, `JMAP`, or `JMP there`, which is a CJP whose
        condition is always true. Without any, CONT."""
        name, *rest = words or ["CONT"]
        if name == "JMP":
            name, rest = "CJP", ["true", *rest]
        f["seq"] = SEQ.index(name)
        if name in ("CJS", "CJP", "CJV", "CRTN", "JSRP", "JRP", "CJPP", "LOOP", "TWB"):
            condition = rest.pop(0)
            f["pol"] = int(condition.startswith("!"))
            f["cond"] = CONDITIONS.index(condition.lstrip("!"))
        if len(rest) > 1:
            raise ValueError("too much after the |")
        return rest[0] if rest else None

    def encode(self, f, target):
        if target is not None:
            if not target.isdigit() and target not in self.labels:
                raise SystemExit(f"microcode.txt: no label {target}")
            f["next"] = int(target) if target.isdigit() else self.labels[target]
        word, at = 0, 0
        for name, width in FIELDS:
            word |= f.get(name, 0) << at
            at += width
        return word

    def listing(self, size):
        """The ROM's image, each word with its address and source."""
        if len(self.image) > size:
            raise SystemExit(f"{len(self.image)} microwords, more than {size}")
        lines = [f"{w:0{-(-WIDTH // 4)}x} // {i:03x}: {source}"
                 for i, (w, (_, _, source)) in enumerate(zip(self.image, self.words))]
        return "\n".join(lines + [f"{size - len(self.image)}*0"]) + "\n"

    def map(self):
        """The first microword of each opcode; the others stop."""
        return [self.starts.get(op, self.labels["halt"]) for op in range(256)]

    def vectors(self):
        """Where the front panel's requests go, by the key's number, whether
        one is down, and RUN."""
        rows = []
        for run in range(2):
            rows += [self.keys[run, "none"]] * 8
            rows += [self.keys.get((run, key), self.keys[run, "none"]) for key in range(8)]
        return rows
