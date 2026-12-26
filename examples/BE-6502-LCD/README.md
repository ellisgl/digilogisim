# BE-6502-LCD

[Ben Eater's 6502 computer](https://eater.net/6502) as his videos first build it: a 65C02 at 1 MHz, 16K of RAM, a 32K ROM, and a 6522 with a 16 x 2 character LCD and five buttons. The ROM has [Sixty/5o2](https://github.com/janroesner/sixty5o2), a small monitor by Jan Roesner.

## Use it

1. Open `BE-6502-LCD.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. The LCD shows the monitor's name for a second, and then its menu.

| Button | In the menu | In the monitor |
|---|---|---|
| UP, DOWN | move | show the bytes before or after |
| RIGHT | picks what the `>` points at | goes on faster |
| LEFT | | back to the menu |
| RESET | starts again | starts again |

E, in the middle, does nothing in this ROM.

| Choice | What it does |
|---|---|
| Monitor | Shows memory, from 0200, where programs go |
| Clear RAM | Clears the RAM for programs |
| About, Credits | Who made it |
| Run | Runs a program in RAM, if there is one |
| Load, Load & Run | Wait for a program from a serial link that this circuit does not have. Press RESET to leave. |

## Another program

`hello-world.bin` writes `Hello, world!` on the LCD, and `hello-world-final.s` is its source. To run it, click the ROM (`chip4`) on the schematic and set its **image** to `hello-world.bin` in Properties.

`bootloader.asm` is the source of `sixty5o2.bin`. Both are for the vasm assembler, as in Ben Eater's videos.
