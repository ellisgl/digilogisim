"""An assembler for the 8080, in the language of CP/M's own ASM: enough of
it for the programs of the Altair examples and for CP/M's source.

Numbers end in H, B, O or Q, or are decimal. `!` ends a statement, or a
comment, as a new line does. A register can have another name. `$` is the address of the statement, and a `$` in a name or a
number is left out. A label ends in a colon, unless EQU or SET follows.
"""

import re

REGS = "B C D E H L M A".split()
# A pair goes by the number of its first register.
VALUES = {**{r: i for i, r in enumerate(REGS)}, "SP": 6, "PSW": 6}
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

TOKEN = re.compile(r"""\s*(?:([0-9][0-9A-Z$]*)|([A-Z_?@.][\w$?@.]*)|('(?:[^']|'')*'|"[^"]*")|([-+*/()$]))""", re.I)


def encode(op, args, values):
    """An instruction's first byte, and what follows it: a value of one or
    two bytes, as (text, bytes), or None. `values` has the names' values."""
    names = [a.upper() for a in args]

    def register(i):
        return values[names[i].replace("$", "")] & 7

    if op in PLAIN:
        return PLAIN[op], None
    if op in ADDRESS:
        return ADDRESS[op], (args[0], 2)
    if op in PAIRED:
        return PAIRED[op] | register(0) >> 1 << 4, None
    if op in ALU:
        return 0x80 | ALU.index(op) << 3 | register(0), None
    if op in ALU_IMM:
        return 0xC6 | ALU_IMM.index(op) << 3, (args[0], 1)
    if op == "MOV":
        return 0x40 | register(0) << 3 | register(1), None
    if op == "MVI":
        return 0x06 | register(0) << 3, (args[1], 1)
    if op == "LXI":
        return 0x01 | register(0) >> 1 << 4, (args[1], 2)
    if op in ("INR", "DCR"):
        return (0x04 if op == "INR" else 0x05) | register(0) << 3, None
    if op in ("IN", "OUT"):
        return 0xDB if op == "IN" else 0xD3, (args[0], 1)
    if op == "RST":
        return 0xC7 | int(args[0]) << 3, None
    if op[0] in "JCR" and op[1:] in CONDS:
        base, size = {"J": (0xC2, 2), "C": (0xC4, 2), "R": (0xC0, 0)}[op[0]]
        return base | CONDS.index(op[1:]) << 3, (args[0], 2) if size else None
    raise ValueError(f"there is no {op}")


def statements(line):
    """The statements in `line`, without comments."""
    out, quote, comment = [""], None, False
    for c in line:
        if quote is None and c == "!":
            out.append("")
            comment = False
        elif not comment:
            if quote is None and c == ";":
                comment = True
                continue
            quote = None if c == quote else c if quote is None and c in "'\"" else quote
            out[-1] += c
    return [s.strip() for s in out]


def split(text, at):
    """`text` split at each character `at` that is not in quotes."""
    return [s.strip() for s in re.findall(rf"""(?:"[^"]*"|'[^']*'|[^{at}"'])+""", text)]


def unquoted(text):
    """What a string in quotes holds, or None."""
    if re.fullmatch(r"'(?:[^']|'')*'", text):
        return text[1:-1].replace("''", "'").encode()
    return text[1:-1].encode() if re.fullmatch(r'"[^"]*"', text) else None


class Expression:
    """Works out one expression, by the assembler's order of operations."""

    def __init__(self, text, names, here):
        self.names, self.here, self.tokens = names, here, []
        at = 0
        while text[at:].strip():
            m = TOKEN.match(text, at)
            if m is None:
                raise ValueError(f"cannot read {text!r}")
            self.tokens.append(m)
            at = m.end()

    def value(self):
        v = self.either()
        if self.tokens:
            raise ValueError(f"{self.tokens[0][0].strip()!r} is not expected")
        return v & 0xFFFF

    def takes(self, *words):
        """Takes the next word if it is one of `words`."""
        word = (self.tokens[0][2] or self.tokens[0][4] or "").upper() if self.tokens else None
        if word not in words:
            return None
        self.tokens.pop(0)
        return word

    def either(self):
        v = self.both()
        while op := self.takes("OR", "XOR"):
            v = v | self.both() if op == "OR" else v ^ self.both()
        return v

    def both(self):
        v = self.inverse()
        while self.takes("AND"):
            v &= self.inverse()
        return v

    def inverse(self):
        return ~self.inverse() & 0xFFFF if self.takes("NOT") else self.sum()

    def sum(self):
        v = self.product()
        while op := self.takes("+", "-"):
            v = v + self.product() if op == "+" else v - self.product()
        return v

    def product(self):
        v = self.one()
        while op := self.takes("*", "/", "MOD", "SHL", "SHR"):
            w = self.one()
            v &= 0xFFFF
            v = {"*": lambda: v * w, "/": lambda: v // w, "MOD": lambda: v % w, "SHL": lambda: v << w,
                 "SHR": lambda: v >> w}[op]()
        return v

    def one(self):
        if self.takes("-"):
            return -self.one()
        if self.takes("("):
            v = self.either()
            if not self.takes(")"):
                raise ValueError("a ) is missing")
            return v
        if self.takes("$"):
            return self.here
        if not self.tokens:
            raise ValueError("a value is missing")
        number, name, string, _ = self.tokens.pop(0).groups()
        if number:
            digits = number.replace("$", "").upper()
            base = {"H": 16, "B": 2, "O": 8, "Q": 8, "D": 10}.get(digits[-1])
            return int(digits[:-1], base) if base else int(digits)
        if string:
            v = unquoted(string)
            if not 1 <= len(v) <= 2:
                raise ValueError(f"{string} is not a number")
            return int.from_bytes(v, "big")
        if name:
            return self.names[name.replace("$", "").upper()]
        raise ValueError("a value is missing")


