# EPROMINT

A recreation of the [EPROMINT CPU](https://github.com/majsterkowanieinietylko/EPROMINT)
by MINT: a custom 8-bit CISC processor built from 7400-series logic, whose
ALU, address arithmetic and instruction sequencing are not gates but
**EPROM lookup tables**. Four boards, about 90 chips, a 16-bit address bus
and 256 instructions, with multiply, divide, roots, logarithms and
trigonometry done by table lookup.

The machine is theirs; this is their design wired up in Digilogisim, with
one change: the display (see below).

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

## The display

EPROMINT drives a 256 x 64 graphic VFD as parallel bytes at `0x8020`
(data) and `0x8021` (command). There is no VFD part here, so this circuit
puts a 128 x 64 SSD1306 OLED in its place: the same height, half the
width, and graphic rather than character-based.

The OLED is a serial part, so where the real machine writes a byte
straight at the display, this one writes to a latch on the same select
line whose bits are the display's SPI pins, and the program shifts the
byte out. The CPU and every other board are unchanged.

## Credit and licence

The CPU, its schematics, its microcode and the EPROM sources are the work
of MINT ([YouTube](https://www.youtube.com/@__MINT_)), published under the
MIT licence, which is kept here as `LICENSE.EPROMINT`. `tools/regen.js` is
derived from their `map_generator.html` and is under the same licence.
