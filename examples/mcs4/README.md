# MCS-4

A trainer with the Intel 4004 of 1971, the first processor on one chip, and the chips it was sold with: two 4001 ROMs, a 4002 RAM and a 4003 shift register.

## Use it

1. Open `mcs4.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. Press a key on the hex keypad. The digit shows it, and the bar graph fills to it: one LED for 1, up to all ten for A and over.

RESET starts the program again.

## Your own program

There is no way to key one in, as with the real chips: a 4001's program was made in the factory. The program is in `build.py`. Change it there and run it, and it writes `program.bin`, the 256 bytes of ROM 0:

```sh
python3 examples/mcs4/build.py
```

| | |
|---|---|
| ROM 0's port | the last key on the keypad; `TEST` is 1 while one is held |
| ROM 1's port | the bar graph's shift register: io0 is its clock, io1 the data |
| RAM 0's port | the hex digit |
