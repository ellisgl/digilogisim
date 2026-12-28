"""A small Z80 assembler, enough for the examples' ROMs: the documented
instructions in Zilog's notation, labels, EQU, ORG, DB, DW and DS."""

import re

R8 = {"b": 0, "c": 1, "d": 2, "e": 3, "h": 4, "l": 5, "(hl)": 6, "a": 7}
HALVES = {"ixh": (0xDD, 4), "ixl": (0xDD, 5), "iyh": (0xFD, 4), "iyl": (0xFD, 5)}
R16 = {"bc": 0, "de": 1, "hl": 2, "sp": 3}
STACKED = {"bc": 0, "de": 1, "hl": 2, "af": 3}
INDEX = {"ix": 0xDD, "iy": 0xFD}
COND = {"nz": 0, "z": 1, "nc": 2, "c": 3, "po": 4, "pe": 5, "p": 6, "m": 7}
ALU = {"add": 0, "adc": 1, "sub": 2, "sbc": 3, "and": 4, "xor": 5, "or": 6, "cp": 7}
SHIFT = {"rlc": 0, "rrc": 1, "rl": 2, "rr": 3, "sla": 4, "sra": 5, "srl": 7}
BIT = {"bit": 1, "res": 2, "set": 3}
PLAIN = {
    "nop": [0x00], "rlca": [0x07], "rrca": [0x0F], "rla": [0x17], "rra": [0x1F], "daa": [0x27], "cpl": [0x2F],
    "scf": [0x37], "ccf": [0x3F], "halt": [0x76], "exx": [0xD9], "di": [0xF3], "ei": [0xFB], "neg": [0xED, 0x44],
    "retn": [0xED, 0x45], "reti": [0xED, 0x4D], "rrd": [0xED, 0x67], "rld": [0xED, 0x6F], "ldi": [0xED, 0xA0],
    "cpi": [0xED, 0xA1], "ldd": [0xED, 0xA8], "cpd": [0xED, 0xA9], "ldir": [0xED, 0xB0], "cpir": [0xED, 0xB1],
    "lddr": [0xED, 0xB8], "cpdr": [0xED, 0xB9],
}


class Relative(str):
    """An operand that is a jump's distance."""


def byte(e):
    return (1, e)


def word(e):
    return (2, e)


def paren(a):
    """What is between an operand's parentheses, if they are around it."""
    return a[1:-1].strip() if a.startswith("(") and a.endswith(")") else None


def indexed(a):
    """An (ix+d) or (iy+d): its prefix and displacement."""
    m = re.fullmatch(r"\(\s*(ix|iy)\s*([+-].*)?\)", a)
    return (INDEX[m[1]], m[2] or "0") if m else None


def encode(op, args):
    """An instruction's bytes, as numbers and (size, expression)s."""
    n = len(args)
    a = args[0] if n else ""
    b = args[1] if n > 1 else ""
    # An index register is HL with a prefix, and (ix+d) is (hl) with a
    # displacement as well.
    for i, x in enumerate(args):
        if indexed(x) and op != "jp":
            prefix, d = indexed(x)
            code = encode(op, [*args[:i], "(hl)", *args[i + 1:]])
            if code[0] == 0xCB:
                return [prefix, 0xCB, byte(d), code[1]]
            return [prefix, code[0], byte(d), *code[1:]]
    for x in args:
        if x in INDEX or paren(x) in INDEX:
            name = x if x in INDEX else paren(x)
            return [INDEX[name], *encode(op, [y.replace(name, "hl") for y in args])]
        if x in HALVES:
            prefix, r = HALVES[x]
            return [prefix, *encode(op, ["hl"[r - 4] if y == x else y for y in args])]
    if op in PLAIN and not n:
        return PLAIN[op]
    if op == "ld":
        if a in R8 and b in R8 and (a, b) != ("(hl)", "(hl)"):
            return [0x40 | R8[a] << 3 | R8[b]]
        special = {("a", "(bc)"): [0x0A], ("a", "(de)"): [0x1A], ("(bc)", "a"): [0x02], ("(de)", "a"): [0x12],
                   ("i", "a"): [0xED, 0x47], ("r", "a"): [0xED, 0x4F], ("a", "i"): [0xED, 0x57],
                   ("a", "r"): [0xED, 0x5F], ("sp", "hl"): [0xF9]}
        if (a, b) in special:
            return special[a, b]
        if a == "a" and paren(b) is not None:
            return [0x3A, word(paren(b))]
        if b == "a" and paren(a) is not None:
            return [0x32, word(paren(a))]
        if a == "hl" and paren(b) is not None:
            return [0x2A, word(paren(b))]
        if b == "hl" and paren(a) is not None:
            return [0x22, word(paren(a))]
        if a in R16 and paren(b) is not None:
            return [0xED, 0x4B | R16[a] << 4, word(paren(b))]
        if b in R16 and paren(a) is not None:
            return [0xED, 0x43 | R16[b] << 4, word(paren(a))]
        if a in R8 and b not in R16 and paren(b) is None:
            return [0x06 | R8[a] << 3, byte(b)]
        if a in R16 and b not in R8 and b not in R16:
            return [0x01 | R16[a] << 4, word(b)]
    if op in ("add", "adc", "sbc") and a == "hl" and b in R16:
        return {"add": [0x09], "adc": [0xED, 0x4A], "sbc": [0xED, 0x42]}[op][:-1] + [
            {"add": 0x09, "adc": 0x4A, "sbc": 0x42}[op] | R16[b] << 4]
    if op in ALU:
        x = b if n == 2 and a == "a" else a
        return [0x80 | ALU[op] << 3 | R8[x]] if x in R8 else [0xC6 | ALU[op] << 3, byte(x)]
    if op in ("inc", "dec"):
        if a in R8:
            return [(0x04 if op == "inc" else 0x05) | R8[a] << 3]
        return [(0x03 if op == "inc" else 0x0B) | R16[a] << 4]
    if op in ("push", "pop"):
        return [(0xC5 if op == "push" else 0xC1) | STACKED[a] << 4]
    if op in SHIFT:
        return [0xCB, SHIFT[op] << 3 | R8[a]]
    if op in BIT:
        return [0xCB, BIT[op] << 6 | int(a) << 3 | R8[b]]
    if op == "jp":
        if a == "(hl)":
            return [0xE9]
        return [0xC2 | COND[a] << 3, word(b)] if n == 2 else [0xC3, word(a)]
    if op == "call":
        return [0xC4 | COND[a] << 3, word(b)] if n == 2 else [0xCD, word(a)]
    if op == "ret":
        return [0xC0 | COND[a] << 3] if n else [0xC9]
    if op == "jr":
        return [0x20 | COND[a] << 3, byte(Relative(b))] if n == 2 else [0x18, byte(Relative(a))]
    if op == "djnz":
        return [0x10, byte(Relative(a))]
    if op == "rst":
        return [0xC7 | int(a, 0)]
    if op == "im":
        return [0xED, [0x46, 0x56, 0x5E][int(a)]]
    if op == "ex":
        return {("af", "af'"): [0x08], ("de", "hl"): [0xEB], ("(sp)", "hl"): [0xE3]}[a, b]
    if op == "in":
        return [0xDB, byte(paren(b))] if a == "a" and b != "(c)" else [0xED, 0x40 | R8[a] << 3]
    if op == "out":
        return [0xD3, byte(paren(a))] if b == "a" and a != "(c)" else [0xED, 0x41 | R8[b] << 3]
    raise ValueError("no such instruction")


