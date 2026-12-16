# Digilogisim Roadmap

Milestones are ordered by dependency. Each one ends with something that can be used and tested. Architecture details are in [DESIGN.md](DESIGN.md).

## M0: Core engine (headless) ✅

The foundation. No GUI.

- [x] Cargo workspace and crate layout (`dls-core`, `dls-parts`, `dls-format`, `dls-cli`)
- [x] 4-state value type with arbitrary widths (inline up to 64 bits, heap-allocated beyond)
- [x] Wire resolution: multiple drivers, `Z`, contention to `X` (reported as a diagnostic), pull-up / pull-down
- [x] Netlist: components, pins, nets, width checking
- [x] Event-driven engine: priority queue with delta cycles, picosecond time, per-part rise/fall delays, inertial and transport delay modes
- [x] Component trait
- [x] Basic parts: gates (any input count and width), inverter, buffer / tri-state buffer, constant, input, clock, pull-up / pull-down, adder, register
- [x] Multiple independent clocks
- [x] Static combinational loop detection (strongly connected components)
- [x] Run-time oscillation detection (zero-delay loops and free-running oscillation)
- [x] RON file format with a version header
- [x] CLI: `dls check` and `dls run` (stimulus with `--set`, `--trace`, final values)
- [x] VCD export
- [x] Benchmarks running in CI: inverter chain, 64 / 2048 / 65536-bit accumulators
- [x] CI: tests on Linux / Windows, rustfmt, clippy, WASM build check (macOS moved to M6)

