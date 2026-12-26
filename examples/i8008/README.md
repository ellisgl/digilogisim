# i8008

A board with the Intel 8008 of 1972, the first 8-bit processor on one chip, in the style of Intel's own SIM8-01: 4K of RAM, eight switches, eight LEDs and two hex digits.

## Use it

1. Open `i8008.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. A light runs along the LEDs. Flip the data switches, and the hex digits show them.

RESTART starts the program again. The 8008 has no reset: it starts with an interrupt, which is what the button gives it.

## Your own program

There is no way to key one in. The program is in `build.py`, as bytes with remarks. Change it there and run it, and it writes `program.bin`, which the RAM starts with:

```sh
python3 examples/i8008/build.py
```

| | |
|---|---|
| Memory | `0000`-`0FFF` RAM |
| `INP 0` | the data switches |
| `OUT 8` | the LEDs |
| `OUT 9` | the hex digits |