STRING = r'"[^"]*"'
CHAR = r"'.'"


def split_args(text):
    """The operands, in lower case but for what is quoted."""
    parts, depth, now = [], 0, ""
    for t in re.findall(rf"{STRING}|{CHAR}|af'|AF'|.", text):
        if t == "," and not depth:
            parts.append(now.strip())
            now = ""
            continue
        depth += (t == "(") - (t == ")")
        now += t if len(t) > 1 and t[0] in "\"'" else t.lower()
    return [p for p in [*parts, now.strip()] if p]


def evaluate(e, names, here):
    """An expression of numbers, characters, names, $ and + - * / & |."""
    out = []
    for t in re.findall(rf"{CHAR}|0x[0-9a-f]+|%[01]+|\d+|\w+|\$|<<|>>|\S", e):
        if len(t) == 3 and t[0] == "'":
            out.append(str(ord(t[1])))
        elif t[0] == "%" and len(t) > 1:
            out.append(str(int(t[1:], 2)))
        elif t == "$":
            out.append(str(here))
        elif t[0].isalpha() or t[0] == "_":
            if t not in names:
                raise ValueError(f"no name {t}")
            out.append(str(names[t]))
        elif t == "/":
            out.append("//")
        else:
            out.append(t)
    return eval("".join(out), {"__builtins__": {}})  # only numbers and operators are left


def assemble(text, where="rom.asm"):
    """Assembles `text`: its bytes by address, and its names."""
    names = {}
    for last in (False, True):
        out, at = {}, 0
        for n, raw in enumerate(text.splitlines(), 1):
            line = re.match(rf"""(?:{STRING}|{CHAR}|af'|AF'|[^;"'])*""", raw)[0].rstrip()
            try:
                m = re.match(r"(\w+)\s+(?:EQU|equ)\s+(.+)", line)
                if m:
                    names[m[1].lower()] = evaluate(m[2].lower() if "'" not in m[2] else m[2], names, at)
                    continue
                m = re.fullmatch(r"(?:(\w+):)?\s*(?:(\w+)\s*(.*))?", line)
                if not m:
                    raise ValueError("cannot read")
                label, op, args = m[1], (m[2] or "").lower(), split_args(m[3] or "")
                if label:
                    label = label.lower()
                    if not last and label in names:
                        raise ValueError(f"{label} twice")
                    names[label] = at

                def value(e):
                    return evaluate(e, names, start) if last else 0

                start = at
                if op == "org":
                    at = evaluate(args[0], names, at)
                    continue
                if op == "ds":
                    at += evaluate(args[0], names, at)
                    continue
                if op == "db":
                    code = [c for a in args for c in (a[1:-1].encode() if a[0] == '"' else [byte(a)])]
                elif op == "dw":
                    code = [word(a) for a in args]
                else:
                    code = encode(op, args) if op else []
                for c in code:
                    if isinstance(c, int):
                        c = (1, str(c))
                    size, e = c
                    v = value(e)
                    if last and isinstance(e, Relative):
                        v -= start + 2
                        if not -128 <= v <= 127:
                            raise ValueError(f"{e} is {v} bytes away")
                    if size == 1 and not -128 <= v <= 255 or not -32768 <= v <= 65535:
                        raise ValueError(f"{e} is {v}")
                    for i in range(size):
                        if last and at in out:
                            raise ValueError(f"{at:04x} is used twice")
                        out[at] = v >> 8 * i & 0xFF
                        at += 1
            except (ValueError, KeyError, SyntaxError, NameError) as e:
                raise SystemExit(f"{where}:{n}: {e!r} in {raw.strip()!r}") from None
    return out, names
