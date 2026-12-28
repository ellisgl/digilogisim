# SLICE-16

A 16-bit computer whose processor is made of AMD's Am2900 family of bit slices, as minicomputers of the late 1970s were. Nothing in it knows an instruction: a program of 119 microwords in ROM tells the chips what to do at each clock cycle, and you can change it.

![The front panel of SLICE-16, running](../../docs/images/slice16.png)

## Use it

1. Open `slice16.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. Press RUN. The terminal lists the prime numbers below 1000, and the display lamps count them in binary.

The editor runs this machine at about a sixth of its real speed, so be patient with the terminal. [Compiled](../../docs/guide/4-front-panel.md#compile-it-into-a-program), it keeps to real time.

| Control | What it does |
|---|---|
| RUN, STOP | starts and stops the processor |
| STEP | carries out one instruction |
| EXAMINE | goes to the address on the switches, and shows the word there on the data lamps |
| EXAMINE NEXT | goes to the next address |
| DEPOSIT | writes the switches at this address |
| DEPOSIT NEXT | goes to the next address, and writes there |
| RESET | stops, and goes back to address 0000 |

The keys do their work while the machine is stopped, all but STOP and RESET. RUN and STEP start as you let go of them. The microcode lamps show the address of the next microword.

There are three programs in memory. Put the switches at the address, press EXAMINE, then RUN:

| Address | What it does |
|---|---|
| `0000` | prints the prime numbers below 1000 |
| `0100` | multiplies the left eight switches by the right eight, for as long as it runs: set them and watch the display lamps |
| `0200` | tests the processor. `600D` on the display lamps is good; a small number is the check that failed |

## Key in a program

This program works out 9 times 9. Each word is for the switches 15 to 0:

| Address | Word | Binary | |
|---|---|---|---|
| `0700` | `3017` | 0011 0000 0001 0111 | `MOVQ R1, #7` |
| `0701` | `3112` | 0011 0001 0001 0010 | `ADDQ R1, #2` |
| `0702` | `5811` | 0101 1000 0001 0001 | `MUL R1, R1` |
| `0703` | `0301` | 0000 0011 0000 0001 | `OUT R1` |
| `0704` | `0000` | 0000 0000 0000 0000 | `HLT` |

1. Press STOP. Set the switches to `0700` (10, 9 and 8 up) and press EXAMINE.
2. Set `3017`, and press DEPOSIT.
3. Set each of the other words, and press DEPOSIT NEXT.
4. Set `0700` again and press EXAMINE, then STEP through it. The display shows 0101 0001, which is 81.

## Write a program

The programs are in `program.s`. Change it, then run `python3 examples/slice16/build.py`, which puts it into `memory.hex`.

Memory is 32K words of 16 bits at `0000` to `7FFF`. The terminal's 6850 has its status at `8000` and its data at `8001`. There are sixteen registers: R0 to R12 are free; R13 is HI, where MUL and DIV leave their other half; R14 is SP and R15 is PC. The flags are N, Z, C and V. After a subtraction, C is 1 if nothing was borrowed.

| Instructions | What they do |
|---|---|
| `MOV d, s` `ADD` `ADC` `SUB` `SBC` `CMP` `AND` `OR` `XOR` `BIC` | on two registers, the result in the first; `BIC` clears the bits that are 1 in the second |
| `MOV d, #w` `ADD d, #w` `ADD d, s, #w` ... | the same with a number of 16 bits |
| `MOVQ d, #n` `ADDQ` `SUBQ` `CMPQ` | with a number from 0 to 15, in a single word |
| `NOT d, s` `NEG d, s` | the opposite of each bit, or of the number |
| `SHR d` `ASR d` `RCR d` | shift down, with a 0, the sign or C coming in |
| `MUL d, s` | HI and d = d times s |
| `DIV d, s` | d = HI and d over s, HI = the remainder; HI must be less than s |
| `LD d, [s]` `[s+w]` `[w]`, `ST d, [s]` ... | load and store |
| `PUSH d` `POP d` `CALL w` `CALL s` | the stack and subroutines |
| `BR` `BEQ` `BNE` `BCS` `BCC` `BMI` `BPL` `BVS` `BVC` | branches, up to 127 words away |
| `BLT` `BGE` `BLE` `BGT`, `BHI` `BLS` | after a comparison, with signs and without |
| `RSW d` `OUT s` | read the switches, set the display lamps |
| `HLT` `NOP` | stop, do nothing |
| `JMP w` `RET` `INC d` `DEC d` `SHL d` `RCL d` `TST d` `CLR d` | shorthand for others |

`MOV`, `LD` and `ST` leave the flags alone.

## Change its instructions

The microcode is in `microcode.txt`, which explains how to read it. This is all there is to `ADD d, s`:

```
op 11 ADD d,s
        ADD AB RAMF a=s b=d cn=0 flags=all  | JMP fetch
```

The slices add the registers the instruction names, write the sum back to the second and set the flags; the Am2910 goes on to the next instruction. `MUL` is a loop of one microword, done sixteen times.

To add an instruction, give an opcode that is not taken its microcode. This one takes the average of two registers. The slices can add and shift in one cycle, so one microword will do, with the sum's carry coming in at the top:

```
op 1c AVG d,s
        ADD AB RAMD a=s b=d cn=0 shift=carry | JMP fetch  ; d = (d + s) / 2
```

Put it at the end of `microcode.txt`. The assembler learns the instructions from there, so `AVG R1, R2` now works in `program.s`. Run `build.py`, and open the circuit again.

## How it works

| Chips | What they do |
|---|---|
| Four Am2901, Am2902 | the registers and arithmetic, four bits each, and the carries between them |
| Am2910 | the address of the next microword: the next one, a jump, a loop, or the start of an instruction |
| Am2922 | picks the condition for a jump |
| Am2920 | holds the flags |

One microword is fetched while the one before is carried out, as it waits in the pipeline register. An instruction takes three cycles to fetch, and most take one or two more, at 1 MHz.

[Building a processor from Am2900 chips](../../docs/guide/am2900.md) explains all this step by step, and adds another instruction.

`build.py` generates the circuit and assembles the rest; its first lines describe the design. `microcode.hex` lists each microword with its address, and `memory.hex` each word of the programs.
