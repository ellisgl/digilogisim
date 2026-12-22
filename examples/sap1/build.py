#!/usr/bin/env python3
"""Writes computer.ron, the 8-bit computer after Ben Eater's breadboard
design (https://eater.net/8bit), the "SAP-1" of Malvino's Digital Computer
Electronics: its schematic, laid out a module to a block, and its front
panel.

The modules talk through labelled tunnels, as the breadboards do through
the bus and the control lines: BUS, CLK, NCLK, RESET, PROG, and one per
control signal (AI, AO, ... in the microcode's order; see microcode.hex).

Edit this file rather than computer.ron, and run it from anywhere:
python3 build.py
"""

from pathlib import Path

HERE = Path(__file__).resolve().parent

# The program in RAM at power-up: the Fibonacci numbers up to 144, then
# again, when an addition carries.
#   0 LDI 1   1 STA 14  2 LDI 0   3 OUT     4 ADD 14  5 STA 15
#   6 LDA 14  7 STA 13  8 LDA 15  9 STA 14  A LDA 13  B JC 0
#   C JMP 3
FIBONACCI = "51 4E 50 E0 2E 4F 1E 4D 1F 4E 1D 70 63 00 00 00"

# 7-segment patterns, gfedcba, for 0 to F.
HEX_SEGMENTS = "3f 06 5b 4f 66 6d 7d 07 7f 6f 77 7c 39 5e 79 71"

# Control signals, bit 0 first, as microcode.hex has them.
CONTROL = ["FI", "J", "CO", "CE", "OI", "BI", "SU", "EO", "AO", "AI", "II", "IO", "RO", "RI", "MI", "HLT"]

nets = {}
lines = []  # the parts section, comments and parts in order


def net(name, width=1):
    if name in nets and nets[name] != width:
        raise ValueError(f"{name} is {nets[name]} bits, not {width}")
    nets[name] = width
    return name


def section(text):
    lines.append("")
    for line in text.strip().splitlines():
        lines.append(f"        // {line}".rstrip())


def value(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, tuple):
        return "(" + ", ".join(value(x) for x in v) + ")"
    if isinstance(v, list):
        return "[" + ", ".join(value(x) for x in v) + "]"
    if isinstance(v, Raw):
        return v.text
    return '"' + v + '"'


class Raw:
    """Text written into the file as it is: a part's kind, say."""

    def __init__(self, text):
        self.text = text


def part(name, kind, pins, pos, **extra):
    """Part `name` of `kind` (RON text) at `pos`, its pins to the nets in
    `pins` (net names; each must already be declared with `net`)."""
    for n in pins.values():
        if n not in nets:
            raise ValueError(f"{name}: net {n} not declared")
    pin_text = ", ".join(f'"{p}": "{n}"' for p, n in pins.items())
    more = "".join(f", {k}: {value(v)}" for k, v in extra.items())
    lines.append(f'        "{name}": (kind: {kind}, pins: {{ {pin_text} }}, pos: {value(pos)}{more}),')


tunnels = {}


