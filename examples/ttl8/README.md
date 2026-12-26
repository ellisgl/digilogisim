# TTL-8

An 8-bit computer without a processor chip: its CPU is made of 7400-series chips and three microcode ROMs, as minicomputers were around 1970. It has 32K of RAM, an 8K program ROM, a text screen of 40 x 25 characters and a keyboard, and runs at 1 MHz.

## Use it

1. Open `ttl8.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Click the screen's window and type.

Each section of the computer has a frame on the schematic, and signals between them are tunnels with names. To see an instruction being carried out, pause and use **Step clock**.

The editor runs it at about two thirds of its real speed. [Compiled](../../docs/guide/4-front-panel.md#compile-it-into-a-program), it keeps to real time.

## Your own program

`program.s` is the program. Change it and run `build.py`, which assembles it:

```sh
python3 examples/ttl8/build.py
```

| Instructions | |
|---|---|
| `LDA` `LDX` `STA` `STX` | load and store A and X |
| `ADD` `SUB` `AND` `ORA` `XOR` `CMP` `CPX` | sums and comparisons |
| `TAX` `TXA` `INX` `DEX` `NOP` | |
| `JMP` `JZ` `JNZ` `JC` `JNC` | go elsewhere: always, if zero, if not, if carry, if not |
| `JSR` `RTS` | subroutines, one level deep |

An operand is a number (`#5`), an address (`$8000`) or, for `LDA` and `STA`, an address plus X (`$4000,X`). `ADD` and the others up to `CMP` take the first two; `CPX` takes only a number.

| Address | What is there |
|---|---|
| `0000`-`1FFF` | the program ROM |
| `4000`-`43E7` | the screen, 40 characters a row, write only |
| `6000` | the keyboard: bit 7 is set when a key waits, the other bits are its code. Reading it takes the key. |
| `8000`-`FFFF` | RAM. `JSR` keeps its return address at `FF00` and `FFFF`. |

`build.py` also makes the circuit and the microcode; its first lines describe the CPU chip by chip.
