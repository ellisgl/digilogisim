# Digilogisim

Yet another digital logic simulator emulator, built in Rust. Besides being like the rest, the aim is to have the ability to simulate old computers near or at realtime speeds.

Circuits are built and debugged in an interactive simulator that is slower but fully detailed. They can then be compiled down to a native Rust program for full-speed runs.

> **Status:** in development, before 1.0. 0.31.1 is the latest release. The editor, the parts library, compiling to Rust and the browser version all work; what may come later is under [Future versions](#future-versions). See [docs/DESIGN.md](docs/DESIGN.md) for the architecture.

## Screenshots

The 6502 computer from [`examples/micro6502`](examples/micro6502), booted and typed on: a behavioral CPU, ROM, RAM, a text screen, a keyboard and a speaker, running at 60 FPS in the editor.

![The micro6502 example running, its text screen showing a title and typed text over the schematic](docs/images/micro6502.png)

The EGL80 from [`examples/egl80`](examples/egl80), a Z80 home computer that draws its own picture, running a program typed into its BASIC.

![The EGL80 example's screen, with a short BASIC program that prints the squares of 1 to 5, over the schematic](docs/images/egl80.png)

The same kind of circuit compiled and run on its own: `dls compile examples/ttl8/ttl8.ron --out ttl8 --build` writes a Rust program, and running it opens this window. TTL-8 is an 8-bit computer whose CPU is 7400-series chips; compiled, it keeps to real time, takes what is typed and says how it is doing.

![The compiled TTL-8 program in its own window, its screen showing a title and typed text, with the speed in the status bar](docs/images/compiled-app.png)

Debugging: the waveform viewer, following nets of the 8-bit computer from [`examples/sap1`](examples/sap1) as it is stepped.

![The sap1 computer in the editor with a waveform viewer below it](docs/images/waveforms.png)

A front panel hides the logic behind switches, lamps and buttons, as on the Altair 8800 from [`examples/altair8800`](examples/altair8800), and can be exported as a standalone app.

![The Altair 8800's front panel, running, with its status, data and address lamps above rows of switches](docs/images/altair8800.png)

A high-contrast theme at a larger UI scale, one of the accessibility settings.

![A counter circuit in the high contrast light theme, drawn larger](docs/images/high_contrast.png)

## Getting started

To try it without installing anything, open the editor in a browser: <https://ellisgl.github.io/digilogisim/> (File > Examples has the example circuits).

New to it? The [user guide](docs/guide/README.md) has tutorials that start from an empty circuit.

Have circuits made with Digital or Logisim already? File > Import brings them over: see [Importing from Digital and Logisim](docs/guide/importing.md).

Binaries for Linux (x86_64, and ARM64 from 0.30.0), Windows and macOS (Apple silicon and Intel; from 0.6.0) are on the [releases page](https://github.com/ellisgl/digilogisim/releases). From 0.28.0, the editor can look for a new version there once a day, if you let it, or when you pick **Help > Check for updates**. **Help > About** tells which version you have. It can install that version too, if it was unpacked from a download: the version before it is kept in the folder `previous`, with any example you had changed. For Debian 13, Ubuntu 24.04 and later there is also a package, for x86_64 from 0.28.0 and for ARM64 from 0.30.0: `sudo apt install ./digilogisim_VERSION_amd64.deb` (or `arm64`) puts `digilogisim` and `dls` on the path and the editor in the applications menu, with the examples in `/usr/share/doc/digilogisim/examples`. For a new version, install its package the same way. The macOS binaries are not signed, so macOS refuses to open them at first: run `xattr -d com.apple.quarantine dls digilogisim` in their folder once. To build from source, with a [Rust toolchain](https://rustup.rs/) installed (from 0.20.0 the binaries are built with [scripts/build-pgo.sh](scripts/build-pgo.sh) instead, which takes longer and makes programs that simulate faster). On Linux it also needs `pkg-config` and the headers for sound and game pads: on Debian and Ubuntu, `sudo apt install pkg-config libasound2-dev libudev-dev`. Then:

```sh
cargo build --release

# The editor: build circuits from the palette, wire pins by dragging, and
# press Space to run. F1 lists the keyboard shortcuts.
target/release/digilogisim examples/counter.ron

# Check a circuit for problems such as combinational loops
target/release/dls check examples/ring_oscillator.ron

# Simulate: set inputs (optionally at a time), print changes, write a waveform
target/release/dls run examples/half_adder.ron --until 100ns \
    --set in_a=1 --set in_b=1@50ns --trace
target/release/dls run examples/counter.ron --until 20us --vcd counter.vcd
gtkwave counter.vcd

# A 6502 computer with a text screen, keyboard and speaker: press Space,
# then click the screen window and type
target/release/digilogisim examples/micro6502/micro6502.ron

# A counter behind a minicomputer-style front panel: press P for the panel,
# I for the Interact tool, then set the switches and press LOAD
target/release/digilogisim examples/front_panel.ron

# Compile a circuit to a native program and run it in a window: TTL-8,
# whose CPU is 7400-series chips, keeps to real time (type on it). With
# `-- 1s`, it runs a second as fast as it can and reports the speed; with
# `-- --verify`, it compares itself with the interactive simulator.
target/release/dls compile examples/ttl8/ttl8.ron --out ttl8 --build
(cd ttl8 && cargo run --release)

# Compiled programs take other ROMs without being compiled again: here, or
# in the window's Machine menu
target/release/dls compile examples/BE-6502-SER/BE-6502-SER.ron --out ser --build
(cd ser && cargo run --release -- --rom ../examples/BE-6502-SER/wozmon.bin)

# The same as a web page, which any web server can host (needs wasm-pack)
target/release/dls compile examples/ttl8/ttl8.ron --out ttl8-web --web --build
python3 -m http.server -d ttl8-web

# Run the tests stored in circuit files (exits with status 1 on a failure)
target/release/dls test examples/*.ron

# Import a circuit made with Digital (github.com/hneemann/Digital), with the
# circuits it uses and their tests. What could not be brought over is listed.
target/release/dls import adder.dig --out adder --lib ~/Digital/lib

# The same for a project of Logisim or Logisim-evolution: each of its circuits
# becomes a file, here in the directory cpu. The editor does both too: File >
# Import. docs/guide/importing.md says what to expect.
target/release/dls import cpu.circ

# A plugin: chips written in Rust outside Digilogisim. The lfsr-noise
# plugin's examples are the editor and dls with it built in.
cargo run --release -p lfsr-noise --example digilogisim -- examples/plugins/lfsr-noise/noise.ron
cargo run --release -p lfsr-noise --example dls -- test examples/plugins/lfsr-noise/noise.ron
# The same plugin as a WASM module, loaded at run time (also in the
# editor: File > Plugins > Load plugin).
cargo build --release -p lfsr-noise --target wasm32-unknown-unknown --features wasm
cargo run --release -p dls-cli -- --plugin target/wasm32-unknown-unknown/release/lfsr_noise.wasm test examples/plugins/lfsr-noise/noise.ron
```

`digilogisim --help` lists the editor's options, and `dls --help` those of the command line tool.

See `dls run --help` for all options, and [examples/README.md](examples/README.md) for what to do with each example. The computers that run BASIC have manuals: [the EGL80's](docs/guide/basic-egl80.md) and [the 6502 computers'](docs/guide/basic-6502.md).

## Example computers

Each is one circuit to open, run and take apart. The editor has them under File > Examples, and so does the [browser version](https://ellisgl.github.io/digilogisim/).

Their wires are colored by what is on them, the same in every machine: **blue** for addresses, **yellow** for data, **purple** for clocks, **red** for resets, and **green** for control: reading, writing, and what is selected to do it.

| Example | What it is |
|---|---|
| [SAP-1](examples/sap1) | 8-bit microcoded computer with 16 bytes of RAM and a front panel |
| [TTL-8](examples/ttl8) | 8-bit computer built from 7400-series chips |
| [SLICE-16](examples/slice16) | 16-bit computer made of Am2900 bit slices, with its microcode in ROM, a front panel and a serial terminal |
| [EPROMMINT](examples/eprommint) | 8-bit CPU made of EPROM lookup tables, after the EPROMINT project |
| [micro6502](examples/micro6502) | 6502 with a text screen, keyboard and speaker |
| [BE-6502-LCD](examples/BE-6502-LCD), [BE-6502-SER](examples/BE-6502-SER) | Ben Eater's 6502 computer, with a character LCD, or with a serial port and BASIC |
| [BE-6502-SD](examples/BE-6502-SD) | The same with an SD card: BASIC's `LOAD` and `SAVE` keep programs on it, in files a PC can read |
| [EGL80](examples/egl80) | Z80 home computer of our own, after the ZX81: it draws its own picture and runs BASIC, with `SAVE` and `LOAD` on a cassette |
| [Sprite-80](examples/sprite80) | Z80 home computer of our own with a TMS9918A, an AY-3-8910 and a joystick, playing a game with sprites, a tune and noise |
| [Altair 8800](examples/altair8800) | Intel 8080 with the front panel's switches and lamps, and a serial terminal |
| [Altair 8800 with floppy disks](examples/altair_cpm) | The same with 64K and two 8-inch drives: it starts CP/M 2.2 from a disk |
| [COSMAC ELF](examples/cosmac_elf) | CDP1802 with a front panel, a hex display, CDP1861 graphics and a cassette deck |
| [i8008](examples/i8008) | Intel 8008 board with switches, LEDs and hex digits |
| [MCS-4](examples/mcs4) | Intel 4004 trainer with a hex keypad |

How fast each one runs is in [docs/BENCHMARKS.md](docs/BENCHMARKS.md#example-machines).

To build the browser version, install [wasm-pack](https://github.com/drager/wasm-pack) and run `scripts/build-web.sh`, then serve `web/` (for example `python3 -m http.server -d web`).

Development: `cargo test --workspace`, `cargo bench -p dls-parts` for the engine benchmarks, and `cargo bench -p dls-format` for the example computers. Measured speeds, and how to measure them, are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Goals

* **Accurate simulation**: 4-state logic (0, 1, X, Z), tri-state buses, per-part propagation delays, multiple clock domains, and combinational loop / oscillation detection.
* **No arbitrary width limits**: wires and buses of any width, tested to 2048 bits and beyond, without the fixed width cap of Logisim-evolution.
* **Real-time old computers**: a TTL 6502-class system with a behavioral CPU runs in the editor at hundreds of kHz with 60 FPS video ([`examples/micro6502`](examples/micro6502)); compiled, a 1 MHz computer whose CPU is 7400-series chips runs at about eight times real time ([`examples/ttl8`](examples/ttl8)).
* **Compile to Rust**: export a circuit as a standalone Rust program for full-speed runs, or as a web page.
* **Parts written in Rust**: any component can be built from gates *or* written directly in Rust (a CPU, a video chip, a UART), and both kinds can be mixed in one circuit.
* **Cross platform**: Linux, Windows, macOS, and the web (WASM).

## Non-goals

* Analog / SPICE-level simulation. Analog-ish parts (555 timer, speakers) are modeled by their behavior.
* Transistor-level simulation.

## Features

* **Editor**: modern UI with dark mode and accessibility features, color-coded wires and signals, undo/redo, copy/paste, aligning and spacing of parts, wire auto-routing, wires drawn by hand with square, 45 degree or round corners, and pictures of a circuit as SVG, PNG or PDF, in large print too.
* **Circuit structure**: subcircuits / hierarchy (also made from parts you select), parameterized bit widths, buses, bus taps (which work out their own direction), tunnels.
* **Debugging**: probes, waveform viewer, VCD export, a window on what each memory holds as the circuit runs, clock and single-step control (any number of cycles of a chosen clock), breakpoints on signal conditions.
* **Testing**: truth tables of a circuit or the parts you select, test vectors / truth-table tests, and a headless CLI to run them in CI.
* **Front panels**: build a user-facing interface (displays, lights, switches) that hides the logic behind it, and export it, compiled, as a standalone app.
* **External interfaces**: keyboard, mouse, audio output, serial, MIDI, Telnet-to-UART networking, file I/O.
* **Accessibility**: scalable UI and large icons / text, high-contrast themes, wire states shown by line style as well as color, keyboard-only editing, screen-reader support, large-print output.
* **Parts library**:
  * Gates, flip-flops, latches, registers, shift registers, counters, muxes / decoders, adders / ALUs, multipliers / dividers, shifters, random numbers, clocks, constants, power and ground symbols
  * RAM, ROM, and EEPROM (parallel, and the serial 24C series), with hex, Intel HEX and binary image loading; RAM and EEPROM can keep their contents between runs
  * 7400 series and 4000 series
  * Processors: 6502 / 65C02, Z80, Intel 4004, 8008 and 8080, RCA CDP1802, with supporting chips (6520, 6522, 6532, 6545, 6551, 6821, 6845, 6850, 8253, 8254, 8255, Z80 CTC, Z80 PIO, CDP1861, 4001, 4002, 4003)
  * AMD's Am2900 bit-slice family, to build a processor of your own ([guide](docs/guide/am2900.md)): Am2901 to Am2904, Am2909 to Am2911, Am2914, Am2918, Am2920 to Am2922, Am29705
  * 555 / 556 timers, and the 74123 one-shot
  * Displays: LEDs, LED matrices, 7-segment and hexadecimal digits, character and graphic LCDs, OLED, text screen, CRT / VGA monitor, the TMS9918A video processor; the TIL311 and MAX7219
  * The DS1307 clock and calendar
  * Speakers / buzzers, and the sound generators SN76489, AY-3-8910, AY-3-8912, AY-3-8913 and YM2149
  * Buttons and switches (stylable), with SPDT / DPDT contacts, relays, keypads and joysticks
* **Plugins**: custom components written in Rust, built in as crates ([`examples/plugins`](examples/plugins)) or loaded at runtime as sandboxed WASM modules.
* **File format**: text-based [RON](https://github.com/ron-rs/ron), versioned, readable in git diffs.

### Future versions

* More parts
* VHDL / Verilog export and import
* FPGA support, open-source toolchains first (Gowin, ECP5)
* A breadboard layout helper, for planning physical builds

### Why?

I want something that feels more modern and offers a lot more upfront. There are many simulators out there, some are forks that offer some neat features, but having 10 different simulators seems kind of annoying. There are other simulators that have a lot of potential, but development has seem to gone to the wayside.

## License

[BSD-3-Clause](LICENSE)

## Inspiration

* [rj45/digilogic](https://github.com/rj45/digilogic)
* [hneemann/Digital](https://github.com/hneemann/Digital)
* [tomcl/issie](https://github.com/tomcl/issie)
* [SebLague/Digital-Logic-Sim](https://github.com/SebLague/Digital-Logic-Sim)
* [logisim-evolution/logisim-evolution](https://github.com/logisim-evolution/logisim-evolution)
* [lawrancej/logisim](https://github.com/lawrancej/logisim)
* [Cornell CS 3410 (Spring 2015)](http://www.cs.cornell.edu/courses/cs3410/2015sp/)
* [Ben Eater's 8-bit breadboard computer](https://eater.net/8bit), a good benchmark circuit
* [Ben Eater's 65C02 computers](https://eater.net/6502)
* [Logic Circuit Simulator](https://cs.khanin.info/)
* [EPROMINT Project CPU](https://github.com/majsterkowanieinietylko/EPROMINT)