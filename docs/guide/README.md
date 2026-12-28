# Digilogisim user guide

Digilogisim is a digital logic simulator. You build circuits from gates, flip-flops, memories and whole chips, watch them run, test them, and compile them into programs that run as fast as the real hardware.

## What it looks like

The editor, running the 6502 computer from [`examples/micro6502`](../../examples/micro6502): its text screen is a window of its own, and typing in it goes to the circuit's keyboard.

![The micro6502 example running, its text screen showing a title and typed text over the schematic](../images/micro6502.png)

The EGL80 from [`examples/egl80`](../../examples/egl80), a Z80 home computer that draws its own picture, running a program typed into its BASIC.

![The EGL80 example's screen, with a short BASIC program that prints the squares of 1 to 5, over the schematic](../images/egl80.png)

The same kind of circuit compiled and run on its own: `dls compile examples/ttl8/ttl8.ron --out ttl8 --build` writes a Rust program, and running it opens this window. TTL-8 is an 8-bit computer whose CPU is 7400-series chips; compiled, it keeps to real time, takes what is typed and says how it is doing.

![The compiled TTL-8 program in its own window, its screen showing a title and typed text, with the speed in the status bar](../images/compiled-app.png)

Debugging: the waveform viewer follows nets of the 8-bit computer from [`examples/sap1`](../../examples/sap1) as it is stepped. Tutorial 2 builds up to this.

![The sap1 computer in the editor with a waveform viewer below it](../images/waveforms.png)

A front panel hides the logic behind switches, lamps and buttons, as on the Altair 8800 from [`examples/altair8800`](../../examples/altair8800), and can be compiled into a program of its own. Tutorial 4 builds one.

![The Altair 8800's front panel, running, with its status, data and address lamps above rows of switches](../images/altair8800.png)

One of the high-contrast themes, with the text and icons a step larger (both under View; `Ctrl +` makes them larger too).

![A counter circuit in the high contrast light theme, drawn larger](../images/high_contrast.png)

## Tutorials

Each tutorial builds on the one before it. Do them in order. The circuit each one ends with is in [`examples/tutorial`](../../examples/tutorial).

1. [A half adder](1-half-adder.md): place parts, wire them, try the circuit and test it.
2. [A counter](2-counter.md): clocks and buses, stepping and going back in time, waveforms, breakpoints and test scripts.
3. [Subcircuits](3-subcircuits.md): a circuit with ports used as a part, twice, in a full adder.
4. [A front panel](4-front-panel.md): a reset button, a panel with a plate and a title, and the circuit compiled into a program of its own.
5. [Circuit files and the command line](5-command-line.md): a circuit written by hand, checked, tested and run with `dls`.
6. [A chip written in Rust](6-plugins.md): a plugin, built as a WASM module and loaded into `dls` and the editor.

## Reference

* [Parts](parts.md): every part in the palette, with its settings and pins.
* [Building a processor from Am2900 chips](am2900.md): slices side by side, the sequencer, and writing microcode.
* [Importing from Digital and Logisim](importing.md): how to bring circuits over, what differs, and what to do about a part that is missing.

## BASIC

Three of the example computers run BASIC. These manuals teach it from the start:

* [EGL80 BASIC](basic-egl80.md): small and simple, on a home computer with a cassette deck.
* [BASIC on the 6502 computers](basic-6502.md): Microsoft's, with text, arrays and fractions, on Ben Eater's computer.

## Where else to look

* In the editor, F1 lists every keyboard shortcut.
* [The examples](../../examples/README.md): circuits to open and take apart, from a half adder to computers built from 7400-series chips, and how to use each one.
* [DESIGN.md](../DESIGN.md) describes the file format, the simulator and the editor in depth.
