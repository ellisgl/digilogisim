# Altair 8800 with floppy disks

An Altair 8800 as an office of 1980 had it: 64K of memory, two 8-inch floppy disk drives, and CP/M 2.2, the operating system that came before DOS. It starts from the disk in drive A.

![CP/M's files listed in the terminal, over the Altair's front panel](../../docs/images/altair_cpm.png)

## Start it

1. Open `altair_cpm.ron`, set the speed to **1 s/s (real time)** and press Space.
2. Press P for the front panel, and pick the Interact tool.
3. The address switches are at `FF00`, where the boot ROM is. Press EXAMINE, and then RUN.
4. After about two seconds of the computer's time, the terminal shows CP/M's prompt, `A>`. Click the terminal, and type `DIR` to see what is on the disk.

The editor runs this machine at about a quarter of its real speed. [Compiled](../../docs/guide/4-front-panel.md#compile-it-into-a-program), it keeps to real time, and is much nicer to use.

The rest of the front panel works as on the [other Altair](../altair8800), which has a page about it.

## CP/M in short

| Type | To |
|---|---|
| `DIR`, `DIR *.ASM` | list the files, or some of them |
| `TYPE HELLO.ASM` | show a text |
| `B:` | go to drive B; `A:` goes back |
| `REN NEW.ASM=OLD.ASM` | give a file another name: the new one is first |
| `ERA OLD.ASM` | erase a file |
| `STAT` | see how much room is left; `STAT *.*` shows the size of each file |
| `PIP B:=HELLO.ASM` | copy a file to drive B; `PIP B:=*.*` copies them all |
| `ED HELLO.ASM` | change a text, a line at a time |
| `FORMAT B` | make a blank disk ready |

* **Ctrl-C** at the prompt starts CP/M afresh. **Backspace** takes back a letter.
* The computer listens only when it waits for you. Letters typed while it prints or reads the disk are lost.
* You can paste several commands at once, or a program into `ED`: each line waits for the prompt. The top of the terminal shows how much is left, with a button to stop it.

## Write a program

`HELLO.ASM` is a small program in the 8080's assembly language:

1. `ASM HELLO` translates it, to `HELLO.HEX`. It takes about ten seconds, as it did then.
2. `LOAD HELLO` makes `HELLO.COM` of that.
3. `HELLO` runs it.

To change it, type `ED HELLO.ASM`. ED works on lines it has in memory:

| Type | To |
|---|---|
| `#A` | get the whole text from the disk |
| `B#T` | see it all |
| `B` | go to the first line; `5L` goes 5 lines down, and `-5L` up |
| `K` | remove this line |
| `i` | write new lines before this one, up to Ctrl-Z; with a capital `I`, they become all capitals |
| `E` | save it and leave; `Q` leaves without saving |

## Disks

Click a drive on the front panel to change its disk. Yours and the example's own image are never changed: what the computer writes is kept in a disk image of its own, in [your data folder](../../docs/guide/4-front-panel.md#the-examples-save-files). [Floppy disks](../../docs/guide/4-front-panel.md#floppy-disks) has more about that.

* **A blank disk**, such as the one in drive B at first, has to be formatted: type `FORMAT B`. That takes about 45 seconds of the computer's time, and puts CP/M on it too, so you can start from it.
* **After you change a disk**, press Ctrl-C at the prompt before you write to it.
* **`Bdos Err On B: Bad Sector`** means that a disk is not formatted, or that it is write-protected. Press Ctrl-C to go back to the prompt.
* **`Bdos Err On B: Select`** means that there is no disk in the drive. Press any key.

Disk images made for the Altair's 8-inch drives work too, such as [those Mike Douglas collected](https://deramp.com/downloads/altair/software/8_inch_floppy/). Those for CP/M 2.2 can be read and written in drive B. To start from one, whatever system is on it, put it in drive A, press STOP, set the switches to `FF00`, and press EXAMINE and RUN.

## How it is made

| File | What it is |
|---|---|
| `boot.asm` | the boot ROM: it reads a program from the first tracks of drive A, as the MITS one did |
| `bios.asm` | what CP/M needs to know about this computer: the terminal and the drives |
| `start.asm` | moves CP/M to its place, once it is read |
| `disk/` | `FORMAT` and `HELLO`, our own programs on the disk |
| `cpm/` | CP/M 2.2 itself, by Digital Research: the source of its core, and its programs, under the terms in [cpm/LICENSE](cpm/LICENSE) |

`build.py` assembles these, makes the disk (`cpm.dsk`) and generates the circuit. Its first lines describe the design.
