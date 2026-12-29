# EPROMINT

A recreation of the [EPROMINT CPU](https://github.com/majsterkowanieinietylko/EPROMINT)
by MINT: a custom 8-bit CISC processor built from 7400-series logic, whose
ALU, address arithmetic and instruction sequencing are not gates but
**EPROM lookup tables**. Four boards, a 16-bit address bus and 256
instructions, with multiply, divide, roots, logarithms and trigonometry
done by table lookup.

The machine is theirs. `eprommint.ron` is their four schematics read chip
for chip: 57 chips and the eight lookup tables, wired as the boards wire
them and joined as their connectors join them. `build.py` is what reads
the schematics; see [Building it](#building-it).

Open it and run it: the machine fetches from its EPROM, executes, and
writes its own name across the display. The front panel has the display
and the reset button; the schematic has all 145 parts.

![The EPROMINT front panel, its OLED showing the word EPROMINT, with a reset button below](../../docs/images/eprommint.png)

## The EPROM images

`roms/` holds the lookup tables the CPU runs on, compiled from the sources
in their repository:

| File | Size | From | What it decides |
|---|---|---|---|
| `seq_a.bin` | 64K | `Sequencer_board/Code/sequencer.js` | instruction sequencing |
| `seq_b.bin` | 32K | the same | address bus control |
| `seq_c.bin` | 32K | the same | data bus control |
| `seq_d.bin` | 32K | the same | opcode and flags control |
| `alu_l.bin`, `alu_h.bin` | 512K each | `ALU_board/Code/Main_ALU.js` | every ALU result |
| `addr_lower.bin`, `addr_upper.bin` | 64K, 128K | `Address_board/Code/Address_ALU.js` | address arithmetic |

Those sources are written in a small language of their own (`A[15:0]`,
`D[7:0] = ...`), which their `Memory_Map_Generator/map_generator.html`
compiles by running it once for every address. `tools/regen.js` is that
compiler with the browser parts replaced by a command line:

```sh
node tools/regen.js <EPROMINT>/ALU_board/Code/Main_ALU.js alu_h.bin
```

**Why these are compiled here rather than copied.** The images in the
repository are not all usable: `EPROM_B.bin` and `EPROM_C.bin` were saved
through a text encoding at some point, so they are UTF-8 text rather than
binary, their lengths match no EPROM, and between them 818 bytes have
become the Unicode replacement character and are gone. `EPROM_A.bin` has a
stray byte on the end. Compiling the sources again gives images that are
byte for byte identical to the five that did survive (`EPROM_D.bin`, both
ALU images and both address images), which is the check that the compiler
here behaves as theirs does.

## The memory and the I/O

The memory board carries a 27C040 EPROM below `0x8000` and a 32K SRAM
above it, with the I/O devices in the first 128 bytes of the top half.
Two things there are not as they are on the board:

* The EPROM holds half a megabyte, but the board puts its A15 and A16 at
  ground and its A17 and A18 at the supply, so the machine can only ever
  read one 32K bank of it. That bank is the part here, and it holds
  `roms/splash.bin` rather than their demo (see
  [The program](#the-program)).
* The SRAM starts as zeros. A real chip comes up holding whatever it
  happens to hold, arbitrary but settled; a cell that started unknown here
  would instead spread *unknown* through the machine the first time the
  program read one.

The 8255 parallel interface at `0x8000` and the 8259 interrupt controller
at `0x8010` are not here: Digilogisim has neither chip. Reading them gives
the pulled-up bus, and nothing asks for an interrupt.

## Building it

The schematics are not kept here. With a checkout of their repository:

```sh
python3 examples/eprommint/build.py --source <EPROMINT> --out examples/eprommint/eprommint.ron
```

KiCad keeps connections in geometry, not in a netlist, so `build.py` reads
the symbol libraries cached beside each board for where each pin sits, then
the wires, junctions and labels, and works out what touches what. A name
counts as a signal between boards only where two boards have it on a
connector: the ALU board's A0 to A7 are its accumulator, not the address
bus.

## The display

EPROMINT drives a 256 x 64 graphic VFD as parallel bytes at `0x8020`
(data) and `0x8021` (command). There is no VFD part here, so this circuit
puts a 128 x 64 SSD1306 OLED in its place: the same height, half the
width, and graphic rather than character-based.

The OLED is a serial part, so where the real machine writes a byte
straight at the display, this one writes to a latch on the same select
line whose bits are the display's SPI pins, and the program shifts the
byte out. The CPU and every other board are unchanged.

## The program

Their demo, `roms/demo.bin`, cannot run here: it writes the VFD's own
commands, which mean nothing to an SSD1306, and it reaches the display
through the 8255 that is not here. It touches those two chips and then
waits forever.

So `programs/splash.asm` takes its place. It initialises the SSD1306,
blanks the panel and writes `EPROMINT` on it, shifting every byte out of
the latch a bit at a time: 1109 bytes, 8872 clock edges, a little over
half a simulated second. `tools/asm.py` assembles it:

```sh
python3 examples/eprommint/tools/asm.py \
    examples/eprommint/programs/splash.asm examples/eprommint/roms/splash.bin
```

The assembler knows the instructions these programs use and no more:
labels, `.byte`, and `.times N` ... `.end` to repeat lines.

## Compiling it

The machine depends on how long its chips take. At a clock edge, the
decoder of its write strobes is ready 37 ns later, and the registers take
the byte that is on the bus then. The EPROMs that put the next byte on the
bus take another 115 ns. A compiled program that treats all chips as
equally quick has the next byte there first, and goes wrong at the 22nd
clock edge. `dls compile` finds that out, and gives the program every
chip's own delay:

```sh
dls compile examples/eprommint/eprommint.ron --out eprommint --build
```

It then does what the simulator does, and still runs faster than the real
1 MHz machine. `cargo run --release -- 700ms --verify` in the `eprommint`
folder compares the two through the whole splash.

## What does not work yet

The machine executes loads, stores, jumps, the conditional jumps, the
ALU instructions and I/O correctly; the splash program is written out of
those. Two things are known broken, and they are why it does not use the
others:

* **`INC` and `DEC` on a register.** Their microcode makes the 1 by
  driving it onto the bus out of the sequencer's own lookup table, and
  that value never reaches the ALU's B input here: `LD A, 7` then
  `DEC A` leaves A at 7. The strobe order the replica runs does not match
  what the microcode images decode to, so something in the bus-drive path
  is still wrong. `INC DP` and the address-board increments are fine; it
  is the register form that fails. The splash counts with `ADD A, 1`.
* **The stack, and so `CALL` and `RET`.** `PUSH` and `POP` work and
  `CALL` jumps and pushes correctly, but `RET` leaves both stack bytes
  holding the same value. `#WR_M` falls 44 ns after the clock edge while
  the stack pointer's new address appears at 62 ns, so for 18 ns the
  write is still asserted at the next address and the RAM here takes it.
  A real SRAM ignores a pulse that short; Digilogisim's RAM has no
  minimum write pulse. The splash program uses no subroutines.

## Credit and licence

The CPU, its schematics, its microcode and the EPROM sources are the work
of MINT ([YouTube](https://www.youtube.com/@__MINT_)), published under the
MIT licence, which is kept here as `LICENSE.EPROMINT`. `tools/regen.js` is
derived from their `map_generator.html` and is under the same licence.
