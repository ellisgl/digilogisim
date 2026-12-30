# Importing from Digital and Logisim

Circuits made with [Digital](https://github.com/hneemann/Digital) (`.dig`), and projects of Logisim and [Logisim-evolution](https://github.com/logisim-evolution/logisim-evolution) (`.circ`), can be brought over. The result is ordinary circuit files, to change, test and compile like any others. The original is only read, never changed.

## Import a file

In the editor:

1. Choose **File > Import...** and pick the file. A window shows how many circuits it holds, and lists what is not as it was. Nothing is written yet.
2. Check **To folder**. Each circuit becomes a file there: the main one, those it uses, and in `parts` small ones for parts that we build from several.
3. If the list says that a circuit it uses was not found, choose **Look in a folder...** and pick the folder it is in. For Digital's own library, that is `lib` in the folder Digital is installed in.
4. Press **Import**. The main circuit opens, and the list stays, so that you can go through it. Click a file's name to open it.

In the browser version, pick the file and all those it uses together. The result is kept only until you close the page, so use **Download all** to keep it.

On the command line:

```sh
dls import cpu.circ                                    # into the folder cpu
dls import adder.dig --out adder --lib ~/Digital/lib   # looks for circuits in lib too
```

## Read the list

* A **problem** has to be mended before the circuit works: a part that is missing, or a file that was not found.
* A **note** says what was made differently or left out. Often there is nothing to do.

## Get it running

**Set the clock.** Logisim's files do not say how fast a clock runs, so it is set to 500Hz, which is slow for a computer. Click the clock and change its **Frequency**. For a large circuit, 100kHz is a good start: the parts have delays here, and the slowest path has to fit between two edges. A clock from Digital keeps its own frequency, up to 1MHz. If Digital's clock was worked by hand, it is a switch here. To have it run, put a Clock in its place.

**Load the program.** What a ROM holds comes along if it is in the file. RAM contents are often not: people load them by hand each time. Click the memory, empty its **Contents**, and give the image in **Image file**. Or put the words themselves in **Contents**: it can have one or the other. A memory with extra pins may be in a circuit of its own in `parts`: open that one. The images that Logisim saves can be used as they are: `v2.0 raw` and `v3.0 hex words`.

**Fill it up.** An imported memory starts as zeros where the file says nothing, as in Logisim and Digital. But if the image or contents you give it are shorter than the memory, the rest is unknown (X), as after switching on a real chip. If a program reads such words, add zeros to the end of the contents: `256*0` stands for 256 of them.

**Reset it.** Registers in both programs start at 0, and so do ours. But a flip-flop built from gates starts unknown here. Press the circuit's reset, and keep it pressed for at least one clock tick.

## When a part is missing

A part that we do not have becomes an empty subcircuit with the same pins and wires, so the rest stays as it was. Its file is in the folder `parts`. You can:

* build the part: open that file, and put parts between its ports. Everything that uses it then works.
* put another part in its place, such as our `text_screen` for a TTY. Its pins are not the same, so it needs some wiring of its own.
* leave it, if the rest works without it. That is often so for a display.

These are missing:

| From | Parts |
|---|---|
| Logisim | TTY, Keyboard, DIP switch, Joystick, RGB LED, LED bar and other special inputs and outputs, PLA, Digital Oscilloscope, the 7400 chips of Logisim-evolution, FSM Entity, dual-ported RAM, parts from Java libraries (`.jar`), VHDL |
| Digital | FETs, diodes and fuses, bus splitter, graphics cards, Terminal, Keyboard, VGA, MIDI and network parts, dual-ported RAM with asynchronous reading, EEPROM, register file, lookup table, bit counter, Break and Stop, VHDL and Verilog |

Digital's circuits that are made by a program inside them are imported as they were drawn, without running the program.

## What is different

### In both

* **Parts take time.** A gate takes 10ns here, and wires and subcircuits nothing. Digital waits until everything has settled, and Logisim counts steps, some of them for the pins of each circuit. This matters only where two signals race: see [below](#if-it-does-not-work).
* **Wires are drawn anew.** Parts keep their places, spread out where ours are larger, and the wires find their own way.
* **Hex digits are probes**, which show the value in the same way.
* Random numbers are others.

### Logisim

* An open gate input is left out, as Logisim does. An open input of a circuit counts as 0 in files of Logisim-evolution before 4.0, as it did there. Otherwise it is held at the value that has no effect, and a note says so.
* The clear pin of a RAM does nothing.
* An S-R flip-flop with both inputs at 1 toggles here.
* A Power-On Reset gives no pulse: add a button.
* The look of a subcircuit is not kept, only its pins.

### Digital

* The tests come along, except those that load a program or set a memory first. Press **Ctrl+T** to see and run them, or use `dls test`.
* Flip-flops built from gates start unknown, so a test that never resets them fails here.
* The contacts of a relay take 10ns to move, where Digital's take no time. Change its **Delay** for those of a real one, some 5ms.

## If it does not work

* **Everything is unknown (X).** Reset the circuit. If that does not help, look for the first unknown net after the reset, going back from the output. It is often a RAM without contents, or an instruction read from one.
* **It works in Logisim, but a register takes the wrong value.** Look for a clock and its data, or its enable, that change at the same time. Give the part that makes the clock a longer **Delay** in Properties, such as 50ns, so that the data are there first.
* **There are warnings about contention.** One part starts to drive a bus a moment before another lets go. If it lasts only for some 10ns after a clock edge, it does no harm.
* **It gets no further at a fast clock.** Try a slower one.

## What was tried

These projects of others were imported and run, and gave the results that they should:

| Project | Made with | What ran |
|---|---|---|
| [Digital](https://github.com/hneemann/Digital)'s example processor, 16-bit | Digital | its self-test, and Fibonacci by recursion |
| [MIPS-CPU](https://github.com/yuxincs/MIPS-CPU), single cycle and two pipelines | Logisim 2.7 | its benchmark |
| [Logisim-RISC-V](https://github.com/leijurv/Logisim-RISC-V), 32-bit | Logisim 2.7 | a program compiled from C |
| [MSW](https://github.com/Theldus/MSW), 16-bit | Logisim 2.7 | Fibonacci, and powers of two |
| [computer-8bits](https://github.com/leonicolas/computer-8bits) | Logisim-evolution 2.15 | its three programs |
| [logisim-discrete-CPU](https://github.com/eddiewastaken/logisim-discrete-CPU), an 8-bit CPU of gates only | Logisim-evolution 2.14 | Fibonacci, with a longer delay in the decoder of its RAM |
