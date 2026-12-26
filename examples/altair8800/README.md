# Altair 8800

The MITS Altair 8800 of 1975, the computer that started the home computer industry: an 8080 at 2 MHz with 8K of memory, a front panel that works like the real one, and a serial terminal.

![The Altair's front panel, running](../../docs/images/altair8800.png)

## Use it

1. Open `altair8800.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. Press RUN. A light runs along the lamps A15 to A8.
4. Raise some of the switches A15 to A8, the sense switches. Their pattern runs instead.

The editor runs this machine at about a quarter of its real speed. [Compiled](../../docs/guide/4-front-panel.md#compile-it-into-a-program), it keeps to real time.

| Control | What it does |
|---|---|
| RUN, STOP | starts and stops the processor |
| SINGLE STEP | goes on by one machine cycle |
| EXAMINE | goes to the address on the switches, and shows the byte there on D7 to D0 |
| EXAMINE NEXT | goes to the next address |
| DEPOSIT | writes the switches A7 to A0 at this address |
| DEPOSIT NEXT | goes to the next address, and writes there |
| RESET | goes back to address 0000 |
| PROTECT, UNPROTECT | stops this 1K of memory from being written, or lets it be again. PROT shows which. |

EXAMINE and DEPOSIT need the processor stopped at the start of an instruction, with M1 lit. STOP leaves it so. After single steps, make a few more until M1 lights.

## Key in a program

This program adds the sense switches to a count. The bytes are for the switches A7 to A0:

| Address | Byte | Binary | |
|---|---|---|---|
| `0200` | `DB` | 1101 1011 | IN: read port FF, |
| `0201` | `FF` | 1111 1111 | the sense switches |
| `0202` | `80` | 1000 0000 | ADD B |
| `0203` | `47` | 0100 0111 | MOV B,A |
| `0204` | `C3` | 1100 0011 | JMP |
| `0205` | `00` | 0000 0000 | to 0200, |
| `0206` | `02` | 0000 0010 | low byte first |

1. Press STOP. Raise A9 alone, which is address 0200, and press EXAMINE.
2. Set `DB` on A7 to A0, and press DEPOSIT.
3. Set each of the other bytes, and press DEPOSIT NEXT.
4. Set the switches to 0200 again and press EXAMINE, then SINGLE STEP through it. Raise a sense switch and see what it adds.

## The monitor

There is a small monitor at address 0100, for the terminal:

1. Press STOP, put all switches down but A8, press EXAMINE, then RUN.
2. Click the terminal's window. After the greeting there is a `.`, and you can type. Numbers are hexadecimal.

| Type | To |
|---|---|
| `D 0100` | see 128 bytes of memory from 0100 |
| `S 1000 3E 2A` | store bytes from 1000 on |
| `G 1000` | run the program at 1000 |

`build.py` generates the circuit and assembles `program.asm` into what the memory starts with; its first lines describe the design.
