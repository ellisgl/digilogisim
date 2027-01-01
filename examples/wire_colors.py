#!/usr/bin/env python3
"""Colors the wires of the example machines, the same in all of them:

    blue    addresses
    yellow  data
    purple  clocks
    red     resets
    green   control: reading, writing, and what is selected to do it

Anything else keeps the plain wires, so that a color always says what it
is on. The build.py files that write a circuit pass it through `colored`.
For one drawn in the editor, or to do them all again:

    ./wire_colors.py [machine ...]
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
COLORS = {"address": "blue", "data": "yellow", "clock": "purple", "reset": "red", "control": "green"}

Z80 = r"a\d+ addr rom_a ram_a", r"(mreq|rd|wr)(_n)? iorq_n ram_oe ram_we rom_oe"
ALTAIR = {
    "data": "data",
    "clock": r"clk phase phi\d",
    "reset": "reset",
    "control": "memr inp out dbin wr wr_n wo_n ram_sel ram_oe ram_we reg_sel at_sio at_ff",
}
BE_6502 = {"address": r"a\d+", "data": r"d\d n129", "clock": "clk", "reset": "rst_n", "control": r"rw cs\d"}

# What is on each machine's signals: patterns for the labels of its tunnels
# and the names of its nets.
MACHINES = {
    "ttl8": {
        "address": r"addr addr_mar addr_nibble\d a\d+ mar\d+ pc\d+ sel_a\d+ rom_a ram_a scr_a",
        "data": r"bus\d data rom_q\d? ram_q\d? kbd_data kbd\d",
        "clock": "clk nclk",
        "reset": "reset nreset",
        "control": r"n_(a|b|x|t|ir|pcl|pch|marl|marh|mem|alu|flags)_(in|out) n_pc_load n?ram_(sel|we) scr_we n_(rom|scr|kbd)_sel",
    },
    "slice16": {
        "address": "mar_addr ram_addr",
        "data": r"y y_\d dbus d_\d mem ram_word",
        "clock": "clk",
        "reset": "reset reset_n",
        "control": "read write ram_we ram_sel io reg_sel serial_we",
    },
    "altair8800": {"address": "addr ram_a", **ALTAIR},
    "altair_cpm": {"address": "addr rom_a", **ALTAIR, "control": ALTAIR["control"] + " rom_sel rom_oe at_disk"},
    "egl80": {
        "address": Z80[0],
        "data": "data mem to_cpu",
        "clock": "clk dot",
        "reset": "reset reset_in reset_n",
        "control": Z80[1] + " iorq mem_rd ctl_we key_rd",
    },
    "z80_stopwatch": {
        "address": Z80[0],
        "data": "data",
        "clock": "clk",
        "reset": "reset reset_n",
        "control": Z80[1] + " io_rd_n io_wr_n (ctc|pio|ports|timer)_n",
    },
    "sprite80": {
        "address": Z80[0],
        "data": "data",
        "clock": "clk ay_clk",
        "reset": "reset reset_n",
        "control": Z80[1] + " ay_n vdp_n csr_n csw_n",
    },
    "sap1": {
        "address": r"mar mar_d ram_addr addr_sw addr_bit\d",
        "data": r"BUS ram_q ram_in data_sw data_bit\d",
        "clock": "CLK NCLK osc fast slow clock_source ram_clk",
        "reset": "RESET",
        "control": "control ram_we AI AO BI CE CO EO FI HLT II IO J MI OI RI RO SU",
    },
    "eprommint": {
        "address": r"A\d+ memio_U\d_a",
        "data": r"D\d memio_U\d_d",
        "clock": "sequencer_CLK",
        "reset": "n_RST sequencer_n_RST sequencer_n_RST_IN",
        "control": r"n_RD_\w+ n_WR_M n_OUT_\w+ WR_\w+ memio_n_RAM_CS",
    },
    "BE-6502-SD": BE_6502,
    "BE-6502-SER": BE_6502,
    "BE-6502-LCD": {
        "address": r"A\d+ RRABUS",
        "data": r"DBUS n9 n1[89] n2[0-5] n29 n3[0-6]",
        "clock": "CLK",
        "reset": "nRESET",
        "control": r"RW CS\d",
    },
    "cosmac_elf": {
        "address": "ma hi addr ram_addr addr_top",
        "data": "bus",
        "clock": "clk",
        "control": "mrd mrd_n mwr mwr_n ram_we",
    },
    "micro6502": {
        "address": r"addr (ram|rom|screen)_addr a\d+(_\w+)?",
        "data": "data",
        "clock": "clk nclk",
        "reset": "reset nreset",
        "control": r"rw nrw (ram|rom|screen)_sel (ram|rom|kbd|vbl)_oe ram_we io_\w+",
    },
    # Addresses and data share these two's bus: it has the color of data.
    "i8008": {
        "address": "lo hi hi_addr hi_rest ram_addr",
        "data": "d",
        "clock": r"clk phase phi\d",
        "control": r"mem_oe mem_we in0 out\d",
    },
    "mcs4": {"data": "d", "clock": r"clk phase phi\d", "reset": "reset", "control": r"cm_rom cm_ram\d?"},
}


def signals(text):
    """Each signal's nets: what a tunnel's label joins, or a net alone."""
    text = re.sub(r"(?m)^\s*//.*$", "", text)
    at = text.index("nets: {")
    nets = re.findall(r'"([^"]+)":', text[at:text.index("}", at)])
    labels = re.findall(r'kind:\s*Tunnel\(\s*label:\s*"([^"]+)"[^)]*\),\s*pins:\s*\{\s*"p":\s*"([^"]+)"', text)
    found = {}
    for label, net in labels:
        found.setdefault(label, set()).add(net)
    tunnelled = set().union(*found.values())
    for net in nets:
        if net not in tunnelled:
            found.setdefault(net, set()).add(net)
    return found


def colored(text, machine):
    """The circuit `text` with the wires of `machine` colored."""
    text = re.sub(r"(?m)^    wire_colors: \{\n(?:        .*\n)*    \},\n", "", text)
    found, colors, by = signals(text), {}, {}
    for what, patterns in MACHINES[machine].items():
        for pattern in patterns.split():
            hits = [s for s in found if re.fullmatch(pattern, s)]
            if not hits:
                raise SystemExit(f"{machine}: no signal {pattern}")
            for signal in hits:
                if by.setdefault(signal, what) != what:
                    raise SystemExit(f"{machine}: {signal} is both {by[signal]} and {what}")
                colors.update({net: COLORS[what] for net in found[signal]})
    block = "".join(f'        "{net}": "{color}",\n' for net, color in sorted(colors.items()))
    # Where the editor writes them: before the drawings, which come last.
    at = text.find("\n    drawings: [\n") + 1 or text.rindex("\n)") + 1
    return f"{text[:at]}    wire_colors: {{\n{block}    }},\n{text[at:]}"


if __name__ == "__main__":
    for machine in sys.argv[1:] or MACHINES:
        path = os.path.join(HERE, machine, f"{machine}.ron")
        with open(path, encoding="utf-8", newline="") as f:
            text = f.read()
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(colored(text, machine))
