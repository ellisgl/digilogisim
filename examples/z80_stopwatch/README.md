# Z80 stopwatch

A Z80 with the peripheral chips that were made to go with such processors. Each does what it is for, and interrupts hold it all together.

1. Open `z80_stopwatch.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and I for the Interact tool. Turn on **Sound** to hear the buttons.
3. Press **START**. The time runs in seconds and hundredths. Press it again to stop, and **CLEAR** to go back to 0.

## What each chip does

| Chip | Ports | Its work |
|---|---|---|
| Z80 CTC | 00 to 03 | Channel 0 counts ten pulses of 1 kHz and interrupts: 100 times a second. Channel 1 ends the beep after 50 ms. |
| Z80 PIO | 04 to 07 | Port A watches the buttons by itself, and interrupts when one goes down. Port B lights the row of lights. |
| 8254 | 08 to 0B | Counter 0 divides the 2 MHz clock to 1 kHz, counter 1 divides that to 2 Hz for the green lamp, and counter 2 makes the beep's tone. |
| 8255 | 0C to 0F | Ports A and B have the time, two decimal digits each, for the four TIL311s. Bit 0 of port C turns the beep on. |

The 74139 picks the chip by address bits 2 and 3.

## The interrupts

The processor sleeps in a `HALT` until an interrupt comes. It is in interrupt mode 2: the chip that interrupts puts a byte on the bus, and with the `I` register that makes the address of an entry in a table, which has the address of the routine. So the processor never has to ask who it was.

`ieo` of the CTC goes to `iei` of the PIO. That chain is the priority: while the CTC is served, the PIO must wait. The PIO's routine lets interrupts in at once, so a tick can come in the middle of it, and no hundredth of a second is late. Both chips watch the bus for the `RETI` that ends a routine.

## Change it

The program is `rom.asm`. Change it, then run `python3 examples/z80_stopwatch/build.py`, which writes `rom.bin` and the circuit. For a lap time, let CLEAR hold the display while the watch runs: `tick` would then skip `show`.
