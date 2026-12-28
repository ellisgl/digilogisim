"""Assembles programs for SLICE-16. The instructions, and how their operands
are written, come from the microcode: one added there can be used here.

    label:  ADD R1, R2      ; comment
            MOV R0, #label+1
            .org 0x200      ; go on at this address
            .word 1, 2, 'A'
            .text "Hello\\n" ; a word to a character, and a 0
    name = 0x8000

Numbers are decimal, 0x hexadecimal or 'c'. The registers are R0 to R15, of
which R13 is also HI, R14 SP and R15 PC.
"""

import re

from microasm import REGISTERS

# Names for special cases of the others, {} being the operand.
ALIASES = {
    "RET": "POP PC", "JMP": "MOV PC, #{}", "INC": "ADDQ {}, #1", "DEC": "SUBQ {}, #1", "SHL": "ADD {0}, {0}",
    "RCL": "ADC {0}, {0}", "TST": "OR {0}, {0}", "CLR": "MOVQ {}, #0",
}
REGISTER = "|".join(sorted(REGISTERS, key=len, reverse=True))


def shape(operands):
    """A pattern for operands such as d,[s+w]."""
    out = ""
    for c in operands:
        if c in "ds":
            out += rf"\s*(?P<{c}>{REGISTER})\s*"
        elif c in "wnr":
            out += rf"\s*(?P<{c}>(?!(?:{REGISTER})\b)[^\[\],#]+?)\s*"
        else:
            out += r"\s*" + re.escape(c) + r"\s*"
    return re.compile(out, re.I)


class Program:
    def __init__(self, text, instructions):
        self.forms = {}
        for (name, operands), opcode in instructions.items():
            forms = self.forms.setdefault(name, [])
            forms.append((shape(operands), operands, opcode))
            # ADD R1, #5 is ADD R1, R1, #5.
            if operands == "d,s,#w":
                forms.append((shape("d,#w"), operands, opcode))
        self.names, self.memory, self.source = {}, {}, {}
        for self.last in (False, True):
            self.at = 0
            for n, line in enumerate(text.splitlines(), 1):
                try:
                    self.line(line)
                except (KeyError, ValueError) as e:
                    raise SystemExit(f"program.s line {n}: {e}: {line.strip()}") from None

    def number(self, text):
        """The value of an expression; 0 if it has a name still to come."""
        total, sign = 0, 1
        for token in re.findall(r"'\\?.'|\w+|[+-]|\S", text):
            if token in "+-":
                sign = -1 if token == "-" else 1
                continue
            if token[0] == "'":
                value = ord(token[1:-1].replace("\\n", "\n").replace("\\r", "\r"))
            elif token[0].isdigit():
                value = int(token, 0)
            elif token in self.names or not self.last:
                value = self.names.get(token, 0)
            else:
                raise ValueError(f"no {token}")
            total, sign = total + sign * value, 1
        return total

    def put(self, word, source=""):
        if self.last:
            if self.at in self.memory:
                raise ValueError(f"{self.at:#06x} is taken")
            self.memory[self.at] = word & 0xFFFF
            self.source[self.at] = source
        self.at += 1

    def line(self, line):
        code = re.match(r"""(?:"[^"]*"|'\\?.'|[^;"'])*""", line)[0].strip()
        if m := re.fullmatch(r"(\w+)\s*=\s*(.+)", code):
            self.names[m[1]] = self.number(m[2])
            return
        if m := re.match(r"(\w+):\s*", code):
            if not self.last and m[1] in self.names:
                raise ValueError(f"{m[1]} twice")
            self.names[m[1]] = self.at
            code = code[m.end():]
        if not code:
            return
        name, _, rest = code.partition(" ")
        rest = rest.strip()
        if name == ".org":
            self.at = self.number(rest)
        elif name == ".word":
            for i, value in enumerate(rest.split(",")):
                self.put(self.number(value), "" if i else line.strip())
        elif name == ".text":
            text = rest[1:-1].replace("\\n", "\n").replace("\\r", "\r")
            for i, c in enumerate(text + "\0"):
                self.put(ord(c), "" if i else line.strip())
        else:
            if name.upper() in ALIASES:
                name, _, rest = ALIASES[name.upper()].format(rest).partition(" ")
            self.instruction(name.upper(), rest, line.strip())

    def instruction(self, name, rest, source):
        for pattern, operands, opcode in self.forms.get(name, []):
            if m := pattern.fullmatch(rest):
                break
        else:
            raise ValueError(f"no such instruction as {name} {rest}")
        found = m.groupdict()
        d = REGISTERS[found["d"].lower()] if "d" in found else 0
        s = REGISTERS[found["s"].lower()] if "s" in found else d if "s" in operands else 0
        word = opcode << 8 | d << 4 | s
        if "n" in found:
            n = self.number(found["n"])
            if not 0 <= n <= 15:
                raise ValueError(f"{n} is not from 0 to 15")
            word |= n
        if "r" in found:
            r = self.number(found["r"]) - self.at - 1
            if self.last and not -128 <= r <= 127:
                raise ValueError(f"{r} words away, too far for a branch")
            word |= r & 0xFF
        self.put(word, source)
        if "w" in found:
            self.put(self.number(found["w"]))

    def listing(self, size):
        """The memory's image, each word with its address and source."""
        lines, at = [], 0
        for address, word in sorted(self.memory.items()):
            if address > at:
                lines.append(f"{address - at}*0")
            source = self.source[address]
            lines.append(f"{word:04x} // {address:04x}" + (f": {source}" if source else ""))
            at = address + 1
        return "\n".join(lines + [f"{size - at}*0"]) + "\n"
