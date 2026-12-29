# Sprite-80

A small home computer of our own, as many were around 1980: a Z80, a TMS9918A for the picture, and an AY-3-8910 for the sound. In its ROM is a game, Rockfall.

1. Open `sprite80.ron`, set the speed to **1 s/s (real time)** and turn on **Sound**. Press Space.
2. Click in the joystick's window. The arrow keys move the ship, and **Z** fires; the game starts with it too.
3. Shoot the rocks or get out of their way. You have three ships. The tune gets faster with each rock you hit, and later some rocks do too.

The editor runs this machine below its real speed. For full speed, [compile it](../../docs/guide/4-front-panel.md#compile-it-into-a-program): the arrow keys and **Z** play the compiled game straight away. A game pad works in both: steer with the D-pad or the left stick, and fire with **A**. The front panel (P) has buttons that do the same as the joystick, for the Interact tool (I). **R**, or **Start** on the game pad, resets the machine.

## The machine

| Address | What is there |
|---|---|
| 0000 to 1FFF | ROM, 8K |
| 8000 to 87FF | RAM, 2K |

| Port | Read | Write |
|---|---|---|
| 00 | A byte of video memory | A byte of video memory |
| 01 | The TMS9918A's status | An address in video memory, or a register |
| 10 | The AY's register | The number of an AY register |
| 11 | | The AY's register |

The clock is 3.58 MHz, and half of that for the AY. The joystick is on the AY's port A, which is its register 14: bit 0 is left, bit 1 right and bit 2 fire.

## What the chips do

The **TMS9918A** has 16K of memory of its own, which the processor reaches a byte at a time through two ports. The sky is made of characters, and the ship, the shot and the rocks are sprites of 16 by 16 dots: to move one, the program changes two bytes. After each picture the chip interrupts. The interrupt's routine copies the list of sprites while no picture is being drawn, so none is ever seen half moved.

The chip also tells when two sprites touch, but not which. So the program looks for what has hit what only when that flag is set.

The **AY-3-8910** plays the melody on channel A, the bass on B, and the shots and explosions on C. The interrupt's routine also keeps the time for the tune, so it does not slow down when there is much to do.

## Change it

* `rom.asm` is the program.
* `sprites.txt` has the sprites, drawn with dots and `#`.
* The tune is at the top of `build.py`: the start of "In the Hall of the Mountain King" by Edvard Grieg.

Then run `python3 examples/sprite80/build.py`, which writes `rom.bin` and the circuit. For more rocks, change `ROCKS`; there is room in the list of sprites for 32 in all, and the TMS9918A shows four on a line.
