# COSMAC ELF

The computer that Popular Electronics showed its readers how to build in 1976: an RCA CDP1802, programmed with eight switches and a button. This one has 4K of memory, the "Pixie" graphics of the ELF II, and a cassette deck.

## Use it

1. Open `cosmac_elf.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. Put RUN up. The television shows a picture, and the hex display shows the data switches. Hold IN to light Q.

| Control | What it does |
|---|---|
| RUN | up runs the program from 0000; down resets the processor |
| LOAD | up, with RUN down, is for keying in a program |
| IN | in load mode, stores the data switches at the next address |
| MP | up protects memory from being written |
| Data switches | a byte, for the program or to key in |

## Key in a program

This one lights Q and stays there:

| Byte | |
|---|---|
| `7B` | SEQ: turn Q on |
| `30` | BR: go to |
| `01` | address 01, this same instruction |

1. Put RUN and LOAD down, then LOAD up.
2. Set `7B` (0111 1011) on the data switches, and press IN. The hex display shows it. Do the same with `30` and `01`.
3. Put LOAD down, then RUN up.

It takes the place of the start of the demonstration program. Reset in the editor's toolbar brings that back.

## The cassette deck

The tape holds another picture for the television:

1. Put RUN down, and set the data switches to `02`.
2. Put RUN up, and press **PLAY** on the deck.
3. The hex display counts the pages, 04 to 07. After about six seconds the picture appears.

To record the picture in memory, set `01`, press **REC**, and then put RUN up. [Cassettes](../../docs/guide/4-front-panel.md#cassettes) says where the recording goes.

## For programmers

* `INP 4` reads the data switches, and `OUT 4` writes the hex display.
* `INP 1` turns the Pixie on, and `OUT 1` turns it off.
* EF4 is the IN button, and EF2 the sound from the tape. Q is recorded on it.

`build.py` makes `memory.bin`, the program that memory starts with, and the tape `picture.wav`.
