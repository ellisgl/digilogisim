# Digilogisim user guide

Digilogisim is a digital logic simulator. You build circuits from gates, flip-flops, memories and whole chips, watch them run, test them, and compile them into programs that run as fast as the real hardware.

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

## Where else to look

* In the editor, F1 lists every keyboard shortcut.
* [`examples/`](../../examples) has circuits to open and take apart, from a half adder to computers built from 7400-series chips.
* [DESIGN.md](../DESIGN.md) describes the file format, the simulator and the editor in depth.
