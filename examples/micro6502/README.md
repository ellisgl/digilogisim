# micro6502

A small 6502 computer at 1 MHz: 32K of RAM, an 8K ROM, a text screen of 40 x 25 characters, a keyboard and a speaker. The address decoding is made of gates that you can follow on the schematic.

![micro6502, booted and typed on](../../docs/images/micro6502.png)

## Use it

1. Open `micro6502.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Click the screen's window and type. Enter goes to a new line and beeps, if **Sound** is on in the toolbar.

The bottom line counts frames, with a ball that moves once in each, 60 times a second.

There is no BASIC here, only this program. For BASIC on a 6502, see [BE-6502-SER](../BE-6502-SER).

## Your own program

`rom.s` is the ROM's source. Change it, and build it with [cc65](https://cc65.github.io/)'s assembler:

```sh
examples/micro6502/build.sh
```

| Address | What is there |
|---|---|
| `0000`-`7FFF` | RAM |
| `8000`-`83FF` | the screen, 40 characters a row, write only. Bit 7 makes a character inverse. |
| `D010` | the keyboard: bit 7 is set when a key waits, the other bits are its code. Reading it takes the key. |
| `D020` | the speaker: any access moves it |
| `D030` | bit 7 is set while the screen is between two pictures |
| `E000`-`FFFF` | ROM |