class Program:
    """`text` assembled: `bytes` by address, and the value of each of its
    `names`, in capitals. `base` is added to each ORG, and `given` are names
    it can use. `file` is what errors call it."""

    def __init__(self, text, file, base=0, given=()):
        self.file, self.base, self.given = file, base, {k.upper(): v for k, v in dict(given).items()}
        self.names, before = {**VALUES, **self.given}, None
        # Until every name keeps its value, as some are used before they are
        # defined.
        while before != self.names:
            before = dict(self.names)
            self.run(text, last=False)
        self.run(text, last=True)

    def run(self, text, last):
        self.bytes, self.at, self.last = {}, self.base, last
        self.taken = []
        seen = set()
        for n, raw in enumerate(text.replace("\x1a", "").splitlines(), 1):
            if raw.startswith("*"):
                continue
            for part in statements(raw):
                try:
                    if self.statement(part, seen) == "END":
                        return
                except (ValueError, KeyError, IndexError) as e:
                    raise SystemExit(f"{self.file}:{n}: {e} in {part!r}") from None

    def value(self, text):
        try:
            return Expression(text, self.names, self.at).value()
        except KeyError:
            if self.last:
                raise
            return 0

    def put(self, *values):
        for v in values:
            self.bytes[self.at] = v & 0xFF
            self.at += 1

    def statement(self, text, seen):
        m = re.match(r"([\w$?@.]+)\s*:?\s+(EQU|SET)\s+(.*)$", text, re.I)
        if m:
            if all(self.taken):
                self.names[m[1].replace("$", "").upper()] = self.value(m[3])
            return None
        m = re.match(r"(?:([\w$?@.]+)\s*:)?\s*(?:(\w+)\s*(.*))?$", text, re.S)
        if m is None:
            raise ValueError("cannot read this")
        label, op, args = m[1], (m[2] or "").upper(), split(m[3] or "", ",")
        if op == "IF":
            self.taken.append(self.value(m[3]) & 1 == 1)
        elif op == "ELSE":
            self.taken[-1] = not self.taken[-1]
        elif op == "ENDIF":
            self.taken.pop()
        if op in ("IF", "ELSE", "ENDIF", "TITLE", "PAGE") or not all(self.taken):
            return None
        if label:
            name = label.replace("$", "").upper()
            if name in seen or name in self.given:
                raise ValueError(f"{label} is there twice")
            seen.add(name)
            self.names[name] = self.at
        if op == "ORG":
            self.at = self.value(m[3]) + self.base
        elif op == "DS":
            self.at += self.value(m[3])
        elif op == "DB":
            for a in args:
                string = unquoted(a)
                self.put(*(string if string is not None else [self.value(a)]))
        elif op == "DW":
            for v in map(self.value, args):
                self.put(v, v >> 8)
        elif op and op != "END":
            code, rest = encode(op, args, self.names)
            v, size = (self.value(rest[0]), rest[1]) if rest else (0, 0)
            self.put(code, *[v >> 8 * i for i in range(size)])
        return op

    def image(self, start, size):
        """The `size` bytes from `start` on, 0 where it has none."""
        outside = [a for a in self.bytes if not start <= a < start + size]
        if outside:
            raise SystemExit(f"{self.file} does not fit: it has a byte at {max(outside):04X}")
        return bytes(self.bytes.get(start + i, 0) for i in range(size))
