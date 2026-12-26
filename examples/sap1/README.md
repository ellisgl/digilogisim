# SAP-1

An 8-bit computer with 16 bytes of memory, after the "simple as possible" computer of Malvino's textbook and Ben Eater's breadboard version. Everything in it is a part you can follow: registers, an adder, a counter, and a ROM of microcode that says what happens at each step.

## Use it

1. Open `sap1.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. It runs the program it starts with: Fibonacci numbers, in hexadecimal, on OUTPUT. At FAST they go by too quickly to read. At SLOW you can follow every step on the schematic, but a number takes about a minute; a slower simulation speed than real time, with FAST, is in between.

| Control | What it does |
|---|---|
| RUN / PROG | runs the program, or lets you change it |
| ADDR | the address to look at or change, in PROG |
| DATA | the byte to put there: four bits of opcode, four of operand |
| LOAD | stores DATA at ADDR |
| AUTO / MAN | the clock runs by itself, or by STEP |
| STEP | one clock, in MAN |
| CLR | goes back to the start and stops there |
| GO | starts it after CLR |
| FAST / SLOW | 100 kHz, or one clock a second |

The lights show the address and the byte in memory there.

## Write a program

An instruction is one byte: the opcode, then a memory address (or, for `LDI`, a number) from 0 to 15.

| Opcode | Name | What it does |
|---|---|---|
| `0` | NOP | nothing |
| `1` | LDA n | A = the byte at n |
| `2` | ADD n | A = A + the byte at n |
| `3` | SUB n | A = A - the byte at n |
| `4` | STA n | stores A at n |
| `5` | LDI n | A = n itself |
| `6` | JMP n | goes on at n |
| `7` | JC n | goes to n if the last sum carried |
| `8` | JZ n | goes to n if the last sum was 0 |
| `E` | OUT | shows A |
| `F` | HLT | stops |

This one counts down from 3 to 0 and stops:

| Address | Byte | |
|---|---|---|
| 0 | `53` | LDI 3 |
| 1 | `E0` | OUT |
| 2 | `3F` | SUB 15 |
| 3 | `85` | JZ 5 |
| 4 | `61` | JMP 1 |
| 5 | `E0` | OUT |
| 6 | `F0` | HLT |
| 15 | `01` | the 1 to take away |

To key it in:

1. Flip RUN / PROG to PROG.
2. For each row, set ADDR and DATA in binary, and press LOAD. `53` is `0101 0011`.
3. Press CLR, flip back to RUN, and press GO. At SLOW there is a new number about every 20 seconds.

To watch one instruction closely, switch to MAN and press STEP. The first two steps of each fetch it; `microcode.hex` lists what the others do.
