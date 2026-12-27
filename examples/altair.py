"""What the Altair examples share: the clock, the processor and the front
panel of the MITS Altair 8800, its sense switches and its serial port. See
altair8800/build.py for how they work.
"""

from schematic import WIDTHS, Part, buffer, constant, flipflop, gate, inverter, key, local, register, source, tap

WIDTHS.update({
    "addr": 16, "data": 8, "phase": 2, "status": 8, "low": 8, "high": 8, "sw": 16, "sw_lo": 8, "sw_hi": 8,
    "keys": 7, "now": 7, "was": 7, "not_was": 7, "pressed": 7, "seq": 2, "jam_sel": 2, "jam_byte": 8,
    "port": 7, "jmp": 8, "nop_code": 8,
    "ff": 8, "sio": 7, "top_lamps": 18, "low_lamps": 18, "one2": 2,
})

# The pins of a RAM.
RAM = {"addr": (0, 1, "L"), "d": (0, 3, "L"), "clk": (0, 5, "L"), "q": (5, 3, "R"), "we": (1, 6, "B"),
       "oe": (3, 6, "B")}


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


def switches_section(b, x, y, at="0"):
    """`at` is the address the switches are at first."""
    sw = {"out": (48, 2, "R")}
    x1 = b.row([
        (Part("switches", f'Input(width: 16, initial: "{at}")', (48, 4), sw, {"out": "sw"},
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


def writes(b, x, y):
    """What writes the memory, at `ram_sel`: the processor and DEPOSIT, but
    where PROTECT has set the bit for that 1 KiB."""
    local("block", "store_cpu", "store")
    bits = WIDTHS["block"]
    b.row([(inverter("out_inv", "out", "not_out"), 0), (inverter("prot_inv", "prot_bit", "writable"), 0),
           (inverter("panel_inv", "panel", "not_panel"), 0)], x, y)
    b.row([(gate("store_cpu_gate", "And", ["wr", "not_out"], "store_cpu"), 0),
           (gate("store_gate", "Or", ["store_cpu", "dep_write"], "store"), 1),
           (gate("ram_we_gate", "And", ["store", "ram_sel", "writable"], "ram_we"), 2)], x, y + 5)
    b.row([(gate("ram_oe_gate", "And", ["memr", "dbin", "ram_sel", "not_panel"], "ram_oe"), 0)], x, y + 15)
    x += 62
    b.row([(tap("block_tap", "addr", [("", 10), ("block", bits), ("", 6 - bits)][:3 if bits < 6 else 2]), 0),
           (Part("protection", f'Ram(addr_width: {bits}, data_width: 1, contents: "{1 << bits}*0")', (5, 6), RAM,
                 {"addr": "block", "d": "protect", "clk": "phi2", "q": "prot_bit", "we": "prot_we", "oe": "one"},
                 "", ["q"]), 0)], x, y)
    b.row([(gate("prot_key_gate", "Or", ["protect", "unprotect"], "prot_key"), 0),
           (gate("prot_we_gate", "And", ["prot_key", "idle"], "prot_we"), 0)], x + 34, y)
    b.row([(gate("prot_gate", "And", ["prot_bit", "ram_sel"], "prot"), 0)], x + 34, y + 7)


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


def build_panel(more=()):
    """The front panel: two rows of eighteen lamps 3 apart, with the address
    switches under the address lamps, and the keys below. `more` are other
    parts on it."""
    parts, drawings = list(more), []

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
