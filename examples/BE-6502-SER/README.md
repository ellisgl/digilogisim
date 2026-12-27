# BE-6502-SER

[Ben Eater's 6502 computer](https://eater.net/6502) with a serial port: a 65C02 at 1 MHz, 32K of RAM, a 6551 for the terminal, a 6522 with a character LCD, and Microsoft BASIC in the ROM.

## Use it

1. Open `BE-6502-SER.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Click the terminal's window and wait for `READY.`
3. Type `PRINT 6*7` and press Enter.

**[The BASIC manual](../../docs/guide/basic-6502.md)** teaches how to write your own programs, and lists every word. Control-C stops a program.

## Programs to load

With BASIC at `READY.`, pick **Send file…** above the terminal, choose one, wait until it has been typed, and then type `RUN`:

| File | What it does |
|---|---|
| `hello-lcd.bas` | Writes HELLO on the LCD |
| `hello-world-lcd.bas` | Writes HELLO and WORLD on its two rows |

To keep a program you typed, press **Capture**, type `LIST`, and then press **Save…**.

## Other ROMs

| File | What it is |
|---|---|
| `basic.bin` | BASIC, which the machine starts with |
| `wozmon.bin` | Wozmon, the monitor of the Apple 1 |
| `hello-world.bin`, `hello.bin` | Hello, world! for the LCD as [BE-6502-LCD](../BE-6502-LCD) has it wired. They show nothing here. |

To change the ROM:

* **On the front panel**, in the editor (press P, and pick the Interact tool) or in the compiled program: click the ROM, then **Load image…**. The computer starts again with it. It stays until you close the circuit or the program.
* **For good**, click the ROM (`chip5`) on the schematic with the Edit tool and set its **image** in Properties.
* **From the command line**, start the compiled program with `--rom`:

```sh
dls compile examples/BE-6502-SER/BE-6502-SER.ron --out ser --build
cd ser && cargo run --release -- --rom ../examples/BE-6502-SER/wozmon.bin
```

### Wozmon

It prints a `\` and waits. Numbers are hexadecimal, and letters must be capitals.

| Type | To |
|---|---|
| `FF00` | see the byte at FF00 |
| `FF00.FF0F` | see the bytes from FF00 to FF0F |
| `0300: A9 2A 60` | store bytes from 0300 on |
| `0300 R` | run the program at 0300 |

## The ROM

`keys.s` has the routines for the keyboard that were added to BASIC's ROM, for `GET` and for Control-C at an `INPUT`. `build.py` puts them in `basic.bin`, and needs ca65 and ld65, from [cc65](https://cc65.github.io/). Then run BE-6502-SD's `build.py`, as its ROM is made from this one.

## Memory map

| Address | What is there |
|---|---|
| `0000`-`3FFF` | RAM |
| `5000`-`5003` | The 6551: data, status, command, control |
| `6000`-`600F` | The 6522. Port B has the LCD: bits 0-3 data, 4 RS, 5 R/W, 6 E |
| `8000`-`FFFF` | ROM |
