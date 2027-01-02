# Parts reference

<!-- Made from the editor's palette: do not edit. To make it again, run
     DLS_UPDATE_DOCS=1 cargo test -p dls-gui --test docs -->

Every part in the editor's palette, in its groups. For each: what it does, how a circuit file writes it with its default settings, and its pins with their widths in bits. Widths follow the settings: a `width: 8` part has 8-bit pins where these have 4.

In a circuit file, settings left out take their defaults, so `And()` is a 2-input, 1-bit AND gate. A chip is written `Chip(name: "...")`, with any parameters in `params`. [Tutorial 5](5-command-line.md) shows how a circuit file uses parts.

## Groups

* [Inputs](#inputs)
* [Gates](#gates)
* [Arithmetic](#arithmetic)
* [Memory](#memory)
* [Selection](#selection)
* [Flip-flops & latches](#flip-flops--latches)
* [Outputs](#outputs)
* [Subcircuits](#subcircuits)
* [Wiring](#wiring)
* [Processors](#processors)
* [Displays](#displays)
* [Input devices](#input-devices)
* [Interfaces](#interfaces)
* [Sound](#sound)
* [Timers](#timers)
* [Am2900 family](#am2900-family)
* [7400 series](#7400-series)
* [4000 series](#4000-series)

## Inputs

### Switch

Toggle switch (input).

`Input()`

* Outputs: `out` (1)

### Button

Momentary push button (1 while pressed).

`Button()`

* Outputs: `out` (1)

### SPDT switch

Switch with real contacts: common pin c thrown to a or b, passing signals both ways.

`Throw()`

* Contacts: `c` (1), `a` (1), `b` (1)

### SPDT button

Push button with real contacts: common pin c meets a, or b while it is pressed.

`Throw(momentary: true)`

* Contacts: `c` (1), `a` (1), `b` (1)

### Clock

Free-running clock.

`Clock(frequency: "1MHz")`

* Outputs: `out` (1)

### Constant

Fixed value.

`Constant(value: "1")`

* Outputs: `out` (1)

### VCC

The supply: always 1.

`Vcc`

* Outputs: `out` (1)

### GND

Ground: always 0.

`Gnd`

* Outputs: `out` (1)

## Gates

### AND

AND gate.

`And()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### OR

OR gate.

`Or()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### XOR

Exclusive-OR gate.

`Xor()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### NAND

NAND gate.

`Nand()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### NOR

NOR gate.

`Nor()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### XNOR

Exclusive-NOR gate.

`Xnor()`

* Inputs: `in0` (1), `in1` (1)
* Outputs: `out` (1)

### NOT

Inverter.

`Not()`

* Inputs: `in` (1)
* Outputs: `out` (1)

### Buffer

Non-inverting buffer.

`Buffer()`

* Inputs: `in` (1)
* Outputs: `out` (1)

### Tri-state

Tri-state buffer (out = in while en = 1, else Z).

`TriState()`

* Inputs: `in` (1), `en` (1)
* Outputs: `out` (1)

## Arithmetic

### Adder

Binary adder with carry.

`Adder(width: 4)`

* Inputs: `a` (4), `b` (4), `cin` (1)
* Outputs: `sum` (4), `cout` (1)

### ALU

op: 0 add, 1 subtract, 2 and, 3 or, 4 xor, 5 not, 6 shift left, 7 shift right.

`Alu(width: 8)`

* Inputs: `a` (8), `b` (8), `op` (3)
* Outputs: `out` (8), `carry` (1), `zero` (1)

### Multiplier

a * b + add, unsigned or signed, in two halves.

`Multiplier(width: 8)`

* Inputs: `a` (8), `b` (8), `add` (8)
* Outputs: `low` (8), `high` (8)

### Divider

a / b, unsigned or signed: quotient q and remainder r. high: the upper half of a dividend twice as wide.

`Divider(width: 8)`

* Inputs: `a` (8), `b` (8), `high` (8)
* Outputs: `q` (8), `r` (8)

### Shifter

Shifts or rotates by any number of bits, either way.

`Shifter(width: 8)`

* Inputs: `in` (8), `by` (3)
* Outputs: `out` (8)

### Comparator

Compares two numbers, unsigned or signed: lt, eq, gt.

`Comparator(width: 4)`

* Inputs: `a` (4), `b` (4)
* Outputs: `lt` (1), `eq` (1), `gt` (1)

## Memory

### Register

Rising-edge register with enable and clear.

`Register(width: 4, initial: "0")`

* Inputs: `d` (4), `clk` (1), `en` (1), `clr` (1)
* Outputs: `q` (4)

### Counter

Binary counter with load, enable, clear and carry out.

`Counter(width: 4, initial: "0")`

* Inputs: `d` (4), `clk` (1), `load` (1), `en` (1), `clr` (1)
* Outputs: `q` (4), `carry` (1)

### Shift register

Shifts in towards out on the rising clock edge, with load, enable and clear.

`ShiftRegister(length: 8, initial: "0")`

* Inputs: `in` (1), `clk` (1), `shift` (1), `d` (8), `load` (1), `clr` (1)
* Outputs: `q` (8), `out` (1)

### Random source

A new random number on each rising clock edge, the same ones in every run.

`Random(width: 8)`

* Inputs: `clk` (1), `en` (1), `clr` (1)
* Outputs: `q` (8)

### ROM

Read-only memory; contents as hex words or an image file. With the bus interface and a write time, an EEPROM.

`Rom(addr_width: 4, data_width: 8)`

* Inputs: `addr` (4), `oe` (1)
* Outputs: `data` (8)

### RAM

Memory written on the rising clock edge while we is 1, or with the bus interface while ce_n and we_n are low.

`Ram(addr_width: 4, data_width: 8)`

* Inputs: `addr` (4), `d` (8), `clk` (1), `we` (1), `oe` (1)
* Outputs: `q` (8)

### 62256

62256 static RAM: 32K by 8, a RAM with the bus interface.

`Chip(name: "62256")`

* Inputs: `a` (15), `ce_n` (1), `oe_n` (1), `we_n` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |

### 28C256

28C256 EEPROM: 32K by 8, a ROM with the bus interface and a write time.

`Chip(name: "28C256")`

* Inputs: `a` (15), `ce_n` (1), `oe_n` (1), `we_n` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `10ms` | how long writing a page takes (0: at once). |

### 24C02

24C02 EEPROM: 256 bytes on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C02")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C04

24C04 EEPROM: 512 bytes on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C04")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C08

24C08 EEPROM: 1K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C08")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C16

24C16 EEPROM: 2K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C16")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C32

24C32 EEPROM: 4K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C32")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C64

24C64 EEPROM: 8K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C64")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C128

24C128 EEPROM: 16K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C128")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C256

24C256 EEPROM: 32K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C256")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### 24C512

24C512 EEPROM: 64K on an I2C bus, with pull-ups on scl and sda.

`Chip(name: "24C512")`

* Inputs: `scl` (1), `a0` (1), `a1` (1), `a2` (1), `wp` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |
| `write_time` | `5ms` | how long writing a page takes, while it does not answer (0: at once). |

### sd_card

SD card in its slot, on an SPI bus; what is written to it is kept beside its image.

`Chip(name: "sd_card")`

* Inputs: `cs_n` (1), `mosi` (1), `sclk` (1)
* Outputs: `wp` (1), `cd_n` (1), `miso` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `image` | none | file with what the card holds, relative to the circuit; left out, an empty card. |
| `size` | `8` | megabytes, if the image is not bigger. One of `1`, `8`, `32`, `128`, `512`, `2048`, `8192`. |
| `type` | `SDHC` | SDHC: addressed by block; SDSC, up to 1 GB: older, addressed by byte. |

### FD-400

Pertec 8-inch floppy disk drive, on the cable of an 88-DCDD; what is written to its disk is kept beside the image.

`Chip(name: "FD-400")`

* Inputs: `to_drives` (10)
* Outputs: `from_drives` (4)

| Parameter | Default | What it sets |
|---|---|---|
| `image` | none | file with what the disk holds, relative to the circuit; left out, a blank disk. |
| `address` | `0` | which drive on the cable it is, 0 to 15. |

### i4001

Intel 4001 ROM for the 4004: 256 bytes and a 4-line I/O port, picked by its chip number.

`Chip(name: "i4001")`

* Inputs: `phi1` (1), `phi2` (1), `sync` (1), `cl` (1), `cm` (1), `reset` (1)
* Both ways: `d` (4), `io` (4)

| Parameter | Default | What it sets |
|---|---|---|
| `chip` | `0` | chip number, 0 to 15. |
| `inputs` | `0000` | which port lines are inputs, io3 to io0 (1: input, 0: output). |
| `contents` | none | hex bytes: 1e 2f 3*0. |
| `image` | none | image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX). |

### i4002

Intel 4002 RAM for the 4004: four registers of 20 characters and a 4-line output port.

`Chip(name: "i4002")`

* Inputs: `phi1` (1), `phi2` (1), `sync` (1), `p0` (1), `cm` (1), `reset` (1)
* Outputs: `o` (4)
* Both ways: `d` (4)

| Parameter | Default | What it sets |
|---|---|---|
| `variant` | `1` | 4002-1 (chips 0 and 1) or 4002-2 (chips 2 and 3); p0 picks between the two. |

## Selection

### Multiplexer

out = the input numbered by sel.

`Mux()`

* Inputs: `in0` (1), `in1` (1), `sel` (1)
* Outputs: `out` (1)

### Decoder

Sets the output numbered by its input.

`Decoder(select: 2)`

* Inputs: `in` (2), `en` (1)
* Outputs: `out0` (1), `out1` (1), `out2` (1), `out3` (1)

### Priority encoder

out = number of the highest input that is 1.

`Encoder(select: 2)`

* Inputs: `in0` (1), `in1` (1), `in2` (1), `in3` (1)
* Outputs: `out` (2), `valid` (1)

## Flip-flops & latches

### D flip-flop

q takes d on each rising clock edge; set / reset act at once.

`DFlipFlop(initial: "0")`

* Inputs: `d` (1), `clk` (1), `set` (1), `reset` (1)
* Outputs: `q` (1), `nq` (1)

### T flip-flop

q toggles on each rising clock edge while t is 1.

`TFlipFlop(initial: "0")`

* Inputs: `t` (1), `clk` (1), `set` (1), `reset` (1)
* Outputs: `q` (1), `nq` (1)

### JK flip-flop

jk: 00 hold, 01 reset, 10 set, 11 toggle, on rising clock edges.

`JkFlipFlop(initial: "0")`

* Inputs: `j` (1), `k` (1), `clk` (1), `set` (1), `reset` (1)
* Outputs: `q` (1), `nq` (1)

### D latch

q follows d while en is 1.

`DLatch`

* Inputs: `d` (1), `en` (1)
* Outputs: `q` (1), `nq` (1)

### SR latch

s sets q, r resets it.

`SrLatch`

* Inputs: `s` (1), `r` (1)
* Outputs: `q` (1), `nq` (1)

## Outputs

### LED

1-bit LED.

`Led`

* Inputs: `in` (1)

### Probe

Shows a value.

`Probe(width: 4)`

* Inputs: `in` (4)

## Subcircuits

### Input port

An input pin of this circuit when another circuit uses it.

`Port(dir: In)`

* Outputs: `out` (1)

### Output port

An output pin of this circuit when another circuit uses it.

`Port(dir: Out)`

* Inputs: `in` (1)

## Wiring

### Relay

Contacts moved by a coil: c meets a, or b while one end of the coil is high and the other low.

`Relay()`

* Inputs: `coil1` (1), `coil2` (1)
* Contacts: `c` (1), `a` (1), `b` (1)

### Tunnel

Tunnels with the same label are connected without a wire.

`Tunnel(label: "bus")`

* Inputs: `p` (1)

### Bus tap

Joins a bus to its fields (low bits first), whichever way signals go.

`Tap(fields: [1, 1, 1, 1])`

* Both ways: `bus` (4), `f0` (1), `f1` (1), `f2` (1), `f3` (1)

### Pull-up

Weak 1 on undriven bits.

`PullUp()`

* Outputs: `out` (1)

### Pull-down

Weak 0 on undriven bits.

`PullDown()`

* Outputs: `out` (1)

## Processors

### 6502

NMOS 6502 processor: one bus cycle per clock, as the real chip.

`Chip(name: "6502")`

* Inputs: `clk` (1), `reset_n` (1), `irq_n` (1), `nmi_n` (1), `rdy` (1)
* Outputs: `addr` (16), `rw` (1), `sync` (1)
* Both ways: `data` (8)

### 65C02

CMOS 65C02 processor (WDC W65C02S): the 6502 with new instructions, bit instructions, WAI and STP.

`Chip(name: "65C02")`

* Inputs: `clk` (1), `reset_n` (1), `irq_n` (1), `nmi_n` (1), `rdy` (1)
* Outputs: `addr` (16), `rw` (1), `sync` (1)
* Both ways: `data` (8)

### 1802

RCA CDP1802 COSMAC processor: eight clock pulses to a machine cycle, with the multiplexed address bus and timing pulses of the real chip.

`Chip(name: "1802")`

* Inputs: `clk` (1), `ef_n` (4), `int_n` (1), `dma_in_n` (1), `dma_out_n` (1), `clear_n` (1), `wait_n` (1)
* Outputs: `ma` (8), `mrd_n` (1), `mwr_n` (1), `tpa` (1), `tpb` (1), `n` (3), `sc` (2), `q` (1)
* Both ways: `bus` (8)

### i8008

Intel 8008 processor: 8 bits, its address, data and I/O multiplexed on one bus in cycles of up to five states, told by its state lines.

`Chip(name: "i8008")`

* Inputs: `phi1` (1), `phi2` (1), `ready` (1), `interrupt` (1)
* Outputs: `sync` (1), `s` (3)
* Both ways: `d` (8)

### i8080

Intel 8080 processor: 8 bits with a 16-bit address bus, two clock phases, and each machine cycle's kind sent on the data bus with SYNC.

`Chip(name: "i8080")`

* Inputs: `phi1` (1), `phi2` (1), `ready` (1), `hold` (1), `int` (1), `reset` (1)
* Outputs: `a` (16), `sync` (1), `dbin` (1), `wr_n` (1), `wait` (1), `hlda` (1), `inte` (1)
* Both ways: `d` (8)

### z80

Zilog Z80 processor: 8 bits with a 16-bit address bus, the 8080's instructions and more, and refresh for dynamic memory.

`Chip(name: "z80")`

* Inputs: `clk` (1), `wait_n` (1), `busrq_n` (1), `int_n` (1), `nmi_n` (1), `reset_n` (1)
* Outputs: `a` (16), `m1_n` (1), `mreq_n` (1), `iorq_n` (1), `rd_n` (1), `wr_n` (1), `rfsh_n` (1), `halt_n` (1), `busak_n` (1)
* Both ways: `d` (8)

### i4004

Intel 4004 processor: 4 bits, an instruction cycle of eight clock periods on a 4-bit multiplexed bus, for the 4001 ROM and 4002 RAM.

`Chip(name: "i4004")`

* Inputs: `phi1` (1), `phi2` (1), `test` (1), `reset` (1)
* Outputs: `sync` (1), `cm_rom` (1), `cm_ram` (4)
* Both ways: `d` (4)

## Displays

### monitor

CRT / VGA monitor that draws the sync and color signals it is given.

`Chip(name: "monitor")`

* Inputs: `hsync` (1), `vsync` (1), `r` (1), `g` (1), `b` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `standard` | `vga` | vga, ntsc, pal or secam. |
| `sync` | none | separate (hsync, vsync) or composite (sync). |
| `polarity` | none | negative (sync pulses low) or positive. |
| `color` | none | rgb (r, g, b pins) or mono (video pin). |
| `bits` | none | bits per color. |
| `width` | none | pixels across. |
| `line` | none | time of a whole line, e.g. 64us. |
| `h_start` | none | from horizontal sync to the picture. |
| `h_active` | none | time of the visible part of a line. |
| `lines` | none | lines per frame. |
| `v_start` | none | lines from vertical sync to the picture. |
| `v_active` | none | visible lines. |

### TMS9918A

TI TMS9918A video processor with its 16K of video memory: four modes and 32 sprites, 60 pictures a second in a window.

`Chip(name: "TMS9918A")`

* Inputs: `mode` (1), `csr_n` (1), `csw_n` (1), `reset_n` (1)
* Outputs: `int_n` (1)
* Both ways: `d` (8)

### TMS9929A

TI TMS9929A video processor with its 16K of video memory: four modes and 32 sprites, 50 pictures a second in a window.

`Chip(name: "TMS9929A")`

* Inputs: `mode` (1), `csr_n` (1), `csw_n` (1), `reset_n` (1)
* Outputs: `int_n` (1)
* Both ways: `d` (8)

### text_screen

Memory-mapped text display: write characters over a bus; draws 60 frames a second.

`Chip(name: "text_screen")`

* Inputs: `addr` (10), `clk` (1), `d` (8), `cs` (1), `we` (1)
* Outputs: `vblank` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `cols` | `40` | characters across. |
| `rows` | `25` | lines of characters. |
| `color` | `green` | green, amber or white on black. |

### 7seg

7-segment digit with decimal point; multiplexed digits stay lit as the eye sees them.

`Chip(name: "7seg")`

* Inputs: `a` (1), `b` (1), `c` (1), `d` (1), `e` (1), `f` (1), `g` (1), `dp` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `common` | `cathode` | cathode (segments light high) or anode (low). |
| `digits` | `1` | 1, 2 or 4 digits sharing segment pins (dig1 .. digN select them), or clock: 4 with a colon between the middle two. |
| `color` | `red` | red, green, yellow, amber, blue or white. |
| `size` | `medium` | how tall the digits are drawn: small, medium, large, or a number of grid squares. Only the editor reads it. |

### til311

TIL311 hexadecimal display: a digit of LED dots with a latch and a decoder; strobe low lets d in, blank low shows it.

`Chip(name: "til311")`

* Inputs: `d` (4), `strobe` (1), `blank` (1), `dpl_n` (1), `dpr_n` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `size` | `medium` | how tall the digit is drawn: small, medium, large, or a number of grid squares. Only the editor reads it. |

### MAX7219

MAX7219 LED driver: eight 7-segment digits (common cathode) or 8 x 8 LEDs from three wires; dout goes on to the next one's din.

`Chip(name: "MAX7219")`

* Inputs: `din` (1), `clk` (1), `load` (1)
* Outputs: `dout` (1), `a` (1), `b` (1), `c` (1), `d` (1), `e` (1), `f` (1), `g` (1), `dp` (1), `dig0` (1), `dig1` (1), `dig2` (1), `dig3` (1), `dig4` (1), `dig5` (1), `dig6` (1), `dig7` (1)

### rgb_led

RGB LED: pins r, g and b light red, green and blue, which mix.

`Chip(name: "rgb_led")`

* Inputs: `r` (1), `g` (1), `b` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `common` | `cathode` | cathode (a color lights high) or anode (low). |

### led_matrix

Grid of LEDs: a bar graph or dot matrix, wired one bit per LED or scanned by row and column.

`Chip(name: "led_matrix")`

* Inputs: `in` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `cols` | `8` | LEDs across. |
| `rows` | `1` | LEDs down. |
| `wiring` | `direct` | direct (pin in: one bit per LED), scanned (row high and col low light an LED), crossed (both high), or rows or columns (a pin for each, one bit per LED). |
| `order` | `lsb` | lsb (bit 0 of each pin at the top or left) or msb (its top bit there). |
| `color` | `red` | red, green, yellow, amber, blue or white. |
| `size` | `medium` | how far apart the LEDs are drawn: small, medium, large, or a number of grid squares. Only the editor reads it. |

### char_lcd

HD44780 character LCD: parallel bus (8 or 4 bits) or a PCF8574 I2C backpack.

`Chip(name: "char_lcd")`

* Inputs: `rs` (1), `rw` (1), `e` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `cols` | `16` | characters across. |
| `rows` | `2` | lines of characters, 1 to 4. |
| `bus` | `parallel` | parallel (rs, rw, e, d) or i2c (scl, sda: needs a pull-up). |
| `address` | `0x27` | I2C address of the backpack. |
| `color` | `green` | green, blue, amber or white. |
| `inverted` | `no` | yes for a negative panel: lit characters on a dark background. One of `no`, `yes`. |

### oled

SSD1306 graphic OLED, like the 128x64 modules: I2C or 4-wire SPI.

`Chip(name: "oled")`

* Inputs: `scl` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `width` | `128` | pixels across, up to 128. |
| `height` | `64` | pixels down: 64, 32 or 16. |
| `bus` | `i2c` | i2c (scl, sda: needs a pull-up) or spi (cs, dc, sck, mosi). |
| `address` | `0x3C` | I2C address. |
| `color` | `white` | white, blue, yellow, or yellow_blue (top 16 rows yellow). |

### nokia_lcd

84x48 graphic LCD with a PCD8544 (Nokia 5110 / 3310) on its serial bus.

`Chip(name: "nokia_lcd")`

* Inputs: `sce` (1), `dc` (1), `sclk` (1), `sdin` (1), `res` (1)

### 9368

Hexadecimal to 7-segment latch / decoder / driver, 0 to F, for common cathode digits.

`Chip(name: "9368")`

* Inputs: `A1` (1), `A2` (1), `~LE` (1), `~RBI` (1), `A3` (1), `A0` (1)
* Outputs: `e` (1), `d` (1), `c` (1), `b` (1), `a` (1), `g` (1), `f` (1)
* Both ways: `~RBO` (1)

## Input devices

### serial

Serial port to the host: rx from the circuit, tx to it; a terminal window, or telnet to a TCP port.

`Chip(name: "serial")`

* Inputs: `rx` (1)
* Outputs: `tx` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `baud` | `9600` | bits per second, or auto: goes by what arrives. One of `auto`, `300`, `600`, `1200`, `2400`, `4800`, `9600`, `19200`, `38400`, `57600`, `115200`. |
| `format` | `8N1` | data bits (5-8), parity (N, E, O), stop bits (1, 2). |
| `tcp` | none | a TCP port to listen on (on this computer only) for telnet; empty for none. |
| `color` | `plain` | the terminal's text: green, amber or white on black, or plain for the window's own colors. |

### midi_in

MIDI keyboard into the circuit's MIDI in (31250 baud): play it in its window.

`Chip(name: "midi_in")`

* Outputs: `out` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `channel` | `1` | MIDI channel, 1 to 16. |

### mouse

Mouse: quadrature (Amiga, Atari ST, Macintosh) or Microsoft serial; move it in its window.

`Chip(name: "mouse")`

* Outputs: `xa` (1), `xb` (1), `ya` (1), `yb` (1), `left` (1), `right` (1), `middle` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `protocol` | `quadrature` | quadrature (xa, xb, ya, yb and buttons) or serial (tx, 1200 baud 7N1). |

### keypad

Keypad: a grid of push buttons, as on trainer boards, wired as a matrix to scan or through an encoder; press its keys with the pointer.

`Chip(name: "keypad")`

* Inputs: `row` (4)
* Outputs: `col` (3)

| Parameter | Default | What it sets |
|---|---|---|
| `cols` | `3` | keys across. |
| `rows` | `4` | keys down. |
| `labels` | none | the keys' labels, separated by spaces, row by row from the top left. Left out: a telephone's for 3 by 4 and 4 by 4 (with A to D), else hex digits; with codes=labels, hex digits, a 4 by 4 laid out as a trainer's (0 at the bottom left). |
| `wiring` | `matrix` | matrix (a held key joins row to col; scan the rows, read the columns, which float otherwise) or encoded (code: the last key; pressed: 1 while one is held). |
| `codes` | `place` | encoded, the code each key gives: place (counting from 0 at the top left) or labels (each label read as a hex number). |
| `size` | `medium` | how big the keys are drawn: small, medium, large, or a number of grid squares. Only the editor reads it. |
| `typing` | `0` | 1: a computer's keyboard, which typing into a monitor window works. A label's first character is the key, its second the key with SHIFT; ENTER, SPACE, DEL, BREAK (Escape) and SHIFT are those keys, and SPACE/BREAK is BREAK with SHIFT. One of `0`, `1`. |

### joystick

Joystick or controller: Atari-style digital, analog, NES or SNES; play it in its window.

`Chip(name: "joystick")`

* Outputs: `up` (1), `down` (1), `left` (1), `right` (1), `fire` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `kind` | `digital` | digital (switches pull low), digital_high, analog (8-bit x, y), nes or snes. |

### keyboard

ASCII keyboard: data and a strobe, taken with ack; type into a monitor window.

`Chip(name: "keyboard")`

* Inputs: `ack` (1)
* Outputs: `data` (8), `strobe` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `upper` | `0` | 1: letters as capitals. One of `0`, `1`. |
| `bit7` | `0` | 1: bit 7 set on every code. One of `0`, `1`. |

## Interfaces

### 6520

6520 PIA: two 8-bit ports, each with two handshake / interrupt lines.

`Chip(name: "6520")`

* Inputs: `e` (1), `cs0` (1), `cs1` (1), `cs2_n` (1), `rs` (2), `rw` (1), `ca1` (1), `cb1` (1), `res_n` (1)
* Outputs: `irqa_n` (1), `irqb_n` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8), `ca2` (1), `cb2` (1)

### 6821

6821 PIA: the 6800 bus's two-port interface, the same as the 6520.

`Chip(name: "6821")`

* Inputs: `e` (1), `cs0` (1), `cs1` (1), `cs2_n` (1), `rs` (2), `rw` (1), `ca1` (1), `cb1` (1), `res_n` (1)
* Outputs: `irqa_n` (1), `irqb_n` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8), `ca2` (1), `cb2` (1)

### 6522

6522 VIA: two 8-bit ports with handshake lines, two timers and a shift register.

`Chip(name: "6522")`

* Inputs: `phi2` (1), `cs1` (1), `cs2_n` (1), `rs` (4), `rw` (1), `ca1` (1), `res_n` (1)
* Outputs: `irq_n` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8), `ca2` (1), `cb1` (1), `cb2` (1)

### W65C22

WDC W65C22S VIA: the 6522 with a push-pull irq_n output.

`Chip(name: "W65C22")`

* Inputs: `phi2` (1), `cs1` (1), `cs2_n` (1), `rs` (4), `rw` (1), `ca1` (1), `res_n` (1)
* Outputs: `irq_n` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8), `ca2` (1), `cb1` (1), `cb2` (1)

### 6532

6532 RIOT: 128 bytes of RAM, two 8-bit ports, an interval timer and a PA7 edge interrupt.

`Chip(name: "6532")`

* Inputs: `phi2` (1), `cs1` (1), `cs2_n` (1), `rs_n` (1), `rw` (1), `a` (7), `res_n` (1)
* Outputs: `irq_n` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8)

### 8255

8255 PPI: three 8-bit ports for an 8080 or Z80 bus, plain or with handshakes and interrupts.

`Chip(name: "8255")`

* Inputs: `a` (2), `cs_n` (1), `rd_n` (1), `wr_n` (1), `reset` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8), `pc` (8)

### 8253

8253 PIT: three 16-bit counters with six modes, for timing, dividing and tones.

`Chip(name: "8253")`

* Inputs: `a` (2), `cs_n` (1), `rd_n` (1), `wr_n` (1), `clk0` (1), `clk1` (1), `clk2` (1), `gate0` (1), `gate1` (1), `gate2` (1)
* Outputs: `out0` (1), `out1` (1), `out2` (1)
* Both ways: `d` (8)

### 8254

8254 PIT: the 8253 with a command to read back counts and states.

`Chip(name: "8254")`

* Inputs: `a` (2), `cs_n` (1), `rd_n` (1), `wr_n` (1), `clk0` (1), `clk1` (1), `clk2` (1), `gate0` (1), `gate1` (1), `gate2` (1)
* Outputs: `out0` (1), `out1` (1), `out2` (1)
* Both ways: `d` (8)

### Z80CTC

Zilog Z80 CTC: four 8-bit counters and timers with vectored interrupts.

`Chip(name: "Z80CTC")`

* Inputs: `cs` (2), `ce_n` (1), `m1_n` (1), `iorq_n` (1), `rd_n` (1), `clk` (1), `reset_n` (1), `iei` (1), `trg0` (1), `trg1` (1), `trg2` (1), `trg3` (1)
* Outputs: `ieo` (1), `int_n` (1), `zc0` (1), `zc1` (1), `zc2` (1)
* Both ways: `d` (8)

### Z80PIO

Zilog Z80 PIO: two 8-bit ports with handshakes and vectored interrupts.

`Chip(name: "Z80PIO")`

* Inputs: `ba` (1), `cd` (1), `ce_n` (1), `m1_n` (1), `iorq_n` (1), `rd_n` (1), `clk` (1), `iei` (1), `astb_n` (1), `bstb_n` (1)
* Outputs: `ieo` (1), `int_n` (1), `ardy` (1), `brdy` (1)
* Both ways: `d` (8), `pa` (8), `pb` (8)

### DS1307

DS1307 clock and calendar with 56 bytes of RAM, on an I2C bus; pull-ups on scl, sda and sqw.

`Chip(name: "DS1307")`

* Inputs: `scl` (1)
* Outputs: `sqw` (1)
* Both ways: `sda` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `time` | none | the time as the simulation starts, like 2026-12-31 23:59:00; left out, it stands still until it is set. |

### 1861

RCA CDP1861 Pixie video for the 1802: 64 x 128 pixels by DMA, with composite sync and video for an ntsc monitor.

`Chip(name: "1861")`

* Inputs: `clk` (1), `tpa` (1), `tpb` (1), `sc` (2), `di` (8), `disp_on` (1), `disp_off` (1), `reset_n` (1)
* Outputs: `dmao_n` (1), `int_n` (1), `efx_n` (1), `comp_sync_n` (1), `video` (1), `clear_n` (1)

### 6845

MC6845 CRTC: character display timing; ma / ra address the screen RAM and character ROM.

`Chip(name: "6845")`

* Inputs: `clk` (1), `e` (1), `cs_n` (1), `rs` (1), `rw` (1), `res_n` (1)
* Outputs: `ma` (14), `ra` (5), `de` (1), `hsync` (1), `vsync` (1), `cursor` (1)
* Both ways: `d` (8)

### 6545

6545 CRTC: the 6845 with a programmable vsync width and a status register.

`Chip(name: "6545")`

* Inputs: `clk` (1), `e` (1), `cs_n` (1), `rs` (1), `rw` (1), `res_n` (1)
* Outputs: `ma` (14), `ra` (5), `de` (1), `hsync` (1), `vsync` (1), `cursor` (1)
* Both ways: `d` (8)

### 6850

6850 ACIA: serial interface for 6800 / 6502 buses; txd and rxd to a serial part.

`Chip(name: "6850")`

* Inputs: `rs` (1), `rw` (1), `rxd` (1), `cts_n` (1), `e` (1), `cs0` (1), `cs1` (1), `cs2_n` (1), `dcd_n` (1)
* Outputs: `irq_n` (1), `txd` (1), `rts_n` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `clock` | `1.8432MHz` | the TxC / RxC clock, divided by 1, 16 or 64 for the baud rate. |

### 6551

6551 ACIA: serial interface with its own baud rate generator; txd and rxd to a serial part.

`Chip(name: "6551")`

* Inputs: `rs` (2), `rw` (1), `rxd` (1), `cts_n` (1), `phi2` (1), `cs0` (1), `cs1_n` (1), `dsr_n` (1), `dcd_n` (1)
* Outputs: `irq_n` (1), `txd` (1), `rts_n` (1), `dtr_n` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `xtal` | `1.8432MHz` | crystal frequency. |

### W65C51

WDC W65C51N ACIA: a 6551 whose TDRE always reads 1, so software waits a character time between bytes.

`Chip(name: "W65C51")`

* Inputs: `rs` (2), `rw` (1), `rxd` (1), `cts_n` (1), `phi2` (1), `cs0` (1), `cs1_n` (1), `dsr_n` (1), `dcd_n` (1)
* Outputs: `irq_n` (1), `txd` (1), `rts_n` (1), `dtr_n` (1)
* Both ways: `d` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `xtal` | `1.8432MHz` | crystal frequency. |

### 88-DCDD

MITS floppy disk controller of the Altair 8800, for up to 16 FD-400 drives.

`Chip(name: "88-DCDD")`

* Inputs: `rs` (2), `rw` (1), `e` (1), `cs` (1), `inte` (1), `from_drives` (4)
* Outputs: `int_n` (1), `to_drives` (10)
* Both ways: `d` (8)

### i4003

Intel 4003 shift register: 10 bits, serial in, parallel and serial out, to widen the 4004's ports.

`Chip(name: "i4003")`

* Inputs: `cp` (1), `data_in` (1), `e` (1)
* Outputs: `q` (10), `serial_out` (1)

## Sound

### midi_out

MIDI instrument: plays what the circuit sends on its MIDI out (31250 baud) with a simple synthesizer.

`Chip(name: "midi_out")`

* Inputs: `in` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `volume` | `0.5` | 0 to 1. |

### sn76489

SN76489 sound generator: three tones and noise, each with an attenuator; aout goes to a speaker with 10 bits, and ready needs a pull-up.

`Chip(name: "sn76489")`

* Inputs: `d` (8), `clk` (1), `we_n` (1), `ce_n` (1)
* Outputs: `ready` (1), `aout` (10)

| Parameter | Default | What it sets |
|---|---|---|
| `noise` | `ti` | ti (the SN76489) or sega (the one inside Sega's consoles, whose noise differs). |
| `divider` | `16` | clock pulses to a step of its counters: 16 (up to 4 MHz), or 2 for an SN76494, the same chip for an eighth of the clock, which is quicker to simulate. |

### ay-3-8910

AY-3-8910 sound generator: three tones, noise, an envelope and two 8-bit ports; its sound goes to a speaker with 10 bits.

`Chip(name: "ay-3-8910")`

* Inputs: `bdir` (1), `bc1` (1), `a8` (1), `reset_n` (1), `clk` (1), `bc2` (1), `a9_n` (1)
* Outputs: `aout` (10)
* Both ways: `da` (8), `ioa` (8), `iob` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `output` | `mixed` | mixed (aout, 10 bits, the sum of the channels) or separate (a, b and c, 8 bits each). |

### ay-3-8912

AY-3-8912 sound generator: an AY-3-8910 with one port; its sound goes to a speaker with 10 bits.

`Chip(name: "ay-3-8912")`

* Inputs: `bdir` (1), `bc1` (1), `a8` (1), `reset_n` (1), `clk` (1), `bc2` (1)
* Outputs: `aout` (10)
* Both ways: `da` (8), `ioa` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `output` | `mixed` | mixed (aout, 10 bits, the sum of the channels) or separate (a, b and c, 8 bits each). |

### ay-3-8913

AY-3-8913 sound generator: an AY-3-8910 without ports, and with a chip select; its sound goes to a speaker with 10 bits.

`Chip(name: "ay-3-8913")`

* Inputs: `bdir` (1), `bc1` (1), `a8` (1), `reset_n` (1), `clk` (1), `a9_n` (1), `cs_n` (1)
* Outputs: `aout` (10)
* Both ways: `da` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `output` | `mixed` | mixed (aout, 10 bits, the sum of the channels) or separate (a, b and c, 8 bits each). |

### ym2149

YM2149 sound generator: an AY-3-8910 with a finer envelope, whose sel_n low halves the clock; its sound goes to a speaker with 10 bits.

`Chip(name: "ym2149")`

* Inputs: `bdir` (1), `bc1` (1), `a8` (1), `reset_n` (1), `clk` (1), `bc2` (1), `a9_n` (1), `sel_n` (1)
* Outputs: `aout` (10)
* Both ways: `da` (8), `ioa` (8), `iob` (8)

| Parameter | Default | What it sets |
|---|---|---|
| `output` | `mixed` | mixed (aout, 10 bits, the sum of the channels) or separate (a, b and c, 8 bits each). |

### speaker

Speaker: plays its input's changes as sound, timed by the simulation.

`Chip(name: "speaker")`

* Inputs: `in` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `bits` | `1` | input width: 1 for on / off, more for a DAC. |
| `volume` | `0.5` | 0 to 1. |

### cassette

Cassette deck: plays a WAV file as a digital signal and records one; what is recorded is kept beside the file.

`Chip(name: "cassette")`

* Inputs: `in` (1), `motor` (1)
* Outputs: `out` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `image` | none | WAV file on the tape, relative to the circuit; left out, a blank tape. |
| `minutes` | `30` | how long the tape is, if the sound is not longer. One of `5`, `15`, `30`, `45`, `60`. |
| `motor` | `manual` | manual: the tape turns while a button is down; remote: and the motor pin is high. |
| `button` | `stop` | the button that is down at the start. One of `stop`, `play`, `record`. |

## Timers

### 555

Timer: oscillator, one-shot or latch, timed by R and C.

`Chip(name: "555")`

* Inputs: `TRIG` (1), `~RESET` (1), `THRES` (1)
* Outputs: `OUT` (1), `DIS` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `mode` | `astable` | astable (oscillator), monostable (one pulse) or bistable (latch). |
| `r1` | `1k` | R1 in ohms, e.g. 4k7 (astable: VCC to DIS; monostable: R). |
| `r2` | `10k` | R2 in ohms (astable: DIS to THRES). |
| `c` | `10n` | timing capacitor, e.g. 100n or 1u. |
| `frequency` | none | astable: set the frequency directly instead of R and C. |
| `duty` | `50%` | with frequency: the time high, as a share of the period. |
| `cv` | none | control voltage as a share of the supply (open: 2/3). |
| `tolerance` | `0%` | random spread of each interval, e.g. 5%. |
| `seed` | `1` | seed for the tolerance, so runs repeat. |

### 556

Dual timer: two 555s in one package.

`Chip(name: "556")`

* Inputs: `1TRIG` (1), `~1RESET` (1), `1THRES` (1), `2TRIG` (1), `~2RESET` (1), `2THRES` (1)
* Outputs: `1OUT` (1), `1DIS` (1), `2OUT` (1), `2DIS` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `mode` | `astable` | timer 1: astable, monostable or bistable. |
| `r1` | `1k` | timer 1: R1 in ohms. |
| `r2` | `10k` | timer 1: R2 in ohms. |
| `c` | `10n` | timer 1: timing capacitor. |
| `frequency` | none | timer 1: frequency instead of R and C. |
| `duty` | `50%` | timer 1: share of the period high. |
| `cv` | none | timer 1: control voltage (open: 2/3). |
| `mode_2` | `astable` | timer 2: astable, monostable or bistable. |
| `r1_2` | `1k` | timer 2: R1 in ohms. |
| `r2_2` | `10k` | timer 2: R2 in ohms. |
| `c_2` | `10n` | timer 2: timing capacitor. |
| `frequency_2` | none | timer 2: frequency instead of R and C. |
| `duty_2` | `50%` | timer 2: share of the period high. |
| `cv_2` | none | timer 2: control voltage (open: 2/3). |
| `tolerance` | `0%` | random spread of each interval, e.g. 5%. |
| `seed` | `1` | seed for the tolerance, so runs repeat. |

### 74123

Dual retriggerable one-shot with clear: pulses of 0.45 r c.

`Chip(name: "74123")`

* Inputs: `1A` (1), `1B` (1), `~1CLR` (1), `2A` (1), `2B` (1), `~2CLR` (1)
* Outputs: `1Q` (1), `~1Q` (1), `2Q` (1), `~2Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `r` | `10k` | resistor of the first, in ohms. |
| `c` | `100n` | capacitor of the first, in farads. |
| `r_2` | `10k` | resistor of the second. |
| `c_2` | `100n` | capacitor of the second. |

## Am2900 family

### am2901

Am2901 microprocessor slice: 4 bits, sixteen registers and Q, an ALU of eight functions and shifters, to join side by side.

`Chip(name: "am2901")`

* Inputs: `a` (4), `b` (4), `i` (9), `d` (4), `cn` (1), `oe_n` (1), `cp` (1)
* Outputs: `y` (4), `f3` (1), `f_zero` (1), `cn4` (1), `ovr` (1), `p_n` (1), `g_n` (1)
* Both ways: `ram0` (1), `ram3` (1), `q0` (1), `q3` (1)

### am2903

Am2903 microprocessor slice: 4 bits, sixteen registers and Q, an ALU of sixteen functions, and special ones that multiply, divide and normalize.

`Chip(name: "am2903")`

* Inputs: `a` (4), `b` (4), `i` (9), `da` (4), `cn` (1), `ien_n` (1), `we_n` (1), `ea_n` (1), `oeb_n` (1), `oey_n` (1), `lss_n` (1), `cp` (1)
* Outputs: `cn4` (1), `g_n` (1), `p_n` (1)
* Both ways: `db` (4), `y` (4), `z` (1), `write_n` (1), `sio0` (1), `sio3` (1), `qio0` (1), `qio3` (1)

### am2904

Am2904 status and shift control unit: two registers for the flags of microprocessor slices, the test of a condition, the carry in, and what their shifters take in.

`Chip(name: "am2904")`

* Inputs: `i` (13), `iz` (1), `ic` (1), `in` (1), `iovr` (1), `ceu_n` (1), `cem_n` (1), `ez_n` (1), `ec_n` (1), `en_n` (1), `eovr_n` (1), `cx` (1), `oey_n` (1), `oect_n` (1), `se_n` (1), `cp` (1)
* Outputs: `ct` (1), `c0` (1)
* Both ways: `y` (4), `sio0` (1), `sion` (1), `qio0` (1), `qion` (1)

### am2909

Am2909 microprogram sequencer slice: 4 bits of the next address, from a counter, a register, a stack of four words or outside.

`Chip(name: "am2909")`

* Inputs: `s` (2), `fe_n` (1), `pup` (1), `re_n` (1), `d` (4), `zero_n` (1), `oe_n` (1), `cn` (1), `cp` (1), `r` (4), `or` (4)
* Outputs: `y` (4), `cn4` (1)

### am2910

Am2910 microprogram controller: the next address, 12 bits, by sixteen instructions for jumps, subroutines and loops.

`Chip(name: "am2910")`

* Inputs: `i` (4), `cc_n` (1), `ccen_n` (1), `rld_n` (1), `ci` (1), `oe_n` (1), `cp` (1), `d` (12)
* Outputs: `y` (12), `full_n` (1), `pl_n` (1), `map_n` (1), `vect_n` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `stack` | `9` | words on the stack: 9 on the Am2910A, 5 on the Am2910. |

### am2914

Am2914 interrupt controller: the highest of eight requests that is not masked, as a number, if it is no lower than a level that rises as interrupts are taken; chips side by side take more requests.

`Chip(name: "am2914")`

* Inputs: `p_n` (8), `lb` (1), `i` (4), `ie_n` (1), `id_n` (1), `gar_n` (1), `ge_n` (1), `cp` (1)
* Outputs: `v` (3), `ir_n` (1), `rd_n` (1), `pd` (1), `gas_n` (1), `gs_n` (1), `so_n` (1)
* Both ways: `m` (8), `s` (3)

### am2911

Am2911 microprogram sequencer slice: the Am2909 without its OR inputs, and with one input for its register and the address from outside.

`Chip(name: "am2911")`

* Inputs: `s` (2), `fe_n` (1), `pup` (1), `re_n` (1), `d` (4), `zero_n` (1), `oe_n` (1), `cn` (1), `cp` (1)
* Outputs: `y` (4), `cn4` (1)

### am29705

Am29705 register file: sixteen words of 4 bits, read at two addresses at once and written at one of them, for an Am2903 with more registers.

`Chip(name: "am29705")`

* Inputs: `a` (4), `b` (4), `d` (4), `we1_n` (1), `we2_n` (1), `le` (1), `alo_n` (1), `oea_n` (1), `oeb_n` (1)
* Outputs: `ya` (4), `yb` (4)

### am2902

Look-ahead carry generator for four ALU slices.

`Chip(name: "am2902")`

* Inputs: `~G1` (1), `~P1` (1), `~G0` (1), `~P0` (1), `~G3` (1), `~P3` (1), `Cn` (1), `~G2` (1), `~P2` (1)
* Outputs: `~P` (1), `Cn+z` (1), `~G` (1), `Cn+y` (1), `Cn+x` (1)

### am2918

Quad D register with standard and three-state outputs.

`Chip(name: "am2918")`

* Inputs: `D0` (1), `D1` (1), `~OE` (1), `CP` (1), `D2` (1), `D3` (1)
* Outputs: `Q0` (1), `Y0` (1), `Q1` (1), `Y1` (1), `Y2` (1), `Q2` (1), `Y3` (1), `Q3` (1)

### am2920

Octal D register with clear, clock enable and three-state outputs.

`Chip(name: "am2920")`

* Inputs: `~CLR` (1), `D0` (1), `D1` (1), `D2` (1), `D3` (1), `CP` (1), `D4` (1), `D5` (1), `D6` (1), `D7` (1), `~OE` (1), `~E` (1)
* Outputs: `Y0` (1), `Y1` (1), `Y2` (1), `Y3` (1), `Y4` (1), `Y5` (1), `Y6` (1), `Y7` (1)

### am2921

One-of-eight decoder with three-state outputs of either polarity.

`Chip(name: "am2921")`

* Inputs: `~OE1` (1), `~OE2` (1), `A` (1), `B` (1), `POL` (1), `E4` (1), `E3` (1), `~E2` (1), `~E1` (1), `C` (1)
* Outputs: `Y2` (1), `Y1` (1), `Y0` (1), `Y5` (1), `Y6` (1), `Y7` (1), `Y4` (1), `Y3` (1)

### am2922

Eight-input multiplexer with a register for its select and polarity.

`Chip(name: "am2922")`

* Inputs: `D0` (1), `~ME` (1), `~RE` (1), `A` (1), `C` (1), `B` (1), `CP` (1), `~CLR` (1), `POL` (1), `D7` (1), `D6` (1), `D5` (1), `D4` (1), `~OE` (1), `D3` (1), `D2` (1), `D1` (1)
* Outputs: `Y` (1)

## 7400 series

### 7400

Quad 2-input NAND gate.

`Chip(name: "7400")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7402

Quad 2-input NOR gate.

`Chip(name: "7402")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7403

Quad 2-input NAND gate, open-collector outputs.

`Chip(name: "7403")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7404

Hex inverter.

`Chip(name: "7404")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7405

Hex inverter, open-collector outputs.

`Chip(name: "7405")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7406

Hex inverter buffer / driver, open-collector high-voltage outputs.

`Chip(name: "7406")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7407

Hex buffer / driver, open-collector high-voltage outputs.

`Chip(name: "7407")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7408

Quad 2-input AND gate.

`Chip(name: "7408")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7409

Quad 2-input AND gate, open-collector outputs.

`Chip(name: "7409")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7410

Triple 3-input NAND gate.

`Chip(name: "7410")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `2C` (1), `3A` (1), `3B` (1), `3C` (1), `1C` (1)
* Outputs: `2Y` (1), `3Y` (1), `1Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7411

Triple 3-input AND gate.

`Chip(name: "7411")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `2C` (1), `3A` (1), `3B` (1), `3C` (1), `1C` (1)
* Outputs: `2Y` (1), `3Y` (1), `1Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7414

Hex Schmitt-trigger inverter.

`Chip(name: "7414")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7420

Dual 4-input NAND gate.

`Chip(name: "7420")`

* Inputs: `1A` (1), `1B` (1), `1C` (1), `1D` (1), `2A` (1), `2B` (1), `2C` (1), `2D` (1)
* Outputs: `1Y` (1), `2Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7421

Dual 4-input AND gate.

`Chip(name: "7421")`

* Inputs: `1A` (1), `1B` (1), `1C` (1), `1D` (1), `2A` (1), `2B` (1), `2C` (1), `2D` (1)
* Outputs: `1Y` (1), `2Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7427

Triple 3-input NOR gate.

`Chip(name: "7427")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `2C` (1), `3A` (1), `3B` (1), `3C` (1), `1C` (1)
* Outputs: `2Y` (1), `3Y` (1), `1Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7430

8-input NAND gate.

`Chip(name: "7430")`

* Inputs: `A` (1), `B` (1), `C` (1), `D` (1), `E` (1), `F` (1), `G` (1), `H` (1)
* Outputs: `Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7432

Quad 2-input OR gate.

`Chip(name: "7432")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7447

BCD to 7-segment decoder / driver, open-collector active-low outputs; ~BI is also the ripple blanking output.

`Chip(name: "7447")`

* Inputs: `B` (1), `C` (1), `~LT` (1), `~RBI` (1), `D` (1), `A` (1)
* Outputs: `e` (1), `d` (1), `c` (1), `b` (1), `a` (1), `g` (1), `f` (1)
* Both ways: `~BI` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7448

BCD to 7-segment decoder, active-high outputs; ~BI is also the ripple blanking output.

`Chip(name: "7448")`

* Inputs: `B` (1), `C` (1), `~LT` (1), `~RBI` (1), `D` (1), `A` (1)
* Outputs: `e` (1), `d` (1), `c` (1), `b` (1), `a` (1), `g` (1), `f` (1)
* Both ways: `~BI` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7474

Dual D flip-flop with preset and clear, rising edge.

`Chip(name: "7474")`

* Inputs: `~1CLR` (1), `1D` (1), `1CLK` (1), `~1PRE` (1), `~2PRE` (1), `2CLK` (1), `2D` (1), `~2CLR` (1)
* Outputs: `1Q` (1), `~1Q` (1), `~2Q` (1), `2Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7476

Dual J-K flip-flop with preset and clear, falling edge.

`Chip(name: "7476")`

* Inputs: `1CLK` (1), `~1PRE` (1), `~1CLR` (1), `1J` (1), `2CLK` (1), `~2PRE` (1), `~2CLR` (1), `2J` (1), `2K` (1), `1K` (1)
* Outputs: `~2Q` (1), `2Q` (1), `~1Q` (1), `1Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7483

4-bit binary full adder with fast carry.

`Chip(name: "7483")`

* Inputs: `A4` (1), `A3` (1), `B3` (1), `B2` (1), `A2` (1), `A1` (1), `B1` (1), `C0` (1), `B4` (1)
* Outputs: `S3` (1), `S2` (1), `S1` (1), `C4` (1), `S4` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7485

4-bit magnitude comparator.

`Chip(name: "7485")`

* Inputs: `B3` (1), `A<Bi` (1), `A=Bi` (1), `A>Bi` (1), `B0` (1), `A0` (1), `B1` (1), `A1` (1), `A2` (1), `B2` (1), `A3` (1)
* Outputs: `A>Bo` (1), `A=Bo` (1), `A<Bo` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7486

Quad 2-input XOR gate.

`Chip(name: "7486")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7490

Decade ripple counter (divide by 2 and divide by 5).

`Chip(name: "7490")`

* Inputs: `CKB` (1), `R0(1)` (1), `R0(2)` (1), `R9(1)` (1), `R9(2)` (1), `CKA` (1)
* Outputs: `QC` (1), `QB` (1), `QD` (1), `QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 7493

4-bit binary ripple counter (divide by 2 and divide by 8).

`Chip(name: "7493")`

* Inputs: `CKB` (1), `R0(1)` (1), `R0(2)` (1), `CKA` (1)
* Outputs: `QC` (1), `QB` (1), `QD` (1), `QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74107

Dual J-K flip-flop with clear, falling edge.

`Chip(name: "74107")`

* Inputs: `1J` (1), `1K` (1), `2J` (1), `2CLK` (1), `~2CLR` (1), `2K` (1), `1CLK` (1), `~1CLR` (1)
* Outputs: `~1Q` (1), `1Q` (1), `2Q` (1), `~2Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74112

Dual J-K flip-flop with preset and clear, falling edge.

`Chip(name: "74112")`

* Inputs: `1CLK` (1), `1K` (1), `1J` (1), `~1PRE` (1), `~2PRE` (1), `2J` (1), `2K` (1), `2CLK` (1), `~2CLR` (1), `~1CLR` (1)
* Outputs: `1Q` (1), `~1Q` (1), `~2Q` (1), `2Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74125

Quad tri-state buffer, active-low enables.

`Chip(name: "74125")`

* Inputs: `~1OE` (1), `1A` (1), `~2OE` (1), `2A` (1), `3A` (1), `~3OE` (1), `4A` (1), `~4OE` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74126

Quad tri-state buffer, active-high enables.

`Chip(name: "74126")`

* Inputs: `1OE` (1), `1A` (1), `2OE` (1), `2A` (1), `3A` (1), `3OE` (1), `4A` (1), `4OE` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74132

Quad 2-input NAND Schmitt trigger.

`Chip(name: "74132")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74138

3-to-8 line decoder / demultiplexer, active-low outputs.

`Chip(name: "74138")`

* Inputs: `A` (1), `B` (1), `C` (1), `~G2A` (1), `~G2B` (1), `G1` (1)
* Outputs: `~Y7` (1), `~Y6` (1), `~Y5` (1), `~Y4` (1), `~Y3` (1), `~Y2` (1), `~Y1` (1), `~Y0` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74139

Dual 2-to-4 line decoder / demultiplexer, active-low outputs.

`Chip(name: "74139")`

* Inputs: `~1G` (1), `1A` (1), `1B` (1), `2B` (1), `2A` (1), `~2G` (1)
* Outputs: `~1Y0` (1), `~1Y1` (1), `~1Y2` (1), `~1Y3` (1), `~2Y3` (1), `~2Y2` (1), `~2Y1` (1), `~2Y0` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74148

8-to-3 line priority encoder, active low.

`Chip(name: "74148")`

* Inputs: `~4` (1), `~5` (1), `~6` (1), `~7` (1), `~EI` (1), `~0` (1), `~1` (1), `~2` (1), `~3` (1)
* Outputs: `~A2` (1), `~A1` (1), `~A0` (1), `~GS` (1), `~EO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74151

8-to-1 data selector / multiplexer.

`Chip(name: "74151")`

* Inputs: `D3` (1), `D2` (1), `D1` (1), `D0` (1), `~G` (1), `C` (1), `B` (1), `A` (1), `D7` (1), `D6` (1), `D5` (1), `D4` (1)
* Outputs: `Y` (1), `W` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74153

Dual 4-to-1 data selector / multiplexer.

`Chip(name: "74153")`

* Inputs: `~1G` (1), `B` (1), `1C3` (1), `1C2` (1), `1C1` (1), `1C0` (1), `2C0` (1), `2C1` (1), `2C2` (1), `2C3` (1), `A` (1), `~2G` (1)
* Outputs: `1Y` (1), `2Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74154

4-to-16 line decoder / demultiplexer, active-low outputs.

`Chip(name: "74154")`

* Inputs: `~G1` (1), `~G2` (1), `D` (1), `C` (1), `B` (1), `A` (1)
* Outputs: `~Y0` (1), `~Y1` (1), `~Y2` (1), `~Y3` (1), `~Y4` (1), `~Y5` (1), `~Y6` (1), `~Y7` (1), `~Y8` (1), `~Y9` (1), `~Y10` (1), `~Y11` (1), `~Y12` (1), `~Y13` (1), `~Y14` (1), `~Y15` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74157

Quad 2-to-1 data selector / multiplexer.

`Chip(name: "74157")`

* Inputs: `S` (1), `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3B` (1), `3A` (1), `4B` (1), `4A` (1), `~G` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74158

Quad 2-to-1 data selector / multiplexer, inverting outputs.

`Chip(name: "74158")`

* Inputs: `S` (1), `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3B` (1), `3A` (1), `4B` (1), `4A` (1), `~G` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74160

Synchronous decade counter, asynchronous clear.

`Chip(name: "74160")`

* Inputs: `~CLR` (1), `CLK` (1), `A` (1), `B` (1), `C` (1), `D` (1), `ENP` (1), `~LOAD` (1), `ENT` (1)
* Outputs: `QD` (1), `QC` (1), `QB` (1), `QA` (1), `RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74161

Synchronous 4-bit binary counter, asynchronous clear.

`Chip(name: "74161")`

* Inputs: `~CLR` (1), `CLK` (1), `A` (1), `B` (1), `C` (1), `D` (1), `ENP` (1), `~LOAD` (1), `ENT` (1)
* Outputs: `QD` (1), `QC` (1), `QB` (1), `QA` (1), `RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74162

Synchronous decade counter, synchronous clear.

`Chip(name: "74162")`

* Inputs: `~CLR` (1), `CLK` (1), `A` (1), `B` (1), `C` (1), `D` (1), `ENP` (1), `~LOAD` (1), `ENT` (1)
* Outputs: `QD` (1), `QC` (1), `QB` (1), `QA` (1), `RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74163

Synchronous 4-bit binary counter, synchronous clear.

`Chip(name: "74163")`

* Inputs: `~CLR` (1), `CLK` (1), `A` (1), `B` (1), `C` (1), `D` (1), `ENP` (1), `~LOAD` (1), `ENT` (1)
* Outputs: `QD` (1), `QC` (1), `QB` (1), `QA` (1), `RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74164

8-bit serial-in, parallel-out shift register.

`Chip(name: "74164")`

* Inputs: `A` (1), `B` (1), `CLK` (1), `~CLR` (1)
* Outputs: `QA` (1), `QB` (1), `QC` (1), `QD` (1), `QE` (1), `QF` (1), `QG` (1), `QH` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74165

8-bit parallel-in, serial-out shift register.

`Chip(name: "74165")`

* Inputs: `SH/~LD` (1), `CLK` (1), `E` (1), `F` (1), `G` (1), `H` (1), `SER` (1), `A` (1), `B` (1), `C` (1), `D` (1), `CLKINH` (1)
* Outputs: `~QH` (1), `QH` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74173

4-bit D register with tri-state outputs.

`Chip(name: "74173")`

* Inputs: `~M` (1), `~N` (1), `CLK` (1), `~G1` (1), `~G2` (1), `4D` (1), `3D` (1), `2D` (1), `1D` (1), `CLR` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74174

Hex D flip-flop with clear.

`Chip(name: "74174")`

* Inputs: `~CLR` (1), `1D` (1), `2D` (1), `3D` (1), `CLK` (1), `4D` (1), `5D` (1), `6D` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1), `5Q` (1), `6Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74175

Quad D flip-flop with clear, true and complement outputs.

`Chip(name: "74175")`

* Inputs: `~CLR` (1), `1D` (1), `2D` (1), `CLK` (1), `3D` (1), `4D` (1)
* Outputs: `1Q` (1), `~1Q` (1), `~2Q` (1), `2Q` (1), `3Q` (1), `~3Q` (1), `~4Q` (1), `4Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74181

4-bit arithmetic logic unit (active-high data).

`Chip(name: "74181")`

* Inputs: `B0` (1), `A0` (1), `S3` (1), `S2` (1), `S1` (1), `S0` (1), `Cn` (1), `M` (1), `B3` (1), `A3` (1), `B2` (1), `A2` (1), `B1` (1), `A1` (1)
* Outputs: `F0` (1), `F1` (1), `F2` (1), `F3` (1), `A=B` (1), `~P` (1), `Cn+4` (1), `~G` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74189

64-bit (16 x 4) RAM with tri-state inverted outputs.

`Chip(name: "74189")`

* Inputs: `A0` (1), `~CS` (1), `~WE` (1), `D1` (1), `D2` (1), `D3` (1), `D4` (1), `A3` (1), `A2` (1), `A1` (1)
* Outputs: `~Q1` (1), `~Q2` (1), `~Q3` (1), `~Q4` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74190

Synchronous decade up / down counter, one clock and a direction.

`Chip(name: "74190")`

* Inputs: `B` (1), `~CTEN` (1), `D/~U` (1), `D` (1), `C` (1), `~LOAD` (1), `CLK` (1), `A` (1)
* Outputs: `QB` (1), `QA` (1), `QC` (1), `QD` (1), `MAX/MIN` (1), `~RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74191

Synchronous 4-bit binary up / down counter, one clock and a direction.

`Chip(name: "74191")`

* Inputs: `B` (1), `~CTEN` (1), `D/~U` (1), `D` (1), `C` (1), `~LOAD` (1), `CLK` (1), `A` (1)
* Outputs: `QB` (1), `QA` (1), `QC` (1), `QD` (1), `MAX/MIN` (1), `~RCO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74193

Synchronous 4-bit up / down binary counter, dual clock.

`Chip(name: "74193")`

* Inputs: `B` (1), `DOWN` (1), `UP` (1), `D` (1), `C` (1), `~LOAD` (1), `CLR` (1), `A` (1)
* Outputs: `QB` (1), `QA` (1), `QC` (1), `QD` (1), `~CO` (1), `~BO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74192

Synchronous decade up / down counter, dual clock.

`Chip(name: "74192")`

* Inputs: `B` (1), `DOWN` (1), `UP` (1), `D` (1), `C` (1), `~LOAD` (1), `CLR` (1), `A` (1)
* Outputs: `QB` (1), `QA` (1), `QC` (1), `QD` (1), `~CO` (1), `~BO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74194

4-bit bidirectional universal shift register.

`Chip(name: "74194")`

* Inputs: `~CLR` (1), `SR` (1), `A` (1), `B` (1), `C` (1), `D` (1), `SL` (1), `S0` (1), `S1` (1), `CLK` (1)
* Outputs: `QD` (1), `QC` (1), `QB` (1), `QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74238

3-to-8 line decoder / demultiplexer, active-high outputs.

`Chip(name: "74238")`

* Inputs: `A` (1), `B` (1), `C` (1), `~G2A` (1), `~G2B` (1), `G1` (1)
* Outputs: `Y7` (1), `Y6` (1), `Y5` (1), `Y4` (1), `Y3` (1), `Y2` (1), `Y1` (1), `Y0` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74240

Octal buffer / line driver, inverting tri-state outputs.

`Chip(name: "74240")`

* Inputs: `~1G` (1), `1A1` (1), `1A2` (1), `1A3` (1), `1A4` (1), `2A1` (1), `2A2` (1), `2A3` (1), `2A4` (1), `~2G` (1)
* Outputs: `2Y4` (1), `2Y3` (1), `2Y2` (1), `2Y1` (1), `1Y4` (1), `1Y3` (1), `1Y2` (1), `1Y1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74244

Octal buffer / line driver, tri-state outputs.

`Chip(name: "74244")`

* Inputs: `~1G` (1), `1A1` (1), `1A2` (1), `1A3` (1), `1A4` (1), `2A1` (1), `2A2` (1), `2A3` (1), `2A4` (1), `~2G` (1)
* Outputs: `2Y4` (1), `2Y3` (1), `2Y2` (1), `2Y1` (1), `1Y4` (1), `1Y3` (1), `1Y2` (1), `1Y1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74245

Octal bus transceiver, tri-state.

`Chip(name: "74245")`

* Inputs: `DIR` (1), `~OE` (1)
* Both ways: `A1` (1), `A2` (1), `A3` (1), `A4` (1), `A5` (1), `A6` (1), `A7` (1), `A8` (1), `B8` (1), `B7` (1), `B6` (1), `B5` (1), `B4` (1), `B3` (1), `B2` (1), `B1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74257

Quad 2-to-1 data selector / multiplexer, tri-state outputs.

`Chip(name: "74257")`

* Inputs: `~A/B` (1), `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3B` (1), `3A` (1), `4B` (1), `4A` (1), `~G` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74259

8-bit addressable latch, or 3-to-8 line decoder.

`Chip(name: "74259")`

* Inputs: `S0` (1), `S1` (1), `S2` (1), `D` (1), `~G` (1), `~CLR` (1)
* Outputs: `Q0` (1), `Q1` (1), `Q2` (1), `Q3` (1), `Q4` (1), `Q5` (1), `Q6` (1), `Q7` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74266

Quad 2-input XNOR gate, open-collector outputs.

`Chip(name: "74266")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74273

Octal D flip-flop with clear.

`Chip(name: "74273")`

* Inputs: `~CLR` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `CLK` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1), `5Q` (1), `6Q` (1), `7Q` (1), `8Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74283

4-bit binary full adder with fast carry.

`Chip(name: "74283")`

* Inputs: `B2` (1), `A2` (1), `A1` (1), `B1` (1), `C0` (1), `B4` (1), `A4` (1), `A3` (1), `B3` (1)
* Outputs: `S2` (1), `S1` (1), `C4` (1), `S4` (1), `S3` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74299

8-bit universal shift / storage register, tri-state inputs / outputs.

`Chip(name: "74299")`

* Inputs: `S0` (1), `~G1` (1), `~G2` (1), `~CLR` (1), `SR` (1), `CLK` (1), `SL` (1), `S1` (1)
* Outputs: `QA'` (1), `QH'` (1)
* Both ways: `G/QG` (1), `E/QE` (1), `C/QC` (1), `A/QA` (1), `B/QB` (1), `D/QD` (1), `F/QF` (1), `H/QH` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74367

Hex buffer / line driver, 4 and 2, tri-state outputs.

`Chip(name: "74367")`

* Inputs: `~1G` (1), `1A1` (1), `1A2` (1), `1A3` (1), `1A4` (1), `2A1` (1), `2A2` (1), `~2G` (1)
* Outputs: `1Y1` (1), `1Y2` (1), `1Y3` (1), `1Y4` (1), `2Y1` (1), `2Y2` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74373

Octal transparent D latch with tri-state outputs.

`Chip(name: "74373")`

* Inputs: `~OE` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `LE` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1), `5Q` (1), `6Q` (1), `7Q` (1), `8Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74374

Octal D flip-flop with tri-state outputs.

`Chip(name: "74374")`

* Inputs: `~OE` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `CLK` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1), `5Q` (1), `6Q` (1), `7Q` (1), `8Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74377

Octal D flip-flop with enable.

`Chip(name: "74377")`

* Inputs: `~E` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `CLK` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1)
* Outputs: `1Q` (1), `2Q` (1), `3Q` (1), `4Q` (1), `5Q` (1), `6Q` (1), `7Q` (1), `8Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74390

Dual decade ripple counter (divide by 2 and divide by 5).

`Chip(name: "74390")`

* Inputs: `1CKA` (1), `1CLR` (1), `1CKB` (1), `2CKB` (1), `2CLR` (1), `2CKA` (1)
* Outputs: `1QA` (1), `1QB` (1), `1QC` (1), `1QD` (1), `2QD` (1), `2QC` (1), `2QB` (1), `2QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74393

Dual 4-bit binary ripple counter.

`Chip(name: "74393")`

* Inputs: `1A` (1), `1CLR` (1), `2CLR` (1), `2A` (1)
* Outputs: `1QA` (1), `1QB` (1), `1QC` (1), `1QD` (1), `2QD` (1), `2QC` (1), `2QB` (1), `2QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74541

Octal buffer / line driver, tri-state outputs.

`Chip(name: "74541")`

* Inputs: `~OE1` (1), `A1` (1), `A2` (1), `A3` (1), `A4` (1), `A5` (1), `A6` (1), `A7` (1), `A8` (1), `~OE2` (1)
* Outputs: `Y8` (1), `Y7` (1), `Y6` (1), `Y5` (1), `Y4` (1), `Y3` (1), `Y2` (1), `Y1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74573

Octal transparent D latch with tri-state outputs, flow-through pinout.

`Chip(name: "74573")`

* Inputs: `~OE` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1), `LE` (1)
* Outputs: `8Q` (1), `7Q` (1), `6Q` (1), `5Q` (1), `4Q` (1), `3Q` (1), `2Q` (1), `1Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74574

Octal D flip-flop with tri-state outputs, flow-through pinout.

`Chip(name: "74574")`

* Inputs: `~OE` (1), `1D` (1), `2D` (1), `3D` (1), `4D` (1), `5D` (1), `6D` (1), `7D` (1), `8D` (1), `CLK` (1)
* Outputs: `8Q` (1), `7Q` (1), `6Q` (1), `5Q` (1), `4Q` (1), `3Q` (1), `2Q` (1), `1Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74595

8-bit shift register with output latches, tri-state outputs.

`Chip(name: "74595")`

* Inputs: `~SRCLR` (1), `SRCLK` (1), `RCLK` (1), `~OE` (1), `SER` (1)
* Outputs: `QB` (1), `QC` (1), `QD` (1), `QE` (1), `QF` (1), `QG` (1), `QH` (1), `QH'` (1), `QA` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74670

4 x 4 register file, separate read and write addresses, tri-state outputs.

`Chip(name: "74670")`

* Inputs: `D2` (1), `D3` (1), `D4` (1), `RB` (1), `RA` (1), `~GR` (1), `~GW` (1), `WB` (1), `WA` (1), `D1` (1)
* Outputs: `Q4` (1), `Q3` (1), `Q2` (1), `Q1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

### 74688

8-bit identity comparator, active-low output.

`Chip(name: "74688")`

* Inputs: `~G` (1), `P0` (1), `Q0` (1), `P1` (1), `Q1` (1), `P2` (1), `Q2` (1), `P3` (1), `Q3` (1), `P4` (1), `Q4` (1), `P5` (1), `Q5` (1), `P6` (1), `Q6` (1), `P7` (1), `Q7` (1)
* Outputs: `~P=Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `family` | `LS` | LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high. |

## 4000 series

### 4001

Quad 2-input NOR gate.

`Chip(name: "4001")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4008

4-bit binary full adder with fast carry.

`Chip(name: "4008")`

* Inputs: `A4` (1), `B3` (1), `A3` (1), `B2` (1), `A2` (1), `B1` (1), `A1` (1), `CIN` (1), `B4` (1)
* Outputs: `S1` (1), `S2` (1), `S3` (1), `S4` (1), `COUT` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4011

Quad 2-input NAND gate.

`Chip(name: "4011")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4012

Dual 4-input NAND gate.

`Chip(name: "4012")`

* Inputs: `1A` (1), `1B` (1), `1C` (1), `1D` (1), `2A` (1), `2B` (1), `2C` (1), `2D` (1)
* Outputs: `1Y` (1), `2Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4013

Dual D flip-flop with set and reset, rising edge.

`Chip(name: "4013")`

* Inputs: `1CLK` (1), `1RESET` (1), `1D` (1), `1SET` (1), `2SET` (1), `2D` (1), `2RESET` (1), `2CLK` (1)
* Outputs: `1Q` (1), `~1Q` (1), `~2Q` (1), `2Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4015

Dual 4-bit serial-in, parallel-out shift register.

`Chip(name: "4015")`

* Inputs: `BCLK` (1), `ARESET` (1), `ADATA` (1), `ACLK` (1), `BRESET` (1), `BDATA` (1)
* Outputs: `B4` (1), `A3` (1), `A2` (1), `A1` (1), `A4` (1), `B3` (1), `B2` (1), `B1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4017

Decade counter / divider with 10 decoded outputs.

`Chip(name: "4017")`

* Inputs: `CLKINH` (1), `CLK` (1), `RESET` (1)
* Outputs: `Q5` (1), `Q1` (1), `Q0` (1), `Q2` (1), `Q6` (1), `Q7` (1), `Q3` (1), `Q8` (1), `Q4` (1), `Q9` (1), `CO` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4020

14-stage binary ripple counter.

`Chip(name: "4020")`

* Inputs: `~CLK` (1), `RESET` (1)
* Outputs: `Q12` (1), `Q13` (1), `Q14` (1), `Q6` (1), `Q5` (1), `Q7` (1), `Q4` (1), `Q1` (1), `Q9` (1), `Q8` (1), `Q10` (1), `Q11` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4021

8-bit parallel-in / serial-in, serial-out shift register.

`Chip(name: "4021")`

* Inputs: `P8` (1), `P4` (1), `P3` (1), `P2` (1), `P1` (1), `P/~S` (1), `CLK` (1), `SER` (1), `P5` (1), `P6` (1), `P7` (1)
* Outputs: `Q6` (1), `Q8` (1), `Q7` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4024

7-stage binary ripple counter.

`Chip(name: "4024")`

* Inputs: `~CLK` (1), `RESET` (1)
* Outputs: `Q7` (1), `Q6` (1), `Q5` (1), `Q4` (1), `Q3` (1), `Q2` (1), `Q1` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4027

Dual J-K flip-flop with set and reset, rising edge.

`Chip(name: "4027")`

* Inputs: `2CLK` (1), `2RESET` (1), `2K` (1), `2J` (1), `2SET` (1), `1SET` (1), `1J` (1), `1K` (1), `1RESET` (1), `1CLK` (1)
* Outputs: `2Q` (1), `~2Q` (1), `~1Q` (1), `1Q` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4028

BCD to decimal decoder, active-high outputs.

`Chip(name: "4028")`

* Inputs: `A` (1), `D` (1), `C` (1), `B` (1)
* Outputs: `Q4` (1), `Q2` (1), `Q0` (1), `Q7` (1), `Q9` (1), `Q5` (1), `Q6` (1), `Q8` (1), `Q1` (1), `Q3` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4040

12-stage binary ripple counter.

`Chip(name: "4040")`

* Inputs: `~CLK` (1), `RESET` (1)
* Outputs: `Q12` (1), `Q6` (1), `Q5` (1), `Q7` (1), `Q4` (1), `Q3` (1), `Q2` (1), `Q1` (1), `Q9` (1), `Q8` (1), `Q10` (1), `Q11` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4042

Quad clocked D latch, selectable clock polarity.

`Chip(name: "4042")`

* Inputs: `D1` (1), `CLK` (1), `POL` (1), `D2` (1), `D3` (1), `D4` (1)
* Outputs: `Q4` (1), `Q1` (1), `~Q1` (1), `~Q2` (1), `Q2` (1), `Q3` (1), `~Q3` (1), `~Q4` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4049

Hex inverting buffer.

`Chip(name: "4049")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4050

Hex non-inverting buffer.

`Chip(name: "4050")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4060

14-stage binary ripple counter with the gates of an oscillator: clock it at CLKI.

`Chip(name: "4060")`

* Inputs: `CLKI` (1), `RESET` (1)
* Outputs: `Q12` (1), `Q13` (1), `Q14` (1), `Q6` (1), `Q5` (1), `Q7` (1), `Q4` (1), `CLKO` (1), `~CLKO` (1), `Q9` (1), `Q8` (1), `Q10` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4069

Hex inverter.

`Chip(name: "4069")`

* Inputs: `1A` (1), `2A` (1), `3A` (1), `4A` (1), `5A` (1), `6A` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1), `5Y` (1), `6Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4070

Quad 2-input XOR gate.

`Chip(name: "4070")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4071

Quad 2-input OR gate.

`Chip(name: "4071")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4077

Quad 2-input XNOR gate.

`Chip(name: "4077")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4081

Quad 2-input AND gate.

`Chip(name: "4081")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4082

Dual 4-input AND gate.

`Chip(name: "4082")`

* Inputs: `1A` (1), `1B` (1), `1C` (1), `1D` (1), `2A` (1), `2B` (1), `2C` (1), `2D` (1)
* Outputs: `1Y` (1), `2Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4093

Quad 2-input NAND Schmitt trigger.

`Chip(name: "4093")`

* Inputs: `1A` (1), `1B` (1), `2A` (1), `2B` (1), `3A` (1), `3B` (1), `4A` (1), `4B` (1)
* Outputs: `1Y` (1), `2Y` (1), `3Y` (1), `4Y` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4094

8-stage shift-and-store bus register, tri-state outputs.

`Chip(name: "4094")`

* Inputs: `STROBE` (1), `DATA` (1), `CLK` (1), `OE` (1)
* Outputs: `Q1` (1), `Q2` (1), `Q3` (1), `Q4` (1), `QS` (1), `Q'S` (1), `Q8` (1), `Q7` (1), `Q6` (1), `Q5` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4510

Presettable BCD up / down counter.

`Chip(name: "4510")`

* Inputs: `PE` (1), `P4` (1), `P1` (1), `~CI` (1), `RESET` (1), `UP/~DN` (1), `P2` (1), `P3` (1), `CLK` (1)
* Outputs: `Q4` (1), `Q1` (1), `~CO` (1), `Q2` (1), `Q3` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4511

BCD to 7-segment latch / decoder / driver.

`Chip(name: "4511")`

* Inputs: `B` (1), `C` (1), `~LT` (1), `~BL` (1), `LE` (1), `D` (1), `A` (1)
* Outputs: `e` (1), `d` (1), `c` (1), `b` (1), `a` (1), `g` (1), `f` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4514

4-to-16 line decoder with input latch, active-high outputs.

`Chip(name: "4514")`

* Inputs: `STROBE` (1), `A` (1), `B` (1), `C` (1), `D` (1), `INHIBIT` (1)
* Outputs: `S7` (1), `S6` (1), `S5` (1), `S4` (1), `S3` (1), `S1` (1), `S2` (1), `S0` (1), `S13` (1), `S12` (1), `S15` (1), `S14` (1), `S9` (1), `S8` (1), `S11` (1), `S10` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4516

Presettable 4-bit binary up / down counter.

`Chip(name: "4516")`

* Inputs: `PE` (1), `P4` (1), `P1` (1), `~CI` (1), `RESET` (1), `UP/~DN` (1), `P2` (1), `P3` (1), `CLK` (1)
* Outputs: `Q4` (1), `Q1` (1), `~CO` (1), `Q2` (1), `Q3` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4518

Dual BCD up counter.

`Chip(name: "4518")`

* Inputs: `ACLK` (1), `AEN` (1), `ARESET` (1), `BCLK` (1), `BEN` (1), `BRESET` (1)
* Outputs: `AQ1` (1), `AQ2` (1), `AQ3` (1), `AQ4` (1), `BQ1` (1), `BQ2` (1), `BQ3` (1), `BQ4` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4520

Dual 4-bit binary up counter.

`Chip(name: "4520")`

* Inputs: `ACLK` (1), `AEN` (1), `ARESET` (1), `BCLK` (1), `BEN` (1), `BRESET` (1)
* Outputs: `AQ1` (1), `AQ2` (1), `AQ3` (1), `AQ4` (1), `BQ1` (1), `BQ2` (1), `BQ3` (1), `BQ4` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4051

8-channel analog multiplexer / demultiplexer: COM joined to the channel picked, both ways.

`Chip(name: "4051")`

* Inputs: `A` (1), `B` (1), `C` (1), `INH` (1)
* Contacts: `CH4` (1), `CH6` (1), `COM` (1), `CH7` (1), `CH5` (1), `CH3` (1), `CH0` (1), `CH1` (1), `CH2` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4052

Dual 4-channel analog multiplexer / demultiplexer: XCOM and YCOM joined to the channels picked, both ways.

`Chip(name: "4052")`

* Inputs: `A` (1), `B` (1), `INH` (1)
* Contacts: `Y0` (1), `Y2` (1), `YCOM` (1), `Y3` (1), `Y1` (1), `X3` (1), `X0` (1), `XCOM` (1), `X1` (1), `X2` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4053

Triple 2-channel analog multiplexer / demultiplexer: each common pin joined to its X or Y, both ways.

`Chip(name: "4053")`

* Inputs: `A` (1), `B` (1), `C` (1), `INH` (1)
* Contacts: `BY` (1), `BX` (1), `CY` (1), `CCOM` (1), `CX` (1), `AX` (1), `AY` (1), `ACOM` (1), `BCOM` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |

### 4066

Quad bilateral switch: each joins its two pins, both ways, while its control is high.

`Chip(name: "4066")`

* Inputs: `CTLA` (1), `CTLB` (1), `CTLC` (1), `CTLD` (1)
* Contacts: `A1` (1), `A2` (1), `B1` (1), `B2` (1), `C1` (1), `C2` (1), `D1` (1), `D2` (1)

| Parameter | Default | What it sets |
|---|---|---|
| `supply` | `5V` | 5V, 10V or 15V: higher is faster. |
