# EGL80

A home computer of our own, after the Sinclair ZX81 of 1981: a Z80 at 4 MHz that draws the picture itself, a BASIC in an 8K ROM, 16K of memory and a cassette deck.

![The EGL80 running a program typed into its BASIC](../../docs/images/egl80.png)

## Use it

1. Open `egl80.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Click the monitor's window and wait for `READY`.
3. Type `DEMO 1`, Enter, then `RUN`, Enter. It lists prime numbers. `DEMO 2` is a guessing game and `DEMO 3` a bouncing ball; Escape stops it.

**[The BASIC manual](../../docs/guide/basic-egl80.md)** teaches how to write your own programs, and lists every word.

The editor runs this machine at a fraction of its real speed. Compiled, it keeps to real time:

```sh
dls compile examples/egl80/egl80.ron --out egl80 --build
cd egl80 && cargo run --release
```

## The front panel

Press P, and use the Interact tool.

| Part | What it does |
|---|---|
| The keys | Type, as your own keyboard does. A tap of SHIFT is for the next key. SHIFT and then SPACE is BREAK, as is Escape. |
| The slide switch | Puts the 16K memory pack in. Without it there is 1K. Press RESET after changing it. |
| RESET | Starts the computer again. The program in memory is lost. |
| The cassette deck | Keeps programs: see [Keeping a program](../../docs/guide/basic-egl80.md#keeping-a-program). |

## How it works

* **The picture.** The processor runs the text of the picture as if it were a program. The circuit shows it a NOP for each character and keeps the character, and the address that the Z80 puts out to refresh memory fetches that character's dots from the ROM.
* **The time that is left.** BASIC runs only between pictures, about a third of the time.
* **The tape.** A 0 is one cycle of 250 µs and a 1 is one of 500 µs. There is no picture meanwhile, as the processor times each cycle itself.

`build.py` generates the circuit and assembles `rom.asm` into `rom.bin`; its first lines describe the design in detail. `font.txt` has the characters.
