# Digilogisim Design

This document records the core architecture decisions. Most of them are hard to change later, so they are settled before writing code. Open questions are listed at the end.

## Overview

Digilogisim runs a circuit in one of two modes:

1. **Interactive simulation**: event-driven, 4-state, with per-part delays. It is slow but detailed and is used for building and debugging.
2. **Compiled simulation**: the circuit is turned into Rust source, built with `cargo`, and run as a standalone program. It is fast and is used for running finished machines in real time.

Both modes run the same netlist, and the same circuit must produce the same results in both, within the limits described under [Compiled simulation](#compiled-simulation).

## Workspace layout

| Crate | Purpose |
|---|---|
| `dls-core` | Signal values, netlist, component trait, interactive simulation engine. No GUI dependencies; builds for WASM. |
| `dls-parts` | Built-in parts library (gates, memory, 7400/4000 series, Am2900, displays, ...) |
| `dls-format` | RON file format, schema versioning, migrations |
| `dls-compile` | Netlist to Rust code generator: the two-state kernel and the code it runs |
| `dls-runtime` | The window a compiled circuit runs in: screens, serial terminals, keyboards, speakers |
| `dls-import` | Reads circuits made with other simulators: Digital's `.dig`, and the `.circ` of Logisim and Logisim-evolution |
| `dls-cli` | Headless runner: run circuits, run tests, export VCD, compile, import |
| `dls-gui` | Editor and simulator UI, built with [egui](https://github.com/emilk/egui) (desktop and WASM) |
| `dls-plugin-api` | Stable interface for third-party Rust components |
| `dls-plugin-host` | Loads plugins compiled to WASM modules: wasmtime on desktop, the browser's engine on the web |
| `dls-web` | The editor built for the browser: WebAssembly, with the example circuits built in |

## Signal values

### 4-state logic

Every bit is one of:

| State | Meaning |
|---|---|
| `0` | Driven low |
| `1` | Driven high |
| `X` | Unknown / contention / uninitialized |
| `Z` | High impedance (not driven) |

Each bit is stored as two bit-planes, so whole words can be processed at once:

```
value: 0 1 0 1
mask : 0 0 1 1     (mask=0 → known 0/1, mask=1 → value 0 = Z, value 1 = X)
```

A 64-bit wide signal then takes two `u64` values, and gate logic runs on whole words with bitwise operations instead of bit by bit.

### Arbitrary widths

There is no fixed maximum width. A `BitVec`-style type stores widths up to 64 bits inline (no heap allocation) and wider values on the heap. Width is a `u32`. Widths of 2048 bits and beyond are covered by tests and benchmarks so they never become an accidental limit.

### Wire resolution

When more than one driver is connected to a net, the drivers are resolved per bit:

* Any `Z` combined with a value gives that value.
* `0` combined with `1` gives `X`, and the contention is reported as a diagnostic.
* Pull-up / pull-down resistors are weak drivers. They turn `Z` into `1` / `0` and lose to any strong driver.

Driver strength is two levels for now (strong, weak). Supporting more levels later would not require changing the representation.

### Clock edges

A clock that goes from `0` to `1` rises. If it goes through `X` or `Z` on the way, the simulator cannot tell when, or whether it went back in between, so an edge is one of three things (`dls_parts::edge::Edge`):

| Clock | Rising edge |
|---|---|
| `0` to `1` | yes |
| `0` to `X` or `Z`, and `X` or `Z` to `1` | maybe |
| The first level it ever has | no |
| Any other change | no |

A falling edge is the same the other way round. After an edge that may have been, a part keeps what is the same with and without it, and the rest is `X`: a flip-flop with a 1 in it and a 1 on `d` still holds a 1. This goes for the flip-flops, the register, the counter, the RAM and the DIP chips. A TTL input that nothing drives reads high, so for one of those `Z` is `1` here. Processors and other large chips take only `0` to `1` for an edge.

The first level is no edge because every net starts as `X`: if it were one, each counter and register whose clock starts high would begin with an unknown count, which some circuits never get rid of. A real chip starts with some value, and the DIP chips start with 0.

## Netlist

* **Components** have typed pins (direction: in / out / inout, plus width).
* **Nets** connect pins. Each net has a single width, and the editor rejects width mismatches.
* **Bus taps** map bit ranges between a bus and its fields. A tap does not say which way signals go: loading decides from what drives the nets on each side, through tunnels, subcircuits and other taps. A tap whose bus is driven becomes a splitter, driving its fields, and one whose fields are driven a merger, driving the bus; signals go one way through either, so it is resolved during flattening and costs nothing at run time. Only a tap driven from both sides passes signals both ways (as the bus taps of a chip drawn as its package do); the simulator keeps the nets it joins as one (below), so it costs nothing at run time either. The editor's Mirror puts a tap's bus on its right. The file says `Tap(fields: [...])`, with pins `bus` and `f0`, `f1`, ...; files from before format version 4 have `Split` and `Merge` parts, which load as taps, a merger mirrored so that its bus stays on its right.
* **Memories** (ROM and RAM) have one of two interfaces. The basic one has separate, active-high pins: a ROM's `addr`, `oe` and `data`, and a RAM's `addr`, data in `d`, `we`, `clk`, `oe` and data out `q`, written on rising clock edges. The bus interface is the one memory chips have: address `a`, a data bus `d` both ways, and active-low `ce_n`, `oe_n` and `we_n`. It is read while `ce_n` and `oe_n` are low and written while `ce_n` and `we_n` are low, as long as they are, so a word holds what `d` carries when the write ends. A bus ROM given a write time is an EEPROM: words written close together are taken as a page and written together over that time, and until then a read gives the data-polling bits (the last word written with its top bit inverted, and the bit below it toggling from read to read). The file says `interface: Bus`, and `write_time: "10ms"` for an EEPROM; files from before format version 5 have only the basic interface. The chip library's 62256 and 28C256 are such a RAM and EEPROM, 32K by 8, with their 28-pin packages; like other memory chips they take `contents` or an `image` file as parameters.
* **Hierarchy**: a subcircuit is a component whose implementation is another circuit. The editor keeps the hierarchy. The engine flattens it into a single netlist but keeps a path back to each instance so probes and errors can name it, for example `cpu/alu/adder3`.
* **Parameters**: subcircuits and parts can take parameters (width, delay, memory size, initial contents).

## Components

Every part, built-in or plugin, implements one trait. A rough sketch:

```rust
pub trait Component: Send {
    fn type_name(&self) -> &'static str;
    /// Called when the circuit is built, not during simulation.
    fn pins(&self) -> Vec<PinSpec>;
    fn default_delay(&self) -> Delay { Delay::ZERO }
    /// Called once at time 0. Defaults to `evaluate`.
    fn init(&mut self, ctx: &mut EvalContext) { self.evaluate(ctx) }
    /// Called when any input changes or a requested wake-up arrives.
    /// Reads inputs, schedules output changes with delays.
    fn evaluate(&mut self, ctx: &mut EvalContext);
    /// True if no output depends combinationally on an input.
    fn is_sequential(&self) -> bool { false }
    fn is_clock_source(&self) -> bool { false }
    /// For input parts set from outside (switches, test benches).
    fn external_width(&self) -> Option<u32> { None }
    fn set_external(&mut self, value: &Value) {}
    /// Compiled mode: two-state code, and the part's type for generated
    /// code to call it by.
    fn has_bits(&self) -> bool { false }
    fn eval_bits(&mut self, io: &mut BitIo) {}
    fn codegen(&self) -> Option<Codegen> { None }

    // Later milestones:
    // fn state(&self) -> Option<&dyn ComponentState>  (M6: rewind / save states)
}
```

`EvalContext` gives a part `input(pin)`, `drive(pin, value)` (after the part's delay), `drive_after(pin, value, delay)`, `wake_after(delay)` and `now()`. Pins are addressed by index for speed. Every unconnected pin gets a private net, so an unconnected input simply reads `Z`.

An input pin can be **sampled**: a change on it does not evaluate the part, which reads it only when woken for another reason. Clocked parts mark their data inputs this way (a register's `d` matters only at a clock edge), so a busy data bus does not wake every register on it. For the same reason, a part names the clock edges that do nothing to it (`Component::idle_edges`: the falls of its rising-edge clocks, `Component::rising_clocks`, unless it says otherwise), and a clean edge of that kind, from 1 to 0 or 0 to 1, does not wake it. Each net keeps those readers apart from the rest, so an edge that is skipped costs nothing for each part. A part remembers its clocks' levels to find their edges, so just before its next evaluation it is told which it missed (`Component::clocks_moved`). A change from or to `X` or `Z` always wakes the part. `SimConfig::skip_falls` turns this off, for comparison.

A part with many inputs can look only at those that changed. `EvalContext::mark` gives it a mark to keep, and `EvalContext::changed_since(pin, mark)` says whether anything on that pin's net, its value or what its other drivers hold, has changed since the evaluation the mark came from. The simulator keeps the stamp of the delta cycle in which each net last changed in an array of its own, so asking about many nets reads a few cache lines rather than one for each net. A DIP chip simulated pin by pin reads only the inputs whose nets changed, and keeps the levels it read before for the rest; a bus tap simulated as a part works out again only the fields whose nets moved. `SimConfig::net_history` turns this off, for comparison: every part then takes every net as changed.

Splitters and mergers only route bits, and say so through `Component::wiring`. When such a part has no delay and nothing else drives its outputs, its output nets become **derived nets**: the simulator recomputes them from their source nets in the same delta cycle the sources change, and never evaluates the part. Only a derived net made of bits that changed is recomputed: each one records which bits of each source (of up to 64 bits) it is made of, so a byte split off a bus is left alone while the bus changes elsewhere. A 16-bit address bus split into lines then costs nothing beyond the parts that read the lines. A derived net is always computed straight from nets that are not derived: a bus split into its lines and merged again further on is one slice of the bus, however many wiring parts it went through. And a derived net that no simulated part has a pin on, and that is not watched, is not followed at all while the circuit runs: it is marked as out of date when a source changes, and computed once when the run method returns, so every net has its value whenever the simulator is looked at from outside. Wiring parts in a loop with each other are simulated as normal parts.

A two-way bus tap only joins wires, and says so through `Component::joins`: each field is the same wires as its bits of the bus. The simulator keeps the nets joined this way as **one net**: it adds a net for each group of them, which every driver of theirs drives at its own place, and each of the group's nets is a derived net, made of its bits of that net. The taps are never evaluated, a part on a field's net is woken only when its own bits change, and two drivers of the same wire on different nets are still reported as contention, under the nets of the drivers that disagree. The nets are joined wire by wire, so their wires can be in any order: two taps can have their wires crossed (a chip whose data pins meet the bus in another order), and two buses can have only some wires in common and keep the others apart. A group whose nets fit in a row of bits, each one run of it, is laid out so. Otherwise its wires are put in a row from one of its widest nets, the one that leaves the fewest runs, and a net whose wires are not in a row there is made of several runs of the group's bits, each of which its drivers drive in its place. The taps of a group with a switch contact on one of its nets are simulated as parts instead: each side drives what the other side's other drivers drive. `SimConfig::join_taps` turns joining off, for comparison: every tap is then simulated so.

A net with many strong drivers, such as a bus joined with the pins of the chips drawn as their packages on it, a driver for each pin, keeps a **tally** of them: for each bit, how many drive it 1, 0 and `X`, and so which bits at least one does. A driver that changes updates the tally at its own bits, and resolving the net reads the tally instead of visiting every driver. Only nets of up to 64 bits with at least nine strong drivers keep one: on a bus with a few drivers of all of it, such as tri-state outputs of eight bits, updating the tally costs more than visiting the drivers. Weak drivers are still visited, and only when the strong ones leave a bit floating. `SimConfig::tally_drivers` turns tallies off, for comparison.

A chip has many one-bit pins that go together, such as the eight outputs of a register. A part can take its pins as the bits of **two words** (`Component::word_pins`), one of inputs and one of outputs, and is then evaluated on them (`Component::evaluate_word`) rather than pin by pin. The common 7400-series chips do. The simulator (`sim::words`) does its part of the work on whole words too:

* **Nets that the same chips drive are bundled:** kept as the bits of one net, on which each chip has a driver for a run of its pins rather than one for each pin. Each net of a bundle is a derived net, as those joined by a bus tap are, and contention is still reported under its own name. A net with a switch contact on it is left out.
* **A chip's inputs are kept ready.** When a net changes, its bits are put into the input word of each chip that reads them, several at a time.
* **A chip is evaluated only for inputs that matter.** Each time, it says which do until the next (`WordIo::care`): not the data inputs of a disabled bus buffer, say, nor the second input of a NAND gate whose first is 0. It also says when its clock's rise does nothing (`WordPins::idle`), as while a register is not enabled.
* **Outputs that change together are one event.** Each bit keeps its own inertial timing: a change takes back that bit's change still on its way, and no other's.
* **Nets put together from scattered pins are kept up to date a source at a time** (`sim::assembled`). An address bus made of the pins of several chips is a derived net of many pieces, and mostly only one chip's have changed: each source puts just its own pieces in the net's next value.

The chips run their two-state code on the words, unless it matters that an input, or what the chip holds, is unknown: then it is evaluated level by level. Either way every net has the same levels at the same times as pin by pin, `X` and `Z` included. A part with unequal rise and fall delays, or transport delay, is simulated pin by pin. A circuit with no part of this kind runs a copy of the event loop compiled without any of this. `SimConfig::word_pins` turns it off, for comparison.

Parts come in two kinds that can be mixed freely in one circuit:

* **Structural**: built from other parts (a 74LS161 made from flip-flops and gates).
* **Behavioral**: written in Rust (a 6502 core, a video chip, RAM, a UART).

A part may have both forms. A 74LS181 can be simulated at gate level for teaching or behaviorally for speed, and the user picks the form per instance.

## Interactive simulation

### Event-driven with per-part delays

* A priority queue ordered by (time, scheduling order) holds pending driver changes and wake-ups. A time wheel may replace it in the M3 performance pass.
* Each timestep runs in **delta cycles**: apply every change due now, re-resolve the nets that changed, then evaluate every part that reads them. Zero-delay changes land in the next delta of the same timestep.
* Each part carries propagation delays, by default one per part, optionally per pin or rise/fall. Delays come from the part's datasheet values, such as 74LS versus 74HC.
* Simulation time is an integer count of picoseconds (`u64`), which gives about 213 days of simulated time and avoids floating-point drift.
* Delay model: **inertial** by default, meaning pulses shorter than the delay are swallowed: a new change on an output cancels any change still pending on it. **Transport** delay can be chosen per part. Each part has separate rise and fall delays; multi-bit outputs use the longer of the two.

### Clocks and clock domains

* A clock source is a component with a frequency, a duty cycle and a phase.
* Any number of independent clocks can run at once. Because each one schedules its own edges in the shared event queue, crossing between clock domains (and metastability-prone designs) behaves the way it would in hardware.
* Clocks can also be locked to wall-clock time for real-time I/O such as audio and video.

### Loop and oscillation detection

* **Statically**, at load and edit time: find combinational cycles with strongly connected components on the part graph, ignoring edges through registered parts. They are reported as warnings, because latches built from gates are legitimate.
* **Dynamically**, at run time, two checks stop the simulation with an error:
  * more than `max_deltas` (default 10,000) delta cycles in one timestep: a zero-delay loop that never settles;
  * one net changing more than `oscillation_limit` (default 10,000) times with no clock edge or external input change in between: a loop oscillating by itself. This check can be turned off for circuits with intentional ring oscillators.

  Hierarchical instance paths in these reports come with hierarchy in M2.

### Debugging support

* Probes on any net, with history kept in a ring buffer for the waveform viewer
* VCD export
* Breakpoints on signal conditions (`cpu/pc == 0xFFFC`, rising edge of a net, contention detected)
* Step by event, step by clock edge, run for N cycles
* Rewind: `Simulator::snapshot` copies a running simulation (net values, pending events and each part, through `Component::snapshot`) and `Simulator::restore` goes back to it. The editor keeps up to 64 snapshots: about ten a second while running, and one after each step or switch flip; when there are more, every other old one goes, so they reach back to the start, closer together near the present. Everything done to the circuit from outside (switches and buttons, keys typed, the mouse, joysticks, MIDI keys, serial input) is kept with its time, so any moment can be reached: the newest snapshot before it is restored and the circuit run on from there, doing the same things at the same times again. Back (B) goes to the newest snapshot before now, and a slider moves through the run both ways, a hundredth at a time, until the circuit runs, steps or is changed from there and starts a new history.

## Compiled simulation

The compiled program is aimed at running finished machines at full speed. `dls compile circuit.ron --out dir --build` writes it as a Rust crate and builds it with `cargo`, and the editor's File > Compile does the same for the circuit it has open (`dls_compile::program`), building it on a thread of its own so the editor goes on while cargo runs. The program reads the circuit at start and runs it in the **kernel** (`dls_compile::kernel`), a two-state engine:

1. The circuit is flattened (`CircuitFile::netlist`). Every net is a word of up to 64 bits, each 0 or 1, with no `X` or `Z` (a circuit with a wider net is refused). A net with several drivers, or with one that can let go (a tri-state or open-collector output), is resolved from each driver's value and the bits it enables: bits nobody drives take a pull-up's or pull-down's level, or float. Floating bits read as 0, except that a part with code of its own reads them as `Z`, so a TTL input reads them high. Nets that two-way bus taps join, such as a bus and the pins of a chip drawn as its package, are the same wires: they are kept in **one word**, each net at its place in it, and the taps are left out. A part on one of these nets reads and drives its bits of the word, and is woken only when bits it reads change. The wires can be in any order, laid out as the interactive simulator lays them out: a net whose bits are not in a row in the word (two taps cross its wires, or it shares only some of them with another bus) is several runs of the word's bits, gathered when a part reads it and spread when one drives it. A part that acts on the rising edge of a clock pin says so (`Component::rising_clocks`), and a falling edge is then noted without computing the part at all: it reads its edges with `BitIo::rose`, which the engine works out from the level it remembers, rather than remembering the level itself. The common 7400-series chips have said so from the start; the editor's registers, counters, flip-flops and RAM and the text screen do now. A driver's value and enabled bits are those of the whole word, and a part whose code drives all its output pins at once (a chip with two-state code, a DIP chip, a splitter) drives the pins that land in one word as **one driver**: a word of a bus driven by a buffer chip's eight pins is resolved once a change instead of eight times, and has eight drivers fewer to resolve. A bus tap drives each side of a pin apart, and a hosted part says only which pins changed, so their pins keep a driver each.
2. The combinational parts are **ranked**: sorted so that each comes after the parts feeding it. Parts in a loop (a latch built of gates, say) cannot be ranked, and are **held**: their outputs change only at the end of each step.
3. Time moves from clock edge to clock edge, and to the wake-ups that parts ask for. At each, the parts woken are settled in **steps of one gate delay** until nothing changes. In a step, the sequential parts woken (registers, counters, memories) sample their inputs first. Then the combinational parts woken are computed from the last rank to the first, each changing its outputs at once: a part reads its inputs before the parts of lower rank that drive them change them, so each computes from the values of the step before. The sequential parts change their outputs once the gates are quiet, as a register is slower than a gate. Where one part lets go of a net as another takes it over, it depends on which goes first whether the net has a short pulse, so generated code and the kernel without it go through them in the same order.

**Each part's own delay.** Steps are one of the two timings the kernel has (`kernel::Timing`), and the faster. With the other, what a part drives reaches its nets after the part's own delay, by the interactive simulator's rules: a change that is taken back before its time never comes, so that a pulse shorter than the delay is swallowed, a rise and a fall can take different times, and a transport delay lets every pulse through. A circuit needs that if it depends on which of two parts is quicker. In EPROMMINT, a register takes the byte on a bus 37 ns after a clock edge, and the EPROM that then changes it takes 115 ns longer; in steps, the change comes first.

**The start.** How a circuit starts can depend on which part is quicker, and on what is not known at first: which way a latch falls, or whether a memory is written before its inputs have settled. So a program starts where the interactive simulator settles (`kernel::settled`): a copy of the circuit runs there until nothing is on its way any more, and for up to 10 us more while some net is still unknown, but never as far as the first clock edge. The kernel then takes over the time, what each part holds and drives, and the wake-ups that parts have asked for. A part that still drives something unknown starts as the two-state code has it, with 0 for what is not known, except that a memory keeps its contents. Generated code takes all of this from the kernel without generated code, so there is one start for every program, natively and in a browser, and for a machine that is started again or with another ROM. A circuit that has not settled by its first clock edge, or that never does, starts from the two-state code alone.

A program with the delays is about half as fast, or a third at worst, so `dls compile` gives them only to a circuit that needs them. To find out (`dls_compile::needs`), it runs the circuit in steps beside the interactive simulator, until a million parts have been computed or for a second of the circuit's time, comparing them as `--verify` does (below). If a net differs, and does not with the delays, the program has the delays, and `dls compile` says which net it was. What a circuit only does later, or once its switches are worked, is not seen: `--timing delays` (or `steps`) says which to use.

The kernel computes gates, buffers, constants, clocks, inputs, ROMs and RAMs itself. A splitter or a merger with no delay, whose outputs nothing else drives, is not computed at all: its outputs are the wires of its inputs, kept in the same word in whatever order, as the interactive simulator keeps them derived nets. An unconnected bit so passes through as unconnected (a TTL input on it reads high, as in the simulator). One whose word would have more than 64 bits, or that has a delay, is computed as a part, a gate delay long. The kernel also computes a two-way bus tap whose nets would make a word of more than 64 bits: each side of the tap drives what the other side's other drivers drive, strong and weak apart, and lets go where nothing else drives, as in the interactive simulator. Such a tap is held, and is woken when another driver of its nets changes. SPDT and DPDT switches and buttons (`Throw`, with real contacts) work the same way: each pin of a closed contact drives what the other pin's other drivers drive, so a switch can pick a signal, send one or join two halves of a two-way line, and the pins of an open one let go. So does a `Relay`, whose coil moves its contacts after the part's delay, and so do the analog switch chips (4051, 4052, 4053 and 4066), their contacts closed by their control pins. With the parts' delays, a tap with a contact on its wires stays a part too, as in the interactive simulator, where what a contact passes on comes an instant after what it is from. Contacts that could close a **ring**, such as two side by side, are the exception, here and in the interactive simulator (`dls_core::rings`): each would drive what the other passes on, and the two would hold a level after its source has gone. They are worked out together: each of their nets gets what drives the nets that closed contacts join it to, but for the ring's own contacts. In the kernel, each part of a ring drives a hidden net with the position of its contacts, which wakes the others, and a tap on a ring's wires stays a part with either timing. A ring that is closed through a bus tap or an analog switch chip is not seen as one. A plugin's chip with switch contacts is not in the kernel yet, and a circuit with one is refused. Other parts run their own two-state code (`Component::eval_bits`), as the common 7400-series chips do, or else their simulation code, hosted by the kernel, which is several times slower. The editor's own registers, counters, flip-flops, latches, multiplexers, decoders, encoders, comparators, adders, multipliers, dividers, shifters, shift registers, random sources and ALUs have two-state code, for pins of up to 64 bits, and so do the 6502, the 6522 VIA, the 6821 PIA, the 6532 RIOT, the 6850 and 6551 ACIAs, the 6845 CRTC, the memory chips, the text screen and the character LCD; they name their type for generated code (the LCD, which a program works now and then rather than every cycle, is no faster for it: the gain is in parts a circuit runs hard); LEDs and probes only show a net and are never computed. An unknown state is 0 there: a register with no initial value starts at 0.

**Generated code.** `kernel::emit_code` writes the whole engine out as Rust for one circuit: its state in fields, and one loop (`run`) with each part's code, each driver's and each net's in place, every index a constant. What waits to be done is bits of a few words that the loop keeps in registers: a combinational part to compute (by rank), a sequential part to compute or to drive, a clock that has risen. A net's code sets the bits of the parts that read it, and a net with one driver that never lets go is no more than its word. A clock's edge that does nothing to a part is noted without computing it (`Component::idle_edges`), and a clock whose falls nothing at all can see goes from rise to rise.

* **Parts' own code is compiled for their pins.** A part's two-state code can be a `BitCode`, written for any `PinBits`: the program has it compiled for each part's own pins, each read and driven where its net is kept, with nothing gathered or looked up (`Codegen::bit_code`). The CPUs, the memory and I/O chips and the lamps are written so. A part whose code is only `Component::eval_bits` is called as its type (`Codegen::new`), and one that names no type is computed by the kernel. Code of either kind is written out for up to 16 parts of a type; the kernel computes more than that with one copy of its own.
* **The 7400-series chips' code works on whole words** (`dip::bits`): a function from a word of the chip's inputs and one of its registers to a word of its outputs. A package whose sections drive separate nets is split into them, so one gate of a 7400 is computed without the other three.
* **The usual steps are written out.** The parts computed together in a step are mostly the same few sets, over and over. When the code is written, the circuit is run for a moment first (until two million parts have been computed, or 100 ms), and the steps that took the most time in that run, up to 32 of them, are written out as they are, one part after the other, as are the usual sets of registers that change together. Behind each comes what usually follows it, up to four of them, done if it does follow this time. Any other step finds its parts one at a time, so what the first run did never changes what a circuit does, only how fast it is.
* **A large circuit is divided.** With more than a few hundred parts, the code for each word of parts, and for each usual step, is a function of its own rather than part of the loop, and a word's usual values are written out too: building the program then takes time in proportion to the circuit.

**Generated code with delays** (`kernel::code::delays`) is another loop, about the changes that are still to come. Up to 64 output pins with the same delay are the bits of a *lane*, so all of a lane's pins that change at one time are one word, and what is to come is a short list of these words, the next one last. A part with something to change sets its pins' bits in the word for its lane and time, or puts a new word in the list; to take changes back is to clear their bits. Each turn of the loop takes the next word off. If nothing else comes at that time, as in most turns, a table gives a function for that pin's part, which sets its nets and then need ask only the parts that read these whether they are to be computed. A turn with several words makes all of their changes first. Two things keep the turns few:

* **Inputs that do not matter wake nobody.** A part's two-state code can say which of its inputs matter until it is next computed (`PinBits::care`): a memory that is not selected does not have to know its address. The 7400-series chips' code says it for each of their inputs, the memory chips' for all but the one that selects them.
* **Clocks are edges in the same list**, and one whose falls nothing at all can see goes from rise to rise, as in steps.

Parts whose rise and fall differ, those with transport delays, and hosted parts leave their changes to the kernel, which keeps them the plain way (`kernel::delayed`), as it does without generated code.

The code carries a fingerprint of the circuit it was generated from, and the program refuses to run if the circuit has changed since. The kernel can also run a circuit without generated code (`kernel::Interpreted`), with either timing, which does the same step for step: the compiler's tests compare the two.

**The window** (`dls-runtime`). Run with no arguments, the program opens a window. The kernel runs on a thread of its own, a millisecond of simulated time at a go, in step with the wall clock; one that falls more than 100 ms behind gives up the time it owes and runs as fast as it can. Between two of its steps the window takes its turn: it shows the latest picture of each screen and the front panel (drawn as the editor draws it), sends what is typed to the keyboards and clicks to the panel's switches and buttons, and plays the sound the speakers made, about 60 times a second. Given a time instead (`ttl8 1s`), the program runs that long as fast as it can and reports its speed.

**Verification.** Run with `--verify` (and a time, or 100 ms), the program runs its generated code beside the interactive simulator and, just before each rising clock edge, compares every bit of every net that the simulator knows (that is not `X` or `Z`). It passes over an edge before which the simulator's gates are still changing, as when another clock's edge has just come (but if the program has its parts' delays, only while the simulator does not know every net: an unknown bit can hold back the change of others), and at the first edge where a net differs it lists each one and exits with status 1. This checks that a circuit does not depend on what the kernel leaves out (below). The TTL computer verifies at about 0.24x real time.

**Trade-offs, by design:**

* **Two states.** There is no `X`: a value the interactive simulator shows as unknown, such as a register the circuit never resets, is 0 or 1 here, and what follows from it can differ (a relay whose coil is unknown stays as it was in the simulator, and here moves or not). Contention between drivers is not reported: their bits are ORed together.
* **Gates take one step each, and no time**, unless the program has its parts' own delays (above). A clock edge reaches parts through inverters and gates a step at a time, as through real gates, so what happens first at an edge still happens first, but delays in nanoseconds are not kept. A ring oscillator never settles (the kernel stops with an error after 10,000 steps at one instant, as it does for a loop through flip-flops), and a pulse made from a delayed copy of a signal may behave differently. With the delays, both do as in the interactive simulator, which is the reference.
* Clocks are ordinary parts, so **any number of clock domains** works: their edges are taken in time order.

`dls compile --four-state` writes the earlier program instead: the plain gates (AND to XNOR, NOT, buffers, tri-state buffers, multiplexers), and the combinational parts that need no timers (`Component::is_timeless`), are levelized into a **block** of straight-line code that runs inside the event-driven simulator, once per delta cycle when one of its inputs has changed, and every other part runs as in the interactive simulator. It keeps `X`, `Z`, contention reports and the other parts' delays, but runs the TTL computer at 0.17x real time, against the kernel's 8.4x.

The compiler's tests run the counter, two clock domains, the SAP-1, the 6502 computer (also with its RAM behind two two-way bus taps), two buses joined by taps with their wires crossed, a circuit with gates, registers, a splitter and a tap on crossed wires, and the TTL computer both in the kernel and in the interactive simulator, and compare every known bit of every net between clock edges. They also build the generated code for each, for MCS-4, the Altair and the example plugin's circuit, for a circuit of about 670 parts and for small ones that try how circuits start and in what order parts drive, check that it leaves every net, and the number of parts computed, exactly as the kernel without generated code does, also when switches are thrown, words of memory changed and keys typed as it runs, and verify it. The generated code with delays is built and compared for all of these too, and for circuits **made up at random**, with delays made up as well (a few of them in steps too): gates, registers, memories, tri-state buses and any of the library's chips. Without generated code, a few hundred more of those run beside the interactive simulator, and are compared at any moment, whatever is on its way then, for as long as the simulator knows every net.

The same compiled program is also how **front panels** ship. `dls compile` lists the files the circuit reads while it loads it (its own, its subcircuits', its memories' images), and the program builds them in: it runs as one file where they are not, showing only the circuit's screens and front panel.

What a memory starts with is not part of the generated code, only of the circuit the program loads, so a compiled program can start a memory with another image: `--rom`, or the window's Machine menu, puts an `ImageFile` in `CircuitFile::images` under the memory's name, and flattening the circuit uses it in place of the file's own. The window then builds a new kernel, as after the power was off. `--verify` compares with a simulator built from the same file, and so with the same images. The profile that decides which steps get code of their own (`kernel::profile`) comes from the images the circuit was compiled with, so another program in the ROM may run somewhat slower than one it was compiled with; it runs the same.

**Memories that last.** A part can be `saved: true`: a RAM, or an EEPROM, whose contents are kept between runs. The netlist only says which memories those are (`NetlistPart::saved`); the program that runs it keeps them, with `dls_gui::saves`, which the editor and the compiled programs' window share. Before the circuit is built, `Saves::open` replaces what each holds (`dls_parts::storage`) with its save file, raw bytes beside the circuit or program. The original is never written, and a checksum of it is in the save file's name, so an image that changed is not hidden by what was written over the last one. What the memories hold is compared with what was kept about every two seconds, and written to a new file that takes the old one's place, so that a crash leaves one or the other. Unknown words (`X`) do not replace known ones, and in the editor nothing is kept after going back in time until the run goes on from there. In a browser, `localStorage` holds the same files as hexadecimal text. Headless runs, the tests in a circuit and `--verify` have no saves, so they give the same result every time. `write_protected: true` starts an EEPROM taking its `we_n` as high.

**SD cards.** `sd_card` (`dls_parts::io::sd_card`) is a slot with a card, on an SPI bus. The card's image is shared and never written; written blocks are kept beside it, by number, so that snapshots cost little whatever the card's size. A card is always saved: its file is a whole image, `.save.img`, and after the first time only blocks that changed are written to it. Cards change while the circuit runs, unlike the images of other memories, which start it again. Each image has a save file of its own, as its checksum is in the name, so a card that is put back has what was written to it.

**Cassettes.** `cassette` (`dls_parts::io::cassette`) is a deck with a tape, which is a slot too. The tape is 8-bit mono samples at the rate of its WAV file, 22,050 a second if it is blank; the image is shared and never written, and what is recorded is kept beside it in chunks of 16,384 samples. A circuit's edges fall between samples, so recording gives each sample the average of its time, and playing takes the moment at which the line between two samples crosses the middle: an edge comes back within about 8 us of where it was. The deck is an event at each such crossing, and not at each sample. The buttons and the winding (`Deck::press`) come from `dls_gui::deck`, which the editor and the compiled programs share. The save file is a whole WAV file, `.save.wav`.

`dls compile --web` (File > Compile's Web) writes the program for a **browser** instead (`kernel::emit_web_program`): a `cdylib` crate whose `#[wasm_bindgen(start)]` function loads the circuit, from the files built in, and runs it in `dls_runtime::start_web` on the canvas of the `index.html` written with it; `--build` runs wasm-pack (`kernel::WEB_BUILD`), after which the directory is a static site. A page has no threads to spare, so there the runtime runs the kernel between pictures instead of on a thread of its own: before each, a slice of simulated time at a go toward the time due by the wall clock, for at most 12 ms, and the run falls behind real time when that is not enough, as on the desktop. It draws a picture at every refresh of the screen, as the kernel would stand still through any that it left out. The paths of the built-in files are written with `/`, for a browser's `Path`, whatever system compiled them. The MCS-4 trainer builds to an 8.0 MB module.

## Performance target

**First target:** a TTL 6502-class system with **60 FPS** video output, in real time.

* In the **interactive** mode, the CPU and video chip are behavioral Rust parts and the board logic (address decoding, glue logic, memory) is TTL parts with real gate delays. The target is **250 kHz or more**; [`examples/micro6502`](../examples/micro6502) reaches about 780 kHz with `dls run` on a low-power laptop CPU (Intel i3-1125G4), as its 1 MHz design runs at 0.78x real time. The CPU can be TTL parts too: [`examples/ttl8`](../examples/ttl8), a 1 MHz design, runs at about 0.6x.
* In the **compiled** mode, the target is **1 MHz**, even when the CPU is built from TTL parts. [`examples/ttl8`](../examples/ttl8), a 1 MHz CPU of 7400-series chips with microcode ROMs, RAM and a text screen, runs at about 8.4x real time compiled on the same CPU, and the 6502 computer at about 13.4x.
* The video path does not simulate a 25 MHz pixel clock gate by gate. The CRT / VGA monitor part samples the video signals at pixel rate inside its own Rust code, or the video generator is a behavioral part.

Benchmarks (tracked in CI from the first engine milestone):

| Benchmark | Measures |
|---|---|
| Chain of 1M inverters | Raw event throughput |
| 2048-bit adder | Wide-value performance |
| Ben Eater 8-bit computer | Small real-world TTL design |
| TTL 6502-class system | The real-time target |

`cargo bench -p dls-parts` runs the engine benchmarks and `cargo bench -p dls-format` runs the example computers, reporting speed as a multiple of real time. Measured results, release by release, are in [BENCHMARKS.md](BENCHMARKS.md).

The engine work so far: events are grouped into one bucket per timestamp in a small sorted ring buffer; values up to 64 bits wide are stored inline with fast paths for the common operations; clocked parts sample their data inputs instead of being woken by them; splitters and mergers become derived nets that cost no events, are computed straight from the nets that parts drive, only when bits they are made of change, and are left until the run returns when no part reads them; the nets that two-way bus taps join are kept as one; and the common 7400-series chips take their pins as the bits of words, while the other DIP chips read only the inputs that changed since their last evaluation.

## Editor

The editor (`dls-gui`) edits the same `CircuitFile` that the CLI runs; there is no separate schematic model.

* **Wires are connections, not drawings.** Dragging from one pin to another joins them in a net (merging nets if needed, and refusing mismatched widths). The file stores nets and pin mappings, plus part `pos` / `rotation`. Wire paths are routed automatically every time the circuit changes: orthogonal, one trunk per net, avoiding part bodies and other nets where it can, and routing feedback wires underneath.
* **Wires drawn by hand.** Each drawn wire is a branch of its net, from the net's driver to one pin. Dragging a wire bends it at a new corner; its corners then show as handles to drag, and double-clicking one takes it out. From then on the wire goes through its corners, in straight runs at any angle (45 degrees, say), and the file keeps them under `wires`, keyed by the pin the wire ends at: `"and.in0": (via: [(5, 3), (10, 10)], corners: Bevel)`. A wire's corners can be square, cut at 45 degrees (`Bevel`) or `Round`, whether it is drawn by hand or not; Route automatically forgets the drawn corners. Wires drawn by hand are laid first, so the automatic ones go around them. They move with their parts when every part on the net moves, follow a renamed part, are copied and pasted with their parts, and go with their connection. `examples/drawn_wires.ron` has some.
* **Wire colors.** A net can have a color, set in Properties and kept in the file under `wire_colors`, by net: `"clk": "orange"`, a name or `#rrggbb`. It is drawn as a band around the net's wires. The line in the middle stays as it is, so its color, width and dashes still tell the value. Setting it covers all the nets that tunnels join; versions before 0.30.0 refuse a file with wire colors. The example machines all use the same colors, from the table in `examples/wire_colors.py`.
* **Selecting and arranging.** A selection box dragged to the right takes what is inside it; dragged to the left, when it is drawn dashed, also what it touches, except a frame that it lies within. Align and space (`app/arrange.rs`) works on parts and drawings, on the schematic and on the front panel, in whole grid units, so gaps that cannot be equal differ by one.
* **Tunnels renamed together.** With **Rename all** ticked in Properties, a tunnel's new label goes to every tunnel in the circuit that had the old one, as one change, so they stay connected. The status bar says so when the new label joins them to others.
* **Only what changed is drawn anew** (`drawn.rs`). The canvas is a list of elements: the ground with its grid, each net, each part. Each keeps its triangles, and what it was drawn from: a net its value, a part its value and what its display shows, and both whether they are selected. In the next frame an element that would be drawn from the same is taken as it is, and the others write their triangles over their old ones. All are drawn again when the view, the theme or the circuit changes, or when egui moves the letters in the font's texture. While the circuit runs, the palette's buttons out of sight are not laid out either, unless a screen reader is on.
* **Undo** keeps whole snapshots of the file (up to 200). Edits are small and files are small, so this is simpler and safer than command objects.
* **After a crash.** On the desktop, unsaved changes are copied to the user's data folder at most every 20 seconds (`app/recovery.rs`), and the copy goes once they are saved or discarded. Each window holds a lock file beside its copy while it runs; a copy whose lock is free was left behind by a window that did not get to close, and the next one to start offers it.
* **Simulation in the editor** builds a `Simulator` from the document and rebuilds it after every edit, starting again at time 0 but keeping switch settings. Each frame advances simulated time by the chosen speed (simulated time per real second), within a wall-clock budget, so a busy circuit slows down rather than freezing the UI. What is still owed once a frame is laid out is simulated while that goes to the graphics card and the editor waits for the screen: another thread (`app/worker.rs`) is given the simulator until the next frame, which has it back before anything else. So nothing else in the editor has to share it. That does not happen in a browser, which has no thread to give it to, nor on a computer with one processor.
* **Tools**: the Edit tool selects, moves and wires; the Interact tool flips switches and holds buttons. Most actions also have keys (F1 lists them). While the simulation runs, the circuit cannot be edited: the canvas takes the Interact tool, and the palette, the properties and the edit commands wait until it is paused.
* **Testing**: UI tests drive the real app through simulated mouse and keyboard input with `egui_kittest`, no window or GPU needed. An ignored test renders screenshots for visual review.

### In the browser

The same editor runs in a browser, built for WebAssembly by `dls-web` (`scripts/build-web.sh` writes `web/pkg`, which `web/index.html` loads); every push to `main` publishes it at <https://ellisgl.github.io/digilogisim/>. A page has no files and no threads, so a few things work differently:

* **Files.** The example circuits, with their ROM images, are built into the program and kept in a small in-memory file system under `/examples`, which File > Examples lists; subcircuits and ROMs load from it as from a disk. File > Open reads a file the user picks, and Save downloads the circuit.
* **Sound** plays through Web Audio: each frame's samples become a buffer, queued to start as the one before ends. The audio starts when Run is pressed, since a page may only make sound once the user has done something.
* **Speed.** The simulation runs on the page's one thread, between frames, as on the desktop. WebAssembly is slower than native code, so a large circuit reaches less of real time.
* **Serial.** A page cannot listen on a TCP port, so there is no Telnet-to-UART bridge: a serial port's terminal window is the other end of the line.
* **Plugins** load as WASM modules a user picks, compiled by the browser's own engine next to the editor's; a plugin built into the editor works too, as on the desktop. A page cannot open a file by itself, so a plugin is loaded again in each visit.

## File format

* RON, one file per circuit plus optional library files for parts.
* Every file starts with a format version. Older files are upgraded by migration code in `dls-format`.
* Parts and nets are keyed by unique name and stored as sorted maps, so saving is deterministic and git diffs stay small.
* `Option` fields can be written without `Some(...)`, and unknown fields are errors (typos are caught, not ignored).
* Memory images (ROM contents) can be inline or referenced as external files: hex words, Intel HEX or, for a name that ends in `.bin`, raw bytes. Intel HEX files are known by their first line, and an address in one that is beyond the memory goes where the memory's own address lines put it. Words wider than 8 bits take several bytes, least significant first, or most significant first for a ROM or RAM with `byte_order: HighFirst`.

Example (M0 syntax):

```ron
Circuit(
    format_version: 1,
    name: "counter",
    nets: { "clk": 1, "count": 4, "next": 4, "one": 4 },
    parts: {
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "plus_one": (kind: Constant(width: 4, value: "1"), pins: { "out": "one" }),
        "add": (kind: Adder(width: 4), pins: { "a": "count", "b": "one", "sum": "next" }),
        "reg": (kind: Register(width: 4, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "count" }),
    },
)
```

Parts may also carry a schematic position, `pos: (x, y)` in grid units, `rotation: 0 | 90 | 180 | 270` (degrees clockwise) and `mirror: true` (mirrored left to right, about the part's own vertical axis, before it is turned; names, digits, keys and rows of switches move to the other side but still read from left to right). These are layout only: connectivity always comes from `pins`, so a file without positions still simulates, and the editor places such parts automatically. Format version 2 added these fields; version 1 files load unchanged. Version 3 gave `Button` fields: `Button(active_low: true)` gives 1 until it is pressed. A bare `Button`, as older files have it, still loads. It also added `Throw(momentary: true)`: a push button with changeover contacts (SPDT, or DPDT with `poles: 2`), thrown to its other contact only while held down.

### Front panels

A circuit can carry a front panel: a user-facing view of some of its parts (displays, lights, switches, buttons) at their own places, with the wires and logic hidden. A part on the panel is the same part as on the schematic, so it shows and takes the same values; only its place differs. The panel can have a color, which draws a plate behind its parts, and its own text and shapes (see [Text and shapes](#text-and-shapes)). A part's `label` replaces its name under it on the panel; an empty label shows nothing. `label_at` puts the label on another side of the part: `Below` (the default, left out of the file), `Above`, `Left` or `Right`. `key` names a key that works a button or switch while the circuit runs (`"R"`, `"5"`, `"Space"`, `"Left"`), and `pad` a button of a game pad (`Up`, `Down`, `Left`, `Right`, `A`, `B`, `X`, `Y`, `L`, `R`, `Start` or `Select`); with `show_keys: true` the panel shows them beside the labels. Versions before 0.26.0 cannot read a file that uses these. Every part the panel names must exist in the circuit, which is checked when the file loads.

```ron
panel: (
    color: "navy",
    parts: {
        "lights": (pos: (4, 4), label: "ACCUMULATOR", label_at: Above),
        "switch_register": (pos: (4, 10), label: "SWITCH REGISTER"),
    },
    drawings: [(shape: Text(text: "digilogisim 12", size: 1.5), pos: (4, 0))],
),
```

Panels saved before drawings had `labels: [(text: ..., pos: ..., size: ...)]`; they still load, as text drawings.

In the editor, P (or the toolbar) switches between the schematic and the panel, each with its own view. A part's properties put it on the panel, set its label and pick the side the label is on. On the panel, the Edit tool drags parts to arrange them, and Delete takes them off the panel without removing them from the circuit; the palette offers only text and shapes there. The Interact tool plays it. See `examples/front_panel.ron`. `dls compile` exports a panel as a standalone app: see [Compiled simulation](#compiled-simulation).

### Text and shapes

The schematic and the front panel each have their own `drawings`: text, rectangles, ellipses and lines, for notes, titles, frames around groups of parts, and dividers. They are for whoever reads the circuit and take no part in it; only the editor reads them. Sizes and positions are in grid units; `pos` is the top-left corner (a line's start). A color is a name or `#rrggbb`; left out, it is the color of text. Text with `fixed_width: true` is drawn in a font whose characters are all equally wide, for tables.

```ron
drawings: [
    (shape: Text(text: "ALU\nflags", size: 2.0), pos: (1, 2)),
    (shape: Text(text: "A B | Y\n0 1 | 1", fixed_width: true), pos: (1, 20)),
    (shape: Rect(size: (8, 5)), pos: (0, 0), color: "blue"),
    (shape: Ellipse(size: (6, 4), filled: true), pos: (12, 0)),
    (shape: Line(to: (6, 0)), pos: (0, 8)),
],
```

In the editor, the palette's Drawing group places them. One is picked on its lines, or anywhere inside text and filled shapes; it moves, copies and deletes with the parts, and Properties edit its text, size, font, fill and color.

### Subcircuits and parameters

A `Subcircuit(path: "file.ron")` part uses another circuit file; its pins are that file's `Port` parts, by name, or in the order that the file's `port_order: ["d", "clk", "q"]` gives. Parts inside get the instance name as a prefix (`fa0/x1`), and so do their nets. A file can declare parameters by the settings each one changes, as `part.field` (`width`, `addr_width`, `select`, `inputs`, `delay`) or `nets.name` (a net's width). The file's own values are the defaults, so a parameterized circuit still opens, runs and tests on its own:

```ron
params: { "width": ["d.width", "q.width", "reg.width", "nets.d", "nets.q"] },
```

An instance sets values by name: `Subcircuit(path: "register.ron", params: { "width": "16" })`. See `examples/params`.

### Chips

Behavioral parts written in Rust are kept in a library by name and placed with `Chip(name: "6502")`, plus `params: { ... }` for chips that take parameters. A subcircuit parameter can target a chip's parameter as `part.param`. The editor lists the library's chips in the palette by category.

With `package: true` a chip is drawn as its DIP package, pins in datasheet order. A 7400 or 4000 series chip has a pin per package pin anyway. A chip with buses, such as a 6502 or a 6522, is wired a pin per bit instead: its package pins are named for the bits of its pins (`d3` is bit 3 of `d`, `addr15` bit 15 of `addr`), and loading joins each bus to those nets through a merge (inputs), a split (outputs) or a bus tap (both ways, passing pull-ups through weakly). The chip is the same part either way; the package costs simulation speed, as the bus and the chips' pins on it become one net with a driver for each pin, all of which are resolved whenever a bit of the bus changes, so the block view is the faster one.

### Gate-level and behavioral forms

A circuit file can name a behavioral part that does the same job, so a subcircuit can be simulated either way:

```ron
behavioral: (kind: Register(width: 8, initial: "0"), pins: { "load": "en" }),
```

`pins` maps ports to the part's pins where their names differ. Every port must meet a pin of the same width and direction, which is checked when the file loads. A subcircuit parameter reaches the behavioral part as `behavioral.field`. Each instance chooses: `Subcircuit(path: "register.ron", form: Behavioral)`, or the default gate level. The editor offers the choice in the properties panel for circuits that have a behavioral form.

### Tests

A circuit file can carry tests, run by `dls test` and by the editor's Tests window (Ctrl+T). Each test starts from a freshly built circuit that has settled after power-on. Inputs are named by input part; outputs by part (a probe, LED or output port) or by net. A `Table` sets each row's inputs, lets the circuit settle and checks its outputs (`-` means "don't check"); state carries over from row to row. An input of `C` is a clock pulse: 1 and back to 0, once the row's other inputs are set. A `Clock` that a test sets stands still in that test, and is worked by hand. A `Script` runs steps: `Set`, `Expect`, `Run("10us")`, `Pulse("clk")` (1 then 0, settling after each) and `Until(name, value, within)`. A test that checks no value at all fails, and says so. The editor can record a table of what the circuit does now, for up to 10 input bits.

```ron
tests: [
    Table(
        name: "truth table",
        inputs: ["a", "b", "cin"],
        outputs: ["sum", "cout"],
        rows: ["0 0 0 | 0 0", "0 1 1 | 0 1", "1 1 1 | 1 1"],
    ),
    Script(
        name: "counts to 8",
        steps: [Until(name: "led3", value: "1", within: "10us"), Expect({ "led0": "0" })],
    ),
],
```

Delays are written per part as `delay: "10ns"` or rise/fall `delay: "8ns/12ns"`, with optional `delay_mode: Transport`. Values use `0b...`, `0x...` or decimal, with `x` / `z` digits allowed in binary and hex.

## Plugins

A plugin is an ordinary Rust crate of chips: parts that implement the `Component` trait from `dls-plugin-api`, listed as `ChipInfo`s with its `plugin!` macro, which declares the crate's `PLUGIN` with the crate's name, version and directory from Cargo. A circuit places a plugin's chip by name, as any other: `Chip(name: "lfsr")`. The same crate can be delivered two ways:

1. **Built in (first).** A program installs the plugin when it starts, before it loads a circuit (`dls_plugin_api::install(&my_parts::PLUGIN)`), and the plugin's chips join the library after Digilogisim's own; a plugin with a chip whose name is taken is refused. The editor and `dls` are library functions (`dls_gui::run`, `dls_cli::main`), so the editor or `dls` with a plugin is a program of a few lines. [`examples/plugins/lfsr-noise`](../examples/plugins/lfsr-noise) is a plugin with one chip, a linear-feedback shift register, and its examples are those two programs. A program built without a circuit's plugin says that the chip it cannot find may be a plugin's. Built in, a plugin runs at full native speed, and it works in the WASM build.
2. **Loaded as a WASM module.** The same crate, built for `wasm32-unknown-unknown` as a `cdylib` with a `wasm` feature of its own, is a module the editor (File > Plugins > Load plugin) and `dls --plugin FILE` load without being rebuilt; `dls-plugin-host` loads it, via [wasmtime](https://wasmtime.dev/) on desktop and the browser's own WASM engine on the web, and installs its chips as a plugin. One file works on every platform, it is sandboxed (a downloaded part cannot touch the host's files, and has at most 256 MB of memory on desktop), and it does not depend on the Rust compiler version. With the feature, `plugin!` also writes the module's exports (`dls_plugin_api::module`): they describe the chips, build parts by number, and evaluate each part in a `PartHost` inside the module. The editor passes a part's inputs in and takes its drives (with any delay of their own) and wake-ups out, all through the module's memory, so every call takes and gives only 32-bit integers, as the browser's engine wants. A part is copied inside the module for rewinding. The editor on desktop loads the plugins of its last session again when it starts; a browser cannot open a file by itself, so there a plugin is loaded again by hand. [`examples/plugins/lfsr-noise`](../examples/plugins/lfsr-noise) builds as a 99 KB module. A part that never returns does not stop the program: as a module is loaded, a counter is written into it, which each function the module exports fills when called and each turn of each loop takes one from, trapping at zero (a function that calls itself without end runs out of stack, which traps too). A call may make 2<sup>30</sup> turns, about a second of a loop that does nothing; the limit counts turns rather than time so that a part runs the same on a slow machine as on a fast one. A plugin stopped this way, or by a panic, runs no more, and its parts drive `X`, until a chip of it is next built (as when the simulation is restarted): the module then starts afresh, for the parts built from then on. A part with pass pins (switch contacts) is given what the rest of each such pin's net drives, strong and weak, with its inputs, and drives both back. A part's device (`Component::device`) is in the module too: the module says of each part whether it shows a picture and takes keys. The editor asks for the picture as it draws (`dls_picture`, which says only that nothing changed when the picture's number is the one the editor has), and keys typed go in with the part's next evaluation. **Not yet:** sound, serial ports, joysticks, mice and MIDI from a plugin's part, built in or in a module: the editor finds those among its own parts by type.

**Not used:** native dynamic libraries (`.so` / `.dll` / `.dylib`). Rust has no stable ABI, workarounds such as `abi_stable` add a lot of complexity, loading them is `unsafe`, and they cannot run on the web.

**Compiled circuits.** A plugin loaded as a module cannot be compiled in: `dls compile` asks for a `dls` built with it. The program `dls compile` writes depends on each plugin whose chips the circuit uses, by the directory the plugin's crate was built from, and installs it before it loads the circuit: the plugin runs there natively, as its own crate. Compiling builds the circuit, so it takes a `dls` with the plugin. A plugin part with two-state code (`Component::eval_bits`) can also name its type (`Component::codegen`, with `as_any_mut` giving the part itself), and the generated code then calls its code directly (see [Compiled simulation](#compiled-simulation)): ten of the example's shift registers, clocked at 1 MHz, run about 13% faster for it.

**Performance:** each evaluation of a part in a module copies its inputs in and its drives out, and calls into the module, which costs more than a call to a part built in. That is fine for larger parts (a CPU, a UART, a video chip) but too slow for single gates. Built in, and in compiled circuits, plugins run natively.

## External I/O

All I/O goes through an I/O layer so the core engine stays platform-free and builds for WASM:

* Keyboard: the `keyboard` chip is an ASCII keyboard with a strobe and a buffer; the editor types into it from a focused screen window or its own Keyboard window. Mouse and gamepad later.
* Audio output: speakers write samples stamped with simulation time into a buffer that is resampled to the audio device, so pitch stays correct even when the simulation runs slower than real time.
* Video: the `monitor` chip draws a picture from sync and color signals with NTSC, PAL, SECAM or VGA timing (or custom timing), and the `text_screen` chip is a memory-mapped character display. The editor shows each in its own window.
* Any part can be a screen or a keyboard: a part offers what it shows its user and takes from them as a `Device` (`Component::device`), with a picture to show and typed keys to take, and the editor and a compiled program's window show and type on every part that has one, whatever its type. The monitor, the text screen and the keyboard are such parts; so can a plugin's be.
* Real time: while running, each frame simulates the wall-clock time since the last one at the chosen speed (1 s/s is real time). Time a slow frame could not finish is caught up later, up to 0.1 s, and the toolbar shows the speed actually reached.
* Serial: maps to a host serial port or a terminal window
* MIDI in / out
* Network: see below
* File I/O: loading memory images, logging output

### Network: Telnet to UART

The first network feature is a **Telnet-to-UART bridge**. A UART part can be set to listen on a TCP port. A host Telnet client (or `nc`) that connects becomes the terminal on the other end of the simulated serial line: bytes received from the socket go to the UART's RX, and bytes the UART transmits go back to the socket.

* Handles basic Telnet option negotiation (character mode, echo off) so clients behave like a serial terminal.
* Baud rate is honored in simulation time, so a running program sees realistic UART timing.
* Desktop only. Browsers cannot listen on TCP ports; in the browser, the serial port's terminal window is the terminal.
* Simulated Ethernet controllers and other network features are left for later versions.

## Analog-ish parts

### 555 / 556 timer

The 555 is a **behavioral part**. The external timing resistors and capacitor are properties of the part, not separate components; the schematic symbol can draw them for realism.

| Mode | Behavior |
|---|---|
| Astable | Free-running: f = 1.44 / ((R1 + 2·R2)·C), duty = (R1 + R2) / (R1 + 2·R2). Frequency and duty cycle can also be entered directly. |
| Monostable | A falling edge on TRIG starts a high pulse of t = 1.1·R·C. Retriggering during a pulse behaves like the real chip. |
| Bistable | TRIG sets and THRESH resets, like an SR latch. |

* **RESET** is a normal digital input (active low).
* **CV** (control voltage) is optional: unconnected by default, or a parameter that scales the thresholds and therefore the timing.
* An optional **tolerance / jitter** parameter mimics real-world component spread, using a seeded random generator so runs repeat exactly.
* R and C values can be entered in standard notation (`4k7`, `10uF`).
* A **556** is two independent 555 timers in one package.

The 555 only schedules events at its output edges, so it costs very little to simulate even in large circuits.

## Accessibility

Accessibility is a requirement from M1 onward, not a later polish task:

* **Scalable UI**: global UI scale for larger text, icons, and controls (egui's zoom factor, Ctrl + / Ctrl -), remembered between sessions. The toolbar takes more rows where the window is too narrow for one, and as many in a run as before it, so that the circuit stays in its place. *(M1)*
* **Separate canvas scaling**: View > Schematic lines and labels makes wires, outlines and the names around parts heavier (1.5 or 2 times) at any zoom, remembered between sessions; text inside a part keeps to the part. Exported pictures use it too. *(M6)*
* **High-contrast themes** for both light and dark modes, beside the standard themes. A test checks every theme's colors against WCAG contrast ratios. *(M1)*
* **Color is never the only signal**: wire states also differ by line style, for example solid for 0 / 1, dashed for `Z`, and hatched or marked for `X`, with optional value labels on buses. The default palette is colorblind-safe.
* **A whole net can be highlighted**: a click on a wire, a connected pin or a tunnel, also while the circuit runs, or N for the selected part's nets one after another. Its wires get a halo on both sides of any tunnels, its pins rings and its tunnels frames, so that shapes show it and not only a color; Properties lists what is on it, each part a link that goes there.
* **Looking inside a subcircuit** (a double click, Enter, or **Look inside** in Properties) shows its schematic in place of the circuit's, with the values of that instance, while the simulation goes on; a bar says where it is, and leads back out (Backspace). It is only for looking: the document, its front panel, saving and the simulator stay those of the open circuit, whose flat names (`cpu/alu/carry`) give the values. Waveforms and breakpoints take its nets by those names. A subcircuit simulated in its behavioral form has nothing inside.
* **Find** (Ctrl+F) lists the parts, nets, tunnels and texts with a name, or the parts of a kind (`7400`, `register`), and goes from one to the next: a part is selected, a net highlighted, and the view moves there if it is out of sight.
* **Keyboard-only editing**: place, wire, select, and run without a mouse. / finds a part and Enter places it; ] and [ select part by part, arrow keys move it; in Properties, each pin has a field that connects it to `part.pin` or to a net by name, and a Disconnect button. Keys cannot be rebound yet.
* **Screen-reader support** through egui's [AccessKit](https://github.com/AccessKit/accesskit) integration for menus, panels, and dialogs. The canvas is a labelled node (Schematic or Front panel) whose description says what is selected: a part's kind, each pin's net and what else is on it, and the values while simulating; a wire's net, its ends and how it is drawn; the highlighted net, its value and its pins; or, with nothing selected, the circuit's size and the keys to move around it (] and [ step from part to part). The status bar is a polite live region, so messages such as the part just selected are read out. A test opens the editor's windows and menus and checks that every button, field, list and slider has a name to read. *(M6)*
* **Reduced motion**: nothing on the canvas animates; values change only as the simulation does. An option will come with any animation.
* **Large print output**: File > Export picture saves the schematic or the front panel as SVG, PNG or PDF, at sizes up to extra large print (45 pixels or points per grid unit), in print colors (black on white, thick lines) or as on screen, with or without the simulation's values. The picture is drawn by the same code as the screen, into egui shapes with no window, which become SVG; `resvg` and `svg2pdf` make the PNG and the PDF from it, with the editor's own fonts embedded. In the browser, the picture downloads. *(M6)*

## License

BSD-3-Clause. Logisim-evolution and Digital are GPL: reading their file formats is fine, but code must not be ported from them.
