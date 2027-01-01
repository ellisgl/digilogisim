# BE-6502-SD

The [BE-6502-SER](../BE-6502-SER) computer with an SD card on port A of its 6522. Its BASIC has `LOAD` and `SAVE`, so programs last.

## Use it

1. Open `BE-6502-SD.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Click the terminal's window and wait for `READY.`
3. Type `LOAD "$"` to list what is on the card.
4. Type `LOAD "GUESS"`, wait for `READY.`, and type `RUN`.

| Program | What it does |
|---|---|
| `HELLO` | Asks for your name and says hello |
| `GUESS` | A guessing game |
| `SINE` | Draws a wave with stars |
| `LCD` | Writes what you type on the LCD. It asks again for ever: Control-C stops it. |

`SAVE "MINE"` saves the program in memory, and `VERIFY "MINE"` checks it. **[The BASIC manual](../../docs/guide/basic-6502.md)** teaches how to write your own.

## The card

* `card.img` is never changed. What you save goes to a file of its own in [your data folder](../../docs/guide/4-front-panel.md#the-examples-save-files), and is there the next time.
* Click the card on the front panel (in the editor, press P and pick the Interact tool) to put in another card, take it out, write-protect it, or go back to the card as it was. **Simulation > card** in the editor and **Machine > card** in the compiled program do the same.
* A card is a FAT16 image, which a PC reads too. [SD cards](../../docs/guide/4-front-panel.md#sd-cards) has more.

`build.py` makes the card from the programs in `card/`, and the ROM from BE-6502-SER's with `card.s` added. It needs ca65 and ld65, from [cc65](https://cc65.github.io/).
