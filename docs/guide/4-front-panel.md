# Tutorial 4: a front panel

A schematic shows how a circuit works. A **front panel** shows only what someone using it needs: its displays, lights, switches and buttons, laid out like the front of a real machine, with the wiring hidden. The parts on a panel are the same parts as on the schematic. A switch flipped on the panel is flipped on the schematic too.

In this tutorial you give the counter from [tutorial 2](2-counter.md) a reset button and a front panel, play it, and compile it into a program of its own. The panel looks like this:

![The counter's front panel: a title, the count and a red reset button on a navy plate](images/counter_panel.png)

## Add a reset button

Open your `counter.ron` from tutorial 2, and save it as `counter_panel.ron`.

1. Place a **Button**, from Inputs, below the register, and name it `reset`. A button gives 1 while it is held down, and 0 otherwise.
2. In Properties, set its **Style** to **Lit button** and its **Color** to **red**. A style changes only how a switch or button looks.
3. Wire the button to the register's `clr` pin. While `clr` is 1, the register holds 0, whatever its clock does.

## Slow it down

The clock ticks a million times a second. That suits a test, but nobody can watch a count that fast. Make it tick twice a second instead:

1. Select the clock, set its **Frequency** to `2Hz`, and press Enter.
2. In the toolbar, open the speed menu, which shows `10us/s`, and choose **1 s/s (real time)**. Simulated time now passes as fast as real time.

The test from tutorial 2 now fails, because the count no longer reaches 5 in 5 microseconds. That is what tests are for. Press Ctrl+T, click **Run all** to see it fail, then open the test and change `Run("5us")` to `Run("2500ms")`. The clock first rises at a quarter of a second, then every half second, so it rises 5 times in 2.5 seconds. Click **Apply** and **Run all**, and the test passes again.

## Put parts on the panel

1. Press **F** so the whole circuit shows. Then click the `count` probe, and Shift-click the `reset` button, to select both.
2. Properties says **2 parts selected**. Click **Put on the front panel**.
3. Press **P**, or click **Front panel** in the toolbar. The panel shows the two parts, side by side.

To put a single part on the panel, or take it off, use the **On the front panel** checkbox in its Properties.

On the panel, drag parts to arrange them. Delete takes a part off the panel, but keeps it in the circuit. P goes back to the schematic.

A switch or button with more than one bit is drawn as a row of them, one per bit. **Spacing** in its Properties leaves room between them, in grid squares, and **Group** leaves that room only after every so many, counted from the right: spacing 1.5 and group 3 give the groups of three of an octal front panel, which is how a row of several colors already colors itself.

An LED's **Size** draws it small, medium or large; in the file, `size` can also be a number of grid squares across. An LED matrix and a 7-segment display take a `size` too, among their chip settings: it sets how far apart the matrix's LEDs are, and how tall the digits are.

## Label the parts

Under each part, the panel shows its name. To show something else, select the part on the panel and type into **Panel label** in Properties:

1. Select the probe, set its Panel label to `COUNT`, and press Enter.
2. Set the button's Panel label to `RESET`.

Clear a Panel label to show nothing under the part. **Label at** puts the label above the part, or to its left or right, instead of under it.

## Add a plate and a title

On the panel, the palette offers only the **Drawing** group: text and shapes, to make a panel look finished. Drawings take no part in the circuit. The schematic can have its own too, for notes and frames around groups of parts.

1. Click **Rectangle**, then click the canvas above and to the left of the parts.
2. In Properties, set its **Width** and **Height** so that it frames both parts and their labels: 16 by 11 grid squares does it here. Tick **Filled**, and set its **Color** to **navy**. Drawings are drawn behind parts, so the parts sit on the plate.
3. Click **Text**, and click near the top left of the plate.
4. In Properties, replace `Text` with `4-bit counter`, and set its **Size** to 1.5. Size is the height of a line of text, in grid squares.

To change a drawing later, click it: on its outline, or anywhere on text or a filled shape. Drag it to move it, or select it and press Delete.

## Play it

1. Click **Interact** in the toolbar.
2. Press **Space** to run. The count goes up twice a second.
3. Hold the **RESET** button down with the mouse. The count goes to 0, and stays there until you let go.

## Give a button a key

A button or switch on the panel can have a key that works it.

1. Pause with **Space**, and pick the **Edit** tool.
2. Select the button on the panel. In its Properties, beside **Key**, click **Set...** and press **R**.
3. Tick **Shown on the panel**, and the label becomes `RESET (R)`.
4. Run the circuit again, and hold **R** down.

A push button is held as long as its key is, and a switch flips when its key is pressed. **Pad button** does the same for a button of a game pad, or press that button in place of the key at step 2.

The keys work while the circuit runs, in the editor and in the compiled program. In the editor, such a key then does nothing else: if you give a button the Space key, pause with the toolbar instead. They stop working while you type to the circuit's keyboard or a terminal. In the compiled program, click an empty part of the panel to use them again.

A row of switches and a keypad have a key for each switch or key. Under **All keys**, click **Set in turn...** and press them one after another, from left to right and top to bottom; Esc leaves the rest as they are. Below it, each can be set on its own. They cannot have game pad buttons. A keypad has one key down at a time: the last you pressed. **Shown on the panel** puts a row's keys after its label, and a keypad's in the corners of its keys.

Versions of Digilogisim before 0.26.0 cannot open a circuit that has keys, and those before 0.27.0 cannot open one with keys for a row of switches or a keypad.

Save the circuit. The finished file, without the key, is [`examples/tutorial/counter_panel.ron`](../../examples/tutorial/counter_panel.ron). [`examples/front_panel.ron`](../../examples/front_panel.ron) is a bigger panel, in the style of a 1970s minicomputer.

## Compile it into a program

`dls compile` turns a circuit into a Rust program that runs it as fast as it can, or in real time, without the editor. The program's window shows the circuit's front panel, its screens, and a terminal for each serial port: click a terminal to type to it. You need [Rust](https://rustup.rs/) installed, and on Linux `pkg-config` and the headers for sound too (on Debian and Ubuntu, `sudo apt install pkg-config libasound2-dev`):

```sh
dls compile counter_panel.ron --out counter-app --build
cd counter-app
cargo run --release
```

The first build takes a few minutes. The program can then be copied and run anywhere, with no other files.

The program is built from Digilogisim's source code, which a download has in its `source` folder: keep that folder beside `dls` and the editor. If you built Digilogisim yourself, it uses the source you built it from. To use the source in another folder, which must be of the same version, add `--crates` and the folder, or choose it under "Digilogisim source" in the editor's Compile window. Building a program again needs the source where it was when you compiled the circuit; if you have moved or deleted it since, as after an update, compile the circuit again.

The program treats every gate and chip as equally quick, which is what makes it fast, and is right for most circuits. Some depend on one part being quicker than another, or on a gate swallowing a short pulse. `dls compile` tries your circuit for a moment before it writes the program, and if it goes wrong without its parts' own delays, the program has them. It then says so, and runs about half as fast. It cannot try what only happens later, or once you press a button. If a program behaves differently from the editor, check it with `cargo run --release -- --verify`, or compile it again with `--timing delays`.

Above a terminal's text, here and in the editor, are its controls:

* **The speed.** Pick one of the usual baud rates, or **Auto**, which goes by what the circuit sends. The part's `baud` parameter sets what it starts with.
* **The color.** **Green**, **Amber** or **White** shows the text on black, as the monitors of the time did; **Plain** has the window's own colors. The choice lasts until you close the window; to keep it with the circuit, set the part's `color` parameter.
* **Send file…** types a text file, such as a BASIC program, to the circuit. It waits for each character to come back before it sends the next, and before each line for the circuit to show its prompt again, as many computers lose what is typed while they print or read a disk. A prompt it has not seen before takes two seconds. If the circuit stays silent without showing one, the text goes on after 15 seconds. A circuit that sends nothing back gets a pause after each character and line instead. Pasted text goes the same way. **Stop** drops what is left.
* **Capture** keeps what the circuit sends from then on, and **Save…** puts it in a file. To save a BASIC program, press Capture, type `LIST`, then save.

If your circuit has a joystick or a mouse, the program's window has a pad for it at the bottom, as the editor's windows for them do. The keyboard plays the joystick: the arrow keys steer and **Z** fires, and the pad says which other keys a game controller has. If the circuit has a keyboard or a serial terminal too, typing goes there until you click the joystick's pad; click the screen or the terminal to type again. **Joystick** in the menu bar puts the pads away, and the keys still work.

A game pad, such as an Xbox one, plays the joystick too, in the editor, the program and the browser. Plug it in at any time. The D-pad or the left stick steers, and an analog joystick follows the stick; **A** fires, and a game controller's other buttons are the pad's of the same name. With more than one joystick in the circuit, the first game pad plays the one you clicked last. It works while the circuit's window is the one in front. In a browser, press a button on the pad first: pages are not told of it before that.

On Linux, building a program for a circuit with a joystick needs the headers of libudev (`libudev-dev` on Debian and Ubuntu) for this. To do without them and game pads, build it with `cargo build --release --no-default-features`.

If your circuit has a ROM, the program can start it with another image without being compiled again. In the window's **Machine** menu, open the memory and pick **Load image…**, or drop the file on the window (not on Linux under Wayland, where windows do not take dropped files yet). The machine starts again with it, its switches as they were; **Back to** returns to the image it was compiled with, and **Restart** starts the machine again as it is. From the command line, `--rom` does it:

```sh
my-computer --rom other.bin
my-computer --rom monitor=other.bin --rom font=big.bin
```

With several memories, say which by the part's name, as in the second line. As in the editor, an image whose name ends in `.bin` is read as bytes, and any other as text: hexadecimal words, or an Intel HEX file as assemblers write them. The addresses in an Intel HEX file may be the computer's: a 32 KB ROM that the computer sees at `8000` takes what the file has there. In a memory with more than 8 bits to a word, bytes are taken low byte first, unless its **Byte order** in the Properties panel says otherwise.

### A ROM on the front panel

Put a ROM on the front panel, and it shows as a chip in a socket with the name of its image. Click it to change the image, in the compiled program and, with the Interact tool, in the editor. In the editor a click on the ROM in the schematic does the same.

* **Load image…** starts the circuit again with another image. It is not written into the circuit's file: it stays until you close the circuit or the program. To change the image for good, set **image** in the ROM's Properties.
* **Back to** returns to the circuit's own.
* An EEPROM can also be write-protected here, and one that keeps its contents can forget what was written to it.

This works for the ROM part, the 28C256, the 24C EEPROMs and the 4001. Those inside a subcircuit cannot be on the panel; a compiled program has them in its Machine menu.

### Looking into a memory

To see what a memory holds, double-click it in the schematic, or select it and click **Show contents** in its Properties. **View > Memories** lists the memories in the circuit, also those inside subcircuits. The window stays open while the circuit runs, and you can have several open.

* Each row starts with its address. Addresses and words are hexadecimal, and bytes are also shown as text at the end of the row. `XX` is a byte that is not known, such as one in a RAM that nothing was written to yet.
* The word the circuit is reading or writing is marked, and the line at the bottom has its address and what it holds. When the memory is not in use, its address is only underlined.
* **Go to** takes you to an address, such as `1FFC`. **Follow** keeps the word that is in use in view.

This works for the ROM and RAM parts, the 62256, the 28C256, the 24C EEPROMs and the DS1307 clock chip. Chips with a memory of another kind inside, such as the 4001 and 4002 or a processor, cannot be looked into yet.

The window only looks: you cannot change the contents in it. With the Interact tool, a double click on a ROM in a socket does not open it, as a click there is for changing the image; use the View menu.

### Memory that lasts

A RAM forgets everything when the circuit stops, unless it has a battery, and an EEPROM never does. To have a memory keep what is written to it, select it in the editor and turn on **Keep contents** in its Properties. It then has a save file, and starts with it the next time, in the editor and in the compiled program:

* **Your image files are never changed.** What the circuit writes goes to the save file, beside the circuit's file or the compiled program and named after both: `my-computer.eeprom.1a2b3c4d.save.bin`. The number stands for the image the memory started with, so each image has a save file of its own. If you load another image, or change the one you have, the memory starts with that, and what was written over the old one is there again when you go back to it.
* It is saved every two seconds or so while the circuit runs, and when you close it. In the editor, Reset and edits start the circuit again as switching the power off and on does: the memory keeps what it holds.
* To go back to the original, pick **Simulation > Forget kept memory** in the editor, or **Forget what was written** under the memory in the program's Machine menu. The save file is not deleted: it is renamed to end in `.save.old.bin`, in place of an earlier one.
* **Write-protected**, in an EEPROM's Properties and in the Machine menu, lets the circuit read it but not write to it.

#### The examples' save files

Those of the example circuits are not beside the circuit, as the next version of Digilogisim comes with a new `examples` folder. The editor keeps them in your own data folder, in `examples` and the example's name:

* Linux: `~/.local/share/digilogisim`
* Windows: `%APPDATA%\Digilogisim\data`
* macOS: `~/Library/Application Support/Digilogisim`

Save files that versions before 0.28.0 put beside an example are copied there when you first open it.

#### Use a save file elsewhere

A save file is a plain binary image (low byte first, whatever the memory's byte order), so you can also load it as one. If you run the program with `cargo run`, it is in cargo's `target` folder, and `cargo clean` deletes the save files there with it; `--saves` keeps them in a folder you choose:

```sh
my-computer --saves ~/my-computer
```

In a browser, the page's own storage holds them, until you clear the site's data. Tests, `dls run`, and a compiled program given a time to run or `--verify` always start with the circuit's own contents, and keep nothing.

### SD cards

An `sd_card` part is a slot with a card in it. Its `image` parameter is the file with what the card holds, such as one made from a real card; without one, the card is empty. What the circuit writes is always kept, the way a kept memory is, and the image is never changed. The save file is itself a whole card image, `my-computer.card.1a2b3c4d.save.img`, so you can open it on your computer with the programs that read card images.

You can change the card while the circuit runs, from its menu in **Simulation** in the editor or **Machine** in the compiled program:

* **Insert** another card image (or drop the file on the window). The card you take out keeps what was written to it, and has it when you put it back.
* **Eject** the card, and the slot is empty.
* **Write-protected** is the little switch on a card's side.

A card slot on the front panel shows its card, and a click on it opens a window with the same controls. In the editor that takes the Interact tool, and works on the schematic too.

The [BE-6502-SD](../../examples/BE-6502-SD) example is Ben Eater's 6502 computer with a card slot. Its BASIC has the programs `HELLO`, `GUESS`, `LCD` and `SINE` on the card:

| Type | To |
|---|---|
| `LOAD "$"` | list the files on the card; the program in memory stays |
| `LOAD "HELLO"` | load `HELLO.PRG`, and then `RUN` it |
| `SAVE "MINE"` | save the program in memory as `MINE.PRG`, over the old one if there is one |
| `VERIFY "MINE"` | compare the file with the program in memory |

Names are up to eight letters and digits, with an extension of up to three if you give one. The card can be any in the FAT16 format, the usual one for cards of up to 2 GB, and files are the Commodore 64's program files, whose BASIC this one is.

### Floppy disks

An `FD-400` part is an 8-inch floppy disk drive with a disk in it, and the `88-DCDD` is the controller that the Altair 8800 has for up to 16 of them. Connect the controller's `to_drives` and `from_drives` to those of each drive, and give every drive an `address` of its own. The controller's registers are the real one's, so programs written for the Altair's drives work.

A drive's `image` parameter is the file with what the disk holds: 77 tracks of 32 sectors of 137 bytes, 337,568 bytes in all, as other Altair simulators use and often call `.dsk`. Without one the disk is blank. A blank disk has to be formatted before a program can read it.

A drive has the same menu as a card slot, and on the front panel it shows its disk. Click it to insert another, eject it, or write-protect it. **Insert blank disk** puts in a new one; what you wrote to the last blank disk is not lost, as its save file gets a number: `my-computer.drive.1.save.dsk`. What the circuit writes is always kept, and your image is never changed. The save file is an image of the whole disk, `my-computer.drive.1a2b3c4d.save.dsk`, which you can put in again or use in another simulator.

The [Altair 8800 with floppy disks](../../examples/altair_cpm) has two drives. It starts CP/M 2.2 from the first, and its `FORMAT B` formats a blank disk in the second.

### Cassettes

A `cassette` part is a deck with a tape in it. A circuit records on it with the `in` pin and hears it on `out`. Its `image` parameter is a WAV file with what is on the tape, such as a recording of a real one; without one, the tape is blank, and `minutes` long.

The deck has a window of its own in the editor (**View > Show cassette decks** reopens one you closed), and is under the menu in the compiled program's window. It says what the deck is doing or waiting for, and has these controls:

* **Insert tape…** puts in another WAV file, and **Eject** takes the tape out.
* **Insert blank tape** puts in an empty one. A recording on the last blank tape is not lost: its save file gets a number, as in `my-computer.deck.1.save.wav`, and **Insert tape…** puts it in again.
* **Save tape as…** writes the whole tape to a WAV file with a name you choose, once there is something on it. That file is then the tape in the deck.
* **Record**, **Play** and **Stop**. A deck whose `motor` parameter is `remote` only turns while its `motor` pin is high too, so that the circuit can start and stop it.
* **Rewind** goes back to the start of the tape. Drag its position to wind it anywhere else.

On a front panel the deck shows its cassette, a counter and the keys REC, PLAY, REW, STOP and EJECT, which is INSERT while there is no tape in it. In the editor they work with the Interact tool, and its window is closed until you click the cassette, or insert a tape.

What is recorded is kept as what is written to an SD card is: your WAV file is never changed, and the save file is a WAV file of its own that you can play. Its name is made from the circuit's, the deck's and, unless the tape was blank, a number for the tape: `my-computer.deck.save.wav` or `my-computer.deck.1a2b3c4d.save.wav`. The deck's window shows it. To have a recording under a name of your own, use **Save tape as…**; if you record more on that tape, save it again.

Two examples have a deck. On the [EGL80](../../examples/egl80), the computer runs the motor:

1. Type `SAVE "MINE"`, press **REC** on the deck, and then press Enter. The picture is gone while the tape turns, and comes back when the program is on it.
2. To load it, wind the tape back, type `LOAD "MINE"`, press **PLAY**, and then press Enter. `LOAD` on its own takes the next program on the tape. The space bar stops either.

On the [COSMAC ELF](../../examples/cosmac_elf), the tape holds the picture on the television. Set the data switches to `02`, put RUN up and press **Play**: the hex display counts the pages, `04` to `07`, and after about six seconds of the circuit's time there is another picture. With `01` it records the one it has; press **Record** first.

### From the editor

The editor can compile too: **File > Compile...** writes the program for the circuit you have open (saved first), to a folder you choose, and can build it for you. It is the same program either way. **Timing** is what `--timing` is on the command line.

### For a browser

With `--web`, `dls compile` writes the circuit as a web page instead: the same fast program, built to WebAssembly, and an `index.html` that runs it. Building it needs [wasm-pack](https://github.com/wasm-bindgen/wasm-pack) and Rust's WebAssembly target as well:

```sh
cargo install wasm-pack
rustup target add wasm32-unknown-unknown
dls compile counter_panel.ron --out counter-web --web --build
```

The `counter-web` folder is then a small website: `index.html` and the program in `pkg/`. Put it on any web server, or try it on your own computer with `python3 -m http.server` in the folder and <http://localhost:8000>. A browser will not run it opened as a file. The page shows the front panel, screens and terminals as the program's window does, and keeps to real time where the browser is fast enough. In the editor, pick **Web** under **How** in **File > Compile...**.

Run the program with a time, such as `cargo run --release -- 10s`, and it runs that much of the circuit as fast as it can, with no window, and reports how many times faster than real time that was.