def tunnel_width(label):
    """How wide the editor draws a tunnel with `label`."""
    return max(3, -(-(len(label) * 3 + 2) // 5))


def tunnel(label, n, pin, side, gap=2, width=1):
    """A tunnel `label` for net `n`, wired to the pin at `pin` (x, y) on
    the `side` of its part: left or right, or below, where it goes to the
    right, `gap` down."""
    count = tunnels.get(label, 0) + 1
    tunnels[label] = count
    name = f"{label.lower()}_{count}"
    kind = f'Tunnel(label: "{label}"' + (f", width: {width}" if width > 1 else "") + ")"
    x, y = pin
    w = tunnel_width(label)
    if side == "left":
        part(name, kind, {"p": n}, (x - gap - w, y - 1), rotation=180)
    elif side == "right":
        part(name, kind, {"p": n}, (x + gap, y - 1))
    elif side == "below":
        part(name, kind, {"p": n}, (x + 2, y + gap - 1))
    else:
        raise ValueError(side)


def bus(n, pin, side, gap=2):
    tunnel("BUS", n, pin, side, gap, width=8)


def schematic():
    # --- Clock -------------------------------------------------------------
    section("""Clock. FAST runs at 100 kHz, SLOW at 1 Hz; in MAN, STEP is the clock.
GO starts it and CLR stops it; HLT stops it, and so does PROG.""")
    for n in ["fast", "slow", "speed", "osc", "auto", "step_button", "clock_source", "one_run",
              "go", "clr", "zero", "running", "manual", "may_run", "not_hlt", "clk",
              "run", "hlt_in", "prog_out", "nclk_in", "halted"]:
        net(n)
    part("slow_clock", 'Clock(frequency: "1Hz")', {"out": "slow"}, (0, 0))
    part("fast_clock", 'Clock(frequency: "100kHz")', {"out": "fast"}, (0, 4))
    part("speed", 'Input(initial: "1")', {"out": "speed"}, (0, 8), style=Raw("Toggle"))
    part("speed_mux", "Mux()", {"in0": "slow", "in1": "fast", "sel": "speed", "out": "osc"}, (8, 0))
    part("step_button", "Button", {"out": "step_button"}, (8, 6), style=Raw("Lit"), color="red")
    part("clock_mux", "Mux()", {"in0": "osc", "in1": "step_button", "sel": "manual", "out": "clock_source"},
         (18, 1))
    part("auto", 'Input(initial: "1")', {"out": "auto"}, (8, 11), style=Raw("Toggle"))
    part("man", "Not()", {"in": "auto", "out": "manual"}, (13, 12))
    # GO sets the run flip-flop, which starts set; CLR (RESET) clears it.
    part("one_run", 'Constant(value: "1")', {"out": "one_run"}, (2, 16))
    part("go", "Button", {"out": "go"}, (0, 18), style=Raw("Lit"), color="red")
    part("run_flop", 'DFlipFlop(initial: "1")',
         {"d": "one_run", "clk": "go", "set": "zero", "reset": "clr", "q": "running"}, (8, 16))
    part("zero", 'Constant(value: "0")', {"out": "zero"}, (3, 22))
    part("clr", "Button", {"out": "clr"}, (0, 25), style=Raw("Lit"), color="red")
    part("reset_1", 'Tunnel(label: "RESET")', {"p": "clr"}, (15, 26))
    tunnels["RESET"] = 1
    part("may_run", "Or()", {"in0": "running", "in1": "manual", "out": "may_run"}, (17, 16))
    tunnel("HLT", "hlt_in", (17, 23), "left", gap=3)
    part("not_hlt", "Not()", {"in": "hlt_in", "out": "not_hlt"}, (17, 22))
    # RUN up, PROG down: PROG is 1 while programming.
    part("run", 'Input(initial: "1")', {"out": "run"}, (8, 29), style=Raw("Toggle"))
    part("prog", "Not()", {"in": "run", "out": "prog_out"}, (15, 30))
    tunnel("PROG", "prog_out", (18, 31), "right")
    part("clock_gate", "And(inputs: 4)",
         {"in0": "clock_source", "in1": "may_run", "in2": "not_hlt", "in3": "run", "out": "clk"}, (30, 12))
    tunnel("CLK", "clk", (34, 16), "right", gap=6)
    part("clock_inv", "Not()", {"in": "clk", "out": "nclk_in"}, (37, 19))
    tunnel("NCLK", "nclk_in", (40, 20), "right")
    tunnel("HLT", "halted", (40, 4), "left")
    part("halted", "Led", {"in": "halted"}, (40, 3), color="red")

    # --- Bus ---------------------------------------------------------------
    section("The bus reads 0 when nothing drives it.")
    net("bus_pull_out", 8)
    part("bus_pull", "PullDown(width: 8)", {"out": "bus_pull_out"}, (54, 0))
    bus("bus_pull_out", (57, 1), "right")
    net("bus_value", 8)
    bus("bus_value", (54, 5), "left")
    part("bus_value", "Probe(width: 8)", {"in": "bus_value"}, (54, 4))

    # --- Program counter -----------------------------------------------------
    section("Program counter: counts on CE, loads the bus's low nibble on J, out to the bus on CO.")
    y = 44
    for n, w in [("pc_from_bus", 8), ("pc_d", 4), ("pc_clk", 1), ("pc_load", 1), ("pc_en", 1),
                 ("pc_clr", 1), ("pc", 4), ("pc_high", 4), ("pc8", 8), ("pc_out_en", 1), ("pc_out", 8)]:
        net(n, w)
    bus("pc_from_bus", (-3, y + 2), "left")
    part("pc_bus", "Tap(fields: [4, 4])", {"bus": "pc_from_bus", "f0": "pc_d"}, (-3, y))
    tunnel("CLK", "pc_clk", (10, y + 3), "left")
    part("pc", 'Counter(width: 4, initial: "0")',
         {"d": "pc_d", "clk": "pc_clk", "q": "pc", "load": "pc_load", "en": "pc_en", "clr": "pc_clr"}, (10, y))
    tunnel("RESET", "pc_clr", (15, y + 4), "below", gap=2)
    tunnel("CE", "pc_en", (13, y + 4), "below", gap=4)
    tunnel("J", "pc_load", (11, y + 4), "below", gap=6)
    part("pc_value", "Probe(width: 4)", {"in": "pc"}, (20, y - 4))
    part("pc_high", 'Constant(width: 4, value: "0")', {"out": "pc_high"}, (20, y + 3))
    part("pc_wide", "Tap(fields: [4, 4])", {"f0": "pc", "f1": "pc_high", "bus": "pc8"}, (26, y), mirror=True)
    part("pc_out", "TriState(width: 8)", {"in": "pc8", "en": "pc_out_en", "out": "pc_out"}, (34, y + 1))
    tunnel("CO", "pc_out_en", (35, y + 3), "below", gap=2)
    bus("pc_out", (37, y + 2), "right")

    # --- Memory --------------------------------------------------------------
    section("""Memory address register and RAM. In PROG, the ADDR and DATA switches
address and fill the RAM, a byte at each press of LOAD. The RAM's output
shows on the DATA lights, and goes to the bus on RO.""")
    y = 58
    for n, w in [("mar_from_bus", 8), ("mar_d", 4), ("mar_clk", 1), ("mar_en", 1), ("mar", 4),
                 ("addr_sw", 4), ("addr_sel", 1), ("ram_addr", 4), ("data_sw", 8), ("bus_in", 8),
                 ("data_sel", 1), ("ram_in", 8), ("load", 1), ("ram_clk_cpu", 1), ("ram_clk_sel", 1),
                 ("ram_clk", 1), ("one", 1), ("ri", 1), ("ram_we_sel", 1), ("ram_we", 1), ("ram_q", 8),
                 ("ram_oe", 1), ("ram_out", 8)]:
        net(n, w)
    bus("mar_from_bus", (-3, y + 2), "left")
    part("mar_bus", "Tap(fields: [4, 4])", {"bus": "mar_from_bus", "f0": "mar_d"}, (-3, y))
    tunnel("CLK", "mar_clk", (10, y + 3), "left")
    part("mar", 'Register(width: 4, initial: "0")', {"d": "mar_d", "clk": "mar_clk", "q": "mar", "en": "mar_en"},
         (10, y))
    tunnel("MI", "mar_en", (11, y + 4), "below", gap=2)
    part("addr_sw", "Input(width: 4)", {"out": "addr_sw"}, (2, y + 8), style=Raw("Toggle"), spacing=2.0)
    part("addr_mux", "Mux(width: 4)", {"in0": "mar", "in1": "addr_sw", "sel": "addr_sel", "out": "ram_addr"},
         (22, y + 1))
    tunnel("PROG", "addr_sel", (24, y + 5), "below", gap=2)
    # Data in: the bus, or the switches.
    yd = y + 16
    part("data_sw", "Input(width: 8)", {"out": "data_sw"}, (-14, yd + 2), style=Raw("Toggle"), spacing=2.0)
    bus("bus_in", (22, yd + 1), "left")
    part("data_mux", "Mux(width: 8)", {"in0": "bus_in", "in1": "data_sw", "sel": "data_sel", "out": "ram_in"},
         (22, yd))
    tunnel("PROG", "data_sel", (24, yd + 4), "below", gap=2)
    # The write clock: CLK, or LOAD.
    yc = yd + 9
    tunnel("CLK", "ram_clk_cpu", (22, yc + 1), "left")
    part("load", "Button", {"out": "load"}, (14, yc + 2), style=Raw("Lit"), color="red")
    part("ram_clk_mux", "Mux()", {"in0": "ram_clk_cpu", "in1": "load", "sel": "ram_clk_sel", "out": "ram_clk"},
         (22, yc))
    tunnel("PROG", "ram_clk_sel", (24, yc + 4), "below", gap=2)
    # Write enable: RI, or always while programming.
    yw = yc + 9
    tunnel("RI", "ri", (22, yw + 1), "left")
    part("one", 'Constant(value: "1")', {"out": "one"}, (16, yw + 2))
    part("ram_we_mux", "Mux()", {"in0": "ri", "in1": "one", "sel": "ram_we_sel", "out": "ram_we"}, (22, yw))
    tunnel("PROG", "ram_we_sel", (24, yw + 4), "below", gap=2)
    part("ram", f'Ram(addr_width: 4, data_width: 8, contents: "{FIBONACCI}")',
         {"addr": "ram_addr", "d": "ram_in", "clk": "ram_clk", "we": "ram_we", "oe": "one", "q": "ram_q"},
         (34, y + 2))
    part("ram_out", "TriState(width: 8)", {"in": "ram_q", "en": "ram_oe", "out": "ram_out"}, (44, y + 4))
    tunnel("RO", "ram_oe", (45, y + 6), "below", gap=2)
    bus("ram_out", (47, y + 5), "right")
    # The lights: a LED for each bit of the address and of the RAM's
    # output, in a row under its tap, the top bit at the left.
    pins = {"bus": "ram_addr"}
    for i in range(4):
        pins[f"f{i}"] = net(f"addr_bit{i}")
    part("addr_bits", "Tap(fields: [1, 1, 1, 1])", pins, (56, y - 22))
    for i in range(4):
        part(f"addr_light{i}", "Led", {"in": f"addr_bit{i}"}, (62 + 4 * (3 - i), y - 12), color="red", size="3",
             rotation=90)
    pins = {"bus": "ram_q"}
    for i in range(8):
        pins[f"f{i}"] = net(f"data_bit{i}")
    part("data_bits", "Tap(fields: [1, 1, 1, 1, 1, 1, 1, 1])", pins, (56, y + 4))
    for i in range(8):
        part(f"data_light{i}", "Led", {"in": f"data_bit{i}"}, (62 + 5 * (7 - i), y + 23), color="red", size="3",
             rotation=90)

    # --- Instruction register ----------------------------------------------
    section("Instruction register: the opcode goes to the microcode, the operand to the bus on IO.")
    y = 104
    for n, w in [("ir_d", 8), ("ir_clk", 1), ("ir_en", 1), ("ir_clr", 1), ("ir", 8), ("operand", 4),
                 ("opcode", 4), ("operand_high", 4), ("operand8", 8), ("ir_out_en", 1), ("ir_out", 8)]:
        net(n, w)
    bus("ir_d", (10, y + 1), "left")
    tunnel("CLK", "ir_clk", (10, y + 3), "left")
    part("ir", 'Register(width: 8, initial: "0")',
         {"d": "ir_d", "clk": "ir_clk", "q": "ir", "en": "ir_en", "clr": "ir_clr"}, (10, y))
    tunnel("RESET", "ir_clr", (13, y + 4), "below", gap=2)
    tunnel("II", "ir_en", (11, y + 4), "below", gap=4)
    part("ir_split", "Tap(fields: [4, 4])", {"bus": "ir", "f0": "operand", "f1": "opcode"}, (18, y))
    tunnel("OPCODE", "opcode", (23, y + 3), "right", gap=2, width=4)
    part("operand_high", 'Constant(width: 4, value: "0")', {"out": "operand_high"}, (24, y - 4))
    part("operand_wide", "Tap(fields: [4, 4])", {"f0": "operand", "f1": "operand_high", "bus": "operand8"},
         (30, y - 2), mirror=True)
    part("ir_out", "TriState(width: 8)", {"in": "operand8", "en": "ir_out_en", "out": "ir_out"}, (38, y - 1))
    tunnel("IO", "ir_out_en", (39, y + 1), "below", gap=2)
    bus("ir_out", (41, y), "right")

    # --- Registers and ALU ---------------------------------------------------
    x = 84
    section("A and B registers and the ALU: A + B, or A - B on SU, to the bus on EO.")
    for n, w in [("a_d", 8), ("a_clk", 1), ("a_en", 1), ("a", 8), ("a_out_en", 1), ("a_out", 8),
                 ("b_d", 8), ("b_clk", 1), ("b_en", 1), ("b", 8), ("su", 1), ("alu_op_high", 2),
                 ("alu_op", 3), ("sum", 8), ("carry", 1), ("zero_flag", 1), ("alu_out_en", 1),
                 ("alu_out", 8)]:
        net(n, w)
    bus("a_d", (x, 1), "left")
    tunnel("CLK", "a_clk", (x, 3), "left")
    part("a_reg", 'Register(width: 8, initial: "0")', {"d": "a_d", "clk": "a_clk", "q": "a", "en": "a_en"},
         (x, 0))
    tunnel("AI", "a_en", (x + 1, 4), "below", gap=2)
    part("a_value", "Probe(width: 8)", {"in": "a"}, (x + 10, -4))
    part("a_out", "TriState(width: 8)", {"in": "a", "en": "a_out_en", "out": "a_out"}, (x + 10, 1))
    tunnel("AO", "a_out_en", (x + 11, 3), "below", gap=2)
    bus("a_out", (x + 13, 2), "right")
    part("alu", "Alu(width: 8)", {"a": "a", "b": "b", "op": "alu_op", "out": "sum", "carry": "carry",
                                  "zero": "zero_flag"}, (x + 10, 8))
    tunnel("CARRY", "carry", (x + 15, 11), "right", gap=2)
    tunnel("ZERO", "zero_flag", (x + 15, 13), "right", gap=2)
    part("alu_out", "TriState(width: 8)", {"in": "sum", "en": "alu_out_en", "out": "alu_out"}, (x + 22, 8))
    tunnel("EO", "alu_out_en", (x + 23, 10), "below", gap=2)
    bus("alu_out", (x + 25, 9), "right")
    tunnel("SU", "su", (x + 2, 19), "left")
    part("alu_op_high", 'Constant(width: 2, value: "0")', {"out": "alu_op_high"}, (x - 5, 22))
    part("alu_op", "Tap(fields: [1, 2])", {"f0": "su", "f1": "alu_op_high", "bus": "alu_op"}, (x + 2, 18),
         mirror=True)
    bus("b_d", (x, 27), "left")
    tunnel("CLK", "b_clk", (x, 29), "left")
    part("b_reg", 'Register(width: 8, initial: "0")', {"d": "b_d", "clk": "b_clk", "q": "b", "en": "b_en"},
         (x, 26))
    tunnel("BI", "b_en", (x + 1, 30), "below", gap=2)

    # --- Flags ----------------------------------------------------------------
    section("Flags: carry and zero from the last ADD or SUB, kept on FI.")
    y = 40
    for n, w in [("flags_in", 2), ("carry_in", 1), ("zero_in", 1), ("flags_clk", 1), ("flags_en", 1),
                 ("flags_clr", 1), ("flags", 2), ("cf", 1), ("zf", 1)]:
        net(n, w)
    tunnel("CARRY", "carry_in", (x + 4, y + 1), "left")
    tunnel("ZERO", "zero_in", (x + 4, y + 3), "left")
    part("flag_bits", "Tap(fields: [1, 1])", {"f0": "carry_in", "f1": "zero_in", "bus": "flags_in"},
         (x + 4, y), mirror=True)
    tunnel("CLK", "flags_clk", (x + 18, y + 3), "left")
    part("flags", 'Register(width: 2, initial: "0")',
         {"d": "flags_in", "clk": "flags_clk", "q": "flags", "en": "flags_en", "clr": "flags_clr"}, (x + 18, y))
    tunnel("RESET", "flags_clr", (x + 21, y + 4), "below", gap=2)
    tunnel("FI", "flags_en", (x + 19, y + 4), "below", gap=4)
    part("flag_split", "Tap(fields: [1, 1])", {"bus": "flags", "f0": "cf", "f1": "zf"}, (x + 28, y))
    tunnel("CF", "cf", (x + 33, y + 1), "right")
    tunnel("ZF", "zf", (x + 33, y + 3), "right")

    # --- Output ---------------------------------------------------------------
    section("Output register, on OI, and its two hex digits.")
    y = 54
    for n, w in [("out_d", 8), ("out_clk", 1), ("out_en", 1), ("out", 8), ("out_low", 4), ("out_high", 4)]:
        net(n, w)
    bus("out_d", (x, y + 1), "left")
    tunnel("CLK", "out_clk", (x, y + 3), "left")
    part("out_reg", 'Register(width: 8, initial: "0")', {"d": "out_d", "clk": "out_clk", "q": "out", "en": "out_en"},
         (x, y))
    tunnel("OI", "out_en", (x + 1, y + 4), "below", gap=2)
    part("display", "Probe(width: 8)", {"in": "out"}, (x + 10, y - 4))
    part("out_split", "Tap(fields: [4, 4])", {"bus": "out", "f0": "out_low", "f1": "out_high"}, (x + 10, y))
    for i, (digit, nibble) in enumerate([("high", "out_high"), ("low", "out_low")]):
        top = y + 8 + i * 20
        segs = net(f"{digit}_segments", 8)
        part(f"hex_{digit}", f'Rom(addr_width: 4, data_width: 8, contents: "{HEX_SEGMENTS}")',
             {"addr": nibble, "data": segs}, (x + 18, top + 6))
        pins = {"bus": segs}
        seg_pins = {}
        for b, s in enumerate(["a", "b", "c", "d", "e", "f", "g", "dp"]):
            n = net(f"{digit}_{s}")
            pins[f"f{b}"] = n
            seg_pins[s] = n
        part(f"{digit}_split", "Tap(fields: [1, 1, 1, 1, 1, 1, 1, 1])", pins, (x + 28, top))
        part(f"{digit}_digit", 'Chip(name: "7seg", params: { "color": "red", "size": "small" })', seg_pins, (x + 37, top))

    # --- Control --------------------------------------------------------------
    section("""Control: a step counter on the falling clock edge, back to 0 after step 4,
and the microcode ROM, addressed by the step, the opcode and the flags.""")
    y = 120
    for n, w in [("step_clk", 1), ("step", 3), ("step_clr", 1), ("step5", 1), ("step_reset", 1),
                 ("uop", 4), ("ucf", 1), ("uzf", 1), ("uaddr", 9), ("control", 16)]:
        net(n, w)
    tunnel("NCLK", "step_clk", (6, y + 3), "left")
    part("step_count", 'Counter(width: 3, initial: "0")', {"clk": "step_clk", "q": "step", "clr": "step_clr"},
         (6, y))
    part("step_decoder", "Decoder(select: 3)", {"in": "step", "out5": "step5"}, (16, y + 6))
    tunnel("RESET", "step_reset", (32, y + 19), "left")
    part("step_clear", "Or()", {"in0": "step5", "in1": "step_reset", "out": "step_clr"}, (32, y + 16))
    tunnel("OPCODE", "uop", (34, y + 3), "left", width=4)
    tunnel("CF", "ucf", (34, y + 5), "left")
    tunnel("ZF", "uzf", (34, y + 7), "left")
    part("uaddr", "Tap(fields: [3, 4, 1, 1])", {"f0": "step", "f1": "uop", "f2": "ucf", "f3": "uzf", "bus": "uaddr"},
         (34, y), mirror=True)
    part("microcode", 'Rom(addr_width: 9, data_width: 16, image: "microcode.hex")',
         {"addr": "uaddr", "data": "control"}, (44, y + 2))
    pins = {"bus": "control"}
    for i, signal in enumerate(CONTROL):
        n = net(f"control_{signal.lower()}")
        pins[f"f{i}"] = n
        tunnel(signal, n, (60, y - 12 + 2 * i + 1), "right")
    part("control_split", "Tap(fields: [" + ", ".join(["1"] * 16) + "])", pins, (54, y - 12))


# --- Front panel ----------------------------------------------------------------

panel_parts = []
drawings = []

PANEL_COLOR = "#bdbdbd"
PLATE = "#101010"
INK = "#f0f0f0"


def plate(text, cx, y, size=2.0, width=None):
    """A label: light text on a black plate, centered on `cx`, its top at
    `y`."""
    width = width or round(len(text) * size * 0.52) + 2
    if (2 * cx - width) % 2:
        width += 1
    x = round(cx - width / 2)
    height = round(size + 0.5)
    drawings.append(f'(shape: Rect(size: ({width}, {height}), filled: true), pos: ({x}, {y}), color: "{PLATE}")')
    text = text.replace('"', '\\"')
    drawings.append(f'(shape: Text(text: "{text}", size: {size}), pos: ({x + 1}, {y}), color: "{INK}")')


def place(name, x, y):
    panel_parts.append(f'"{name}": (pos: ({x}, {y}), label: "")')


# A row of switches 4 apart: 2 of switch, 2 of room.
PITCH = 4


def front_panel():
    plate("SAP-1", 5, 1)
    ax, dx, top = 3, 23, 10
    plate("ADDR", ax + 8, top - 3)
    plate("DATA", dx + 16, top - 6)
    plate("OPCODE  OPERAND", dx + 16, top - 3)
    # Each bit: a light, its number, and its switch, lined up on its middle.
    for group, x, bits in [("addr", ax, 4), ("data", dx, 8)]:
        for i in range(bits):
            # A switch's middle is 1.5 from its left; a light's, drawn 3
            # across, 2.5 from its own.
            mid = x + 1.5 + i * PITCH
            bit = bits - 1 - i
            place(f"{group}_light{bit}", round(mid - 2.5), top)
            plate(str(bit), mid, top + 4, width=3)
        place(f"{group}_sw", x, top + 7)
    plate("OUTPUT", 66, top - 3)
    place("high_digit", 60, top + 1)
    place("low_digit", 66, top + 1)
    # The controls: a toggle's two positions above and below it, a
    # button's name below it.
    row = 28
    controls = [("run", "RUN", "PROG"), ("load", None, "LOAD"), ("auto", "AUTO", "MAN"),
                ("step_button", None, "STEP"), ("clr", None, "CLR"), ("go", None, "GO"),
                ("speed", "FAST", "SLOW")]
    for i, (name, up, down) in enumerate(controls):
        x = 4 + i * 10
        if up:
            plate(up, x + 1.5, row - 3)
        place(name, x, row)
        plate(down, x + 1.5, row + 5)


TESTS = """
        Script(
            name: "fibonacci",
            steps: [
                Until(name: "display", value: "1", within: "2ms"),
                Until(name: "display", value: "2", within: "2ms"),
                Until(name: "display", value: "3", within: "2ms"),
                Until(name: "display", value: "5", within: "2ms"),
                Until(name: "display", value: "8", within: "2ms"),
                Until(name: "display", value: "13", within: "2ms"),
                Until(name: "display", value: "21", within: "2ms"),
                Until(name: "display", value: "34", within: "2ms"),
                Until(name: "display", value: "55", within: "2ms"),
                Until(name: "display", value: "89", within: "2ms"),
                Until(name: "display", value: "144", within: "2ms"),
                // 144 + 233 carries: the program starts again.
                Until(name: "display", value: "0", within: "2ms"),
                Until(name: "display", value: "1", within: "2ms"),
            ],
        ),
        Script(
            name: "count down from 3 and halt, entered with the switches",
            steps: [
                Set({ "run": "0" }), // PROG
                Set({ "addr_sw": "0", "data_sw": "0x53" }), // LDI 3
                Pulse("load"),
                Set({ "addr_sw": "1", "data_sw": "0xE0" }), // OUT
                Pulse("load"),
                Set({ "addr_sw": "2", "data_sw": "0x3F" }), // SUB 15
                Pulse("load"),
                Set({ "addr_sw": "3", "data_sw": "0x85" }), // JZ 5
                Pulse("load"),
                Set({ "addr_sw": "4", "data_sw": "0x61" }), // JMP 1
                Pulse("load"),
                Set({ "addr_sw": "5", "data_sw": "0xE0" }), // OUT
                Pulse("load"),
                Set({ "addr_sw": "6", "data_sw": "0xF0" }), // HLT
                Pulse("load"),
                Set({ "addr_sw": "15", "data_sw": "0x01" }), // 1
                Pulse("load"),
                Pulse("clr"),
                Set({ "run": "1" }),
                Run("100us"),
                Expect({ "display": "0", "pc_value": "0" }), // stopped until GO
                Pulse("go"),
                Until(name: "display", value: "3", within: "1ms"),
                Until(name: "display", value: "2", within: "1ms"),
                Until(name: "display", value: "1", within: "1ms"),
                Until(name: "halted", value: "1", within: "1ms"),
                Expect({ "display": "0", "pc_value": "7" }),
                Run("1ms"),
                Expect({ "display": "0", "halted": "1", "pc_value": "7" }),
            ],
        ),
        Script(
            name: "the lights show the RAM at the switches' address while programming",
            steps: [
                Set({ "run": "0", "addr_sw": "4" }),
                Run("10us"),
                Expect({ "ram_addr": "4", "ram_q": "0x2E" }),
                Set({ "addr_sw": "12" }),
                Run("10us"),
                Expect({ "ram_addr": "12", "ram_q": "0x63" }),
            ],
        ),
        Script(
            name: "in MAN, each press of STEP is a clock",
            steps: [
                Set({ "auto": "0" }),
                Pulse("clr"),
                Run("100us"),
                Expect({ "step": "0", "pc_value": "0" }),
                // Fetch: step 0 puts the PC in the MAR, step 1 counts.
                Pulse("step_button"), Run("10us"),
                Expect({ "step": "1", "mar": "0", "pc_value": "0" }),
                Pulse("step_button"), Run("10us"),
                Expect({ "step": "2", "ir": "0x51", "pc_value": "1" }),
                Pulse("step_button"), Run("10us"),
                Pulse("step_button"), Run("10us"),
                Pulse("step_button"), Run("10us"),
                Expect({ "step": "0", "a": "1" }),
            ],
        ),
        Script(
            name: "SLOW runs a clock a second",
            steps: [
                Set({ "speed": "0" }),
                Pulse("clr"),
                Pulse("go"),
                Run("2.2s"),
                Expect({ "pc_value": "1", "step": "2" }), // two falling edges in
                Run("3s"),
                Expect({ "pc_value": "1", "a": "1" }),
            ],
        ),
"""


def main():
    schematic()
    front_panel()
    net_text = "\n".join(f'        "{n}": {w},' for n, w in sorted(nets.items()))
    text = f"""// Written by build.py: change that, not this.
//
// An 8-bit computer after Ben Eater's breadboard design (https://eater.net/8bit),
// the SAP-1 of Malvino's Digital Computer Electronics: an 8-bit bus, A and B
// registers, an adder / subtracter with carry and zero flags, 16 bytes of RAM,
// a 4-bit program counter, and microcode in a ROM (microcode.hex) stepped on
// the falling clock edge.
//
// Instructions (opcode in the high nibble, address or value in the low one):
//   0 NOP   1 LDA a   2 ADD a   3 SUB a   4 STA a   5 LDI n   6 JMP a
//   7 JC a  8 JZ a    E OUT     F HLT
//
// The RAM holds a program that shows the Fibonacci numbers up to 144 (90 in
// hex), then starts again when an addition carries.
//
// Press P for the front panel and use the Interact tool. To enter a program:
// set RUN / PROG to PROG, and for each byte set the ADDR and DATA switches
// and press LOAD (the lights show the byte at the address); then RUN, CLR
// and GO. AUTO runs the clock, FAST at 100 kHz or SLOW at 1 Hz; in MAN, each
// press of STEP is one clock. HLT stops it until CLR.
Circuit(
    format_version: 4,
    name: "computer",
    description: "8-bit microcoded computer with 16 bytes of RAM and a front panel",
    nets: {{
{net_text}
    }},
    parts: {{{chr(10).join(lines)}
    }},
    panel: (
        color: "{PANEL_COLOR}",
        parts: {{
{chr(10).join("            " + p + "," for p in panel_parts)}
        }},
        drawings: [
{chr(10).join("            " + d + "," for d in drawings)}
        ],
    ),
    tests: [{TESTS}    ],
)
"""
    (HERE / "computer.ron").write_text(text)


if __name__ == "__main__":
    main()