**Done when:** a hand-written RON circuit runs from the CLI and its VCD opens correctly in GTKWave. ✅ (checked with GTKWave's `vcd2fst`)

**Baseline performance** (release build, one core): about 5–10 million events per second on 1–64-bit circuits, about 6 million per second with 2048-bit values.

**Carried forward:**
- Building a circuit costs about 2µs per part (1M parts: about 2.4s), mostly name hashing and allocation. Optimize when the editor needs faster loads.
- The event queue is a binary heap. Try a time wheel during the M3 performance pass.

## M1: Minimal editor ✅

- [x] egui app shell (desktop first; keep the WASM build compiling)
- [x] Canvas: pan, zoom, grid
- [x] Place, move, rotate and delete parts; draw wires (pin to pin, auto-routed)
- [x] Undo / redo, copy / paste
- [x] Run / pause / step controls
- [x] Live wire coloring by state (0 / 1 / X / Z / bus value)
- [x] Input switches, buttons, LEDs (and probes)
- [x] Save / load RON
- [x] Dark mode
- [x] Accessibility baseline: UI scale (larger text and icons), high-contrast themes, wire states shown by line style as well as color, colorblind-safe palette, keyboard navigation

**Done when:** a 4-bit counter can be built, saved, reloaded and run in the GUI. ✅ (`build_save_reload_and_run_a_counter` in `crates/dls-gui/tests/editor.rs` does this through the UI)

**Carried forward:**
- Wiring needs the mouse. Add keyboard wiring (pick a pin, then a target pin) for keyboard-only editing.
- Shortcuts are fixed; make them rebindable.
- Scale part symbols and wire thickness separately from canvas zoom.
- Screen readers get labelled menus, panels and fields, but not yet a text description of the canvas (the selected part and its connections).
- Manual wire waypoints, and bus value labels placed clear of other wires.
- The web build compiles but does not start an app yet; wire up `eframe::WebRunner` and file loading in M6.
- Edits restart the simulation at time 0. Keep state across edits that do not change the netlist.

## M2: Building real circuits

- [x] Subcircuits / hierarchy, with instance paths in errors and probes
- [x] Parameterized subcircuits (width, delay)
- [x] Buses, splitters / mergers, tunnels / labels
- [x] Flip-flops (D, JK, T, SR), latches, registers, counters
- [x] Muxes, decoders, encoders, adders, comparators, ALU
- [x] RAM, ROM and EEPROM with hex / binary image loading
- [x] Probes and waveform viewer
- [x] Breakpoints on signal conditions; step by clock edge
- [x] Test vectors / truth-table tests, runnable from the GUI and the CLI
- [x] Wire auto-routing

**Done when:** [Ben Eater's 8-bit computer](https://eater.net/8bit) runs a program, with a test bench passing in CI.

## M3: Behavioral parts and the real-time target

- [x] Behavioral (Rust) parts mixed with structural parts in one circuit
- [x] Allow a part to have both a gate-level and a behavioral form, chosen per instance
- [x] Behavioral 6502-class CPU part
- [x] Video output part (CRT / VGA monitor) that samples video signals in Rust (NTSC / PAL / SECAM / Other standards)
- [x] Clock locked to wall-clock time (real-time mode)
- [x] Audio output: speaker / buzzer parts with samples stamped by simulation time
- [x] Keyboard input part
- [x] Profiling and optimization pass on the engine

**Done when:** a TTL 6502-class system (behavioral CPU, TTL glue logic) runs in real time at **250 kHz or more with 60 FPS video** in the interactive simulator, with the achieved speed shown. (Full 1 MHz with gate-timed glue is the target of the compiled path in M5.) ✅ (`examples/micro6502` runs at about 500 kHz, 62 FPS in the editor on an Intel i3-1125G4)

## M4: Parts library and I/O

- [x] 7400 series (prioritize the parts used by common hobbyist CPUs first) - Block and chip visuals
- [x] 4000 series - Block and chip visuals
- [x] 555 / 556: behavioral astable / monostable / bistable modes from R/C properties, optional seeded tolerance - Block and chip visuals
- [x] Displays: 7-segment, character LCD (HD44780-style, I2C), graphic LCDs, LED arrays
  - HD44780 on an 8- or 4-bit bus or a PCF8574 I2C backpack; SSD1306 OLED (I2C, SPI); PCD8544 (Nokia 5110) LCD
- [x] Stylable buttons and switches (Let's you add retro esthetics, like the old PDP type switches)
  - PDP paddle switches: https://forum.vcfed.org/index.php?threads/reproduction-pdp-8e-toggle-switches.77767
  - Stereo toggle switches: https://github.com/ellisgl/SAP-1-CPU/raw/main/SAP-1-Interface.png
  - Standard metal toggle switches: https://altex.com/cdn/shop/files/miniature-toggle-switch-spdt-on-on-609946.jpg?v=1733278496&width=600
  - Lightup rocker switches: https://5.imimg.com/data5/SELLER/Default/2024/1/375814689/MI/PM/KY/115134670/led-illuminated-rectangular-push-button-1000x1000.jpg
  - Push button with LED indicator(s): https://www.led-tact-switch.com/uploads/202236264/audio-electronics-illuminated-tactile-push53127826993.jpg
- [x] SPDT switches: a common pin thrown to one of two pins, to pick between two signals or between high and low as on real hardware (and DPDT, two poles thrown together) - Stylable like the other switches
- [x] Serial (psuedo host port or terminal window), MIDI in / out
  - UART part with terminal windows; MIDI out plays a built-in synth and logs messages, MIDI in from an on-screen keyboard. Hardware MIDI ports are not done yet.
- [x] Telnet-to-UART bridge: UART part listens on a TCP port (desktop)
- [x] Mouse input
  - Quadrature or Microsoft serial mouse, played from a pad window
- [x] Joystick and controller input
  - Digital (Atari-style) and analog sticks, NES and SNES pads, played from on-screen controls or the keyboard. Real gamepads are not done yet.
- [x] Front panels: user-facing view that hides the logic
- [x] 65C02 CPU: the CMOS 6502 as a variant of the 6502 part (new instructions and addressing modes, decimal mode fixes, `BBR` / `BBS` / `RMB` / `SMB`, `WAI` / `STP`)
- [x] 6502 / 65C02 support chips - Block and chip visuals
  - [x] 6520 / 6821 PIA (parallel ports)
  - [x] 6522 / W65C22 VIA (parallel ports, timers, shift register)
  - [x] 6532 RIOT (RAM, I/O, timer)
  - [x] 6551 / W65C51 ACIA and 6850 ACIA (serial, to the UART terminals and Telnet bridge)
  - [x] 6545 / 6845 CRTC (video timing for character displays)
  - [x] Package views for chips with buses (the 6502s too): each bus bit on its own package pin

**Done when:** each part has a test bench checked against its datasheet's function table.

## M5: Compile to Rust ✅

- [x] Flatten and levelize the netlist
- [x] Rust code generator: registers as state, combinational logic as straight-line code
  - Generated for the two-state kernel: a function for each gate, chip, ROM, RAM, driver and net, each run only when woken, rather than one straight-line block. TTL-8 runs at about 1.15x real time, the 6502 computer at about 1.3x (Intel i3-1125G4).
- [x] 2-state fast path for nets that can never be `X` / `Z`
  - The kernel runs every net two-state; `dls compile --four-state` keeps `X` and `Z`.
- [x] Repeat-until-settled code for unbroken combinational loops
- [x] Multiple clock domains in compiled code
- [x] Runtime crate: window, video, audio, input, front panel
  - `dls-runtime`: the window shows the screens and the front panel, takes typing, works the panel's switches and buttons and plays the speakers, with the kernel on a thread of its own in step with the wall clock. TTL-8 runs in it at 1.00x real time, its screen at 60 frames a second. Joysticks, mice and serial terminals are not in it yet.
- [x] Verification mode: compare compiled and interactive results at clock edges
  - `--verify` runs the compiled program beside the interactive simulator and compares every known bit of every net just before each rising clock edge, passing over an edge while the simulator is still changing. Every example that compiles verifies; TTL-8 verifies at about 0.1x real time.
- [x] Plugin API (`dls-plugin-api`): plugins as Rust crates, with `codegen` support
  - A plugin crate declares its chips with `plugin!`, and a program installs it: the editor and `dls` with a plugin are a few lines each (`examples/plugins/lfsr-noise` has both). A compiled circuit builds in the plugins it uses, and its generated code calls a part's own code by its type (`Component::codegen`) for up to 16 parts of a type: ten of the example's shift registers run about 13% faster.
- [x] Export a front panel as a standalone app
  - The compiled program builds in the files the circuit reads, so it runs as one file where they are not, showing the circuit's screens and front panel.

**Done when:** the M3 system runs at 1 MHz / 60 FPS as a compiled program **with the CPU built from TTL parts**.

## M6: Web build and polish

- [x] Allow for manual wire routing, which will allow for 45 degree and curved corners, instead of just 90 degree ones
- [x] WASM build of the simulator and editor
- [x] Rewind / time travel (snapshots plus input replay)
- [x] Runtime WASM plugins (wasmtime on desktop, browser engine on the web)
  - A plugin crate built for WASM with its `wasm` feature is a module that the editor (File > Plugins) and `dls --plugin` load (`dls-plugin-host`); the LFSR example is a 99 KB module.
- [x] Screen-reader support (AccessKit), large-print export (SVG / PDF / PNG), full accessibility review
- [x] Documentation, tutorials, example circuits
  - A user guide (`docs/guide`, Help > User guide) with six tutorials, from a half adder to a plugin written in Rust, each checked by a test or by running it, and a parts reference made from the palette. The circuits the tutorials end with are in `examples/tutorial`.
- [x] MacOS: CI tests and release builds (Apple silicon and Intel)
- [x] Tag and release as 0.6.0 - but we want to say this is the first beta release...

## M7: Optimization, suggestions and bug fixes: ✅

- [x] Add compile option in editor.
  - File > Compile writes the crate and builds it with cargo on a thread of its own, so the editor goes on while it runs; the Digilogisim source it builds against is remembered between sessions.
- [x] Pass pins (switch contacts) in plugins loaded as WASM modules
- [x] Devices the editor shows or drives (screens, keyboards, ...) in plugins loaded as WASM modules
- [x] Stop a plugin's part that never returns (a module that loops forever freezes the editor, as a part built in would)
  - The loader writes a budget into the module itself: every function it exports fills the counter and every turn of every loop takes one from it, trapping at zero, so it works in the browser too, where a module cannot be interrupted at all.
- [x] Add direct calls for other parts that could benifit from it
  - The 6821 PIA, the 6532 RIOT, the 6850 and 6551 ACIAs and the 6845 CRTC have two-state code and name their type for generated code, and so do the editor's registers, counters, flip-flops, RAM and text screen; each is checked bit for bit against its simulation code. The parts a program works now and then rather than every bus cycle (the 555, the OLED and Nokia panels, the I2C bridge, the serial terminal, the keyboards, joysticks, mice, speakers and lamps) are left hosted: as with the character LCD, there is nothing to gain.
  - With a chip's pins that share a word driven as one driver, a held drive its driver has already dropped, and a part left alone when a clock it ignores falls: TTL-8 runs at 1.94x real time, SAP-1 at 1.96x, micro6502 at 3.17x and BE-6502-LCD at 2.53x (Intel i3-1125G4), against 1.34x, 1.30x, 2.56x and 2.17x at 0.6.2.
- [x] Tag and release as 0.7.0 - "Beta 2"

## M8: More optimizations: ✅

- [x] Add in an example based on the EPROMINT project computer (https://github.com/majsterkowanieinietylko/EPROMINT)
  - `examples/eprommint`, the largest circuit that ships. Its `INC`/`DEC` and its stack and `RET` do not yet do what the original does; the example's README says which, so the circuit is honest about what it runs.
- [x] Add some sort of loading indicator for large files
  - After selecting a file, the menu drop down shouldn't be visiable
  - There is no load to show progress for: the largest circuits parse and build in under 20 ms (TTL-8's 82 KB in under 10, EPROMINT's 44 KB in 20). What looked like a slow load was the file dialog, which blocked the thread that waits on it, and the editor waited on the UI thread: the window stopped drawing, leaving the frame it last drew on screen with the menu the dialog was opened from still on it. Native dialogs are now started on the UI thread, which is where the platforms want them started, and waited for on another, so the window carries on drawing and the file arrives for a later frame, as the browser already had to do it.
- [x] Look into other optimization techniques
  - Read for ideas: Digital's one pass over a net's drivers and its per-node version stamp, Verilator's activity gating ("observed 100x slowdown on large designs when turning it off") and cycle breaking, and CXXRTL's unbuffered nets.
  - A net's drivers are worked out in one pass over three bit planes instead of folded in pairs, which also lets a bus tap gather its fields straight into them, and a part is told which of its nets have moved since it last ran, so a bus tap re-reads only those. Together, on 300 ms simulated: EPROMINT 4.719s to 3.439s (+37.2%), TTL-8 +1.3%, micro6502 +0.8%, SAP-1 -2.0%. Resolving two drivers at a time went with them, nothing asking for it any more.
  - A compiled circuit settles its gates in one pass where glitches do not matter: TTL-8 1.04x, EPROMINT 1.10x.
  - Measured and left alone: packing a chip's inputs for locality (IPC is already 2.8 to 3.6 and L1 misses 0 to 4.6%, so there is no locality to win), outlining or inlining the generated parts' bodies (no consistent win either way), and moving the settle walk into the generated code (the dispatch and walk it would remove is 5 to 8% of the run).
- [x] Tag and release as 0.8.0 - "Beta 3"

## M9: UI improvements
- [x] Allow for alternate display of items on front panel view vs the schematic version

## Future versions

Deliberately left out of the first release.

### Ternary Logic

- [ ] Ternary logic support

### Importers

- [ ] Logisim-evolution `.circ` (XML)
- [ ] Digital `.dig` (XML)

Expect behavior differences (delay models, treatment of undefined values). Importers should warn about them.

### More Parts and I/O

- [ ] Am2900 bit-slice family (Am2901, Am2909, Am2910, ...) - See: https://github.com/ellisgl/Am29XXX - There are some outstanding questions around some of the parts that were not figured out from available datasheets.
- [ ] Z80 CPU
- [ ] RCA CDP1802 CPU
- [ ] Button pads - 3x4, 4x4, etc.
- [ ] Hex-decoding display chips

### HDL

- [ ] Verilog / VHDL **export** from circuits
- [ ] HDL **import** by synthesizing with Yosys and importing its JSON netlist
- [ ] Co-simulation with Verilator / Icarus (maybe)

### FPGA support

Export HDL plus pin constraints per board, then run the open-source flow (yosys + nextpnr: Apicula for Gowin, Trellis for ECP5) and flash. Vendor tools may be supported later. Build logs shown to the user carry a wall-clock and elapsed timestamp on every line.

Check open-source toolchain support for GW5A parts before committing to them, since it has lagged behind GW1N / GW2A.

| Board | FPGA |
|---|---|
| Icepi Zero | LFE5U-25F |
| Mojo FPGA V3 | XC6SLX9 |
| Tang Nano 1K | GW1NZ-LV1QN48C6/I5 |
| Tang Nano 4K | GW1NSR-LV4CQN48PC6/I5 |
| Tang Nano 9K | GW1NR-LV9QN88PC6/I5 |
| Tang Nano 20K | GW2AR-LV18QN88C8/I7 |
| Tang Primer 20K | GW2A-LV18PG256C8/I7 |
| Tang Primer 25K | GW5A-LV25MG121C1/I0 |
| Tang Console 60K | GW5AT-LV60PG484AC1/I0 (PBG484A, version B) |
| Tang Console 138K |  GW5AST-LV138FPG676AC1/I0 (PBG484A, version B) |
| Other popular boards | TBD |


### Breadboard layout helper

Allows for planning out on breadboard layouts for physical builds.