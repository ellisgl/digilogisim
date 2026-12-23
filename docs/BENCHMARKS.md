# Benchmarks

How fast Digilogisim runs its example machines and its engine benchmarks, measured on one computer and recorded release by release. Speeds are a multiple of **real time**: at 1.00x a machine runs as fast as the hardware it models, and at 0.20x a second of the machine's time takes five seconds.

## The computer

Every result here comes from the same computer, unless it says otherwise:

* **CPU:** Intel Core i3-1125G4, a low-power laptop chip (4 cores, 8 threads, 2.0 GHz base, 3.7 GHz boost)
* **System:** Linux, x86-64
* **Build:** release, Rust 1.100.1

Results vary by a few percent from run to run, so each figure is the median of three runs. Compare figures only from the same computer.

## How a circuit can run

* **Interactive simulator**: what the editor, `dls run` and `dls test` use. It is event-driven and four-state (0, 1, X, Z), and every part has its own delay.
* **Compiled program**: `dls compile` (or the editor's File > Compile) writes a Rust program that runs the circuit two-state, a gate delay at a time, with its gates, chips and memories as code of their own. Given a time, such as `cargo run --release -- 1s`, it runs that long as fast as it can and prints its speed. With `--verify`, it runs beside the interactive simulator and checks that every net agrees.
* **Four-state block**: the plain gates, and the combinational parts that need no timers, sorted into one block that runs with no delay inside the interactive simulator, keeping `X` and `Z`, while every other part runs as usual. `dls compile --four-state` writes the block as Rust code; the "compiled" rows of `cargo bench -p dls-format`, measured here, interpret it instead.

## Example machines

Version 0.13.0. Interactive: `dls run --until 100ms`. Compiled: the program `dls compile` writes, run for 1 s; "matches" is `--verify` over 100 ms.

| Machine | Clock | Interactive | Compiled | Compiled matches the simulator |
|---|---|---|---|---|
| [SAP-1](../examples/sap1): 8-bit microcoded computer with 16 bytes of RAM and a front panel | 100 kHz (FAST) | 3.45x | 15.8x | yes |
| [micro6502](../examples/micro6502): 6502 microcomputer with text screen, keyboard and speaker | 1 MHz | 0.66x | 3.00x | yes |
| [TTL-8](../examples/ttl8): 8-bit computer built from 7400-series chips | 1 MHz | 0.23x | 1.88x | yes |
| [EPROMMINT](../examples/eprommint): 8-bit CPU whose ALU, addressing and sequencing are EPROM lookup tables | 1 MHz | 0.140x | 1.26x | no, from 22.5 µs (below) |
| [BE-6502-SER](../examples/BE-6502-SER): Ben Eater's 6502 computer with a serial port, running BASIC | 1 MHz | 0.74x | 1.59x | yes |
| [BE-6502-LCD](../examples/BE-6502-LCD): Ben Eater's 6502 computer with a character LCD | 1 MHz | 1.19x | 2.46x | yes |
| [MCS-4](../examples/mcs4): Intel 4004 trainer with ROMs, RAM, a shift register and a hex keypad | 2.96 MHz | 0.57x | 1.45x | yes |
| [i8008](../examples/i8008): Intel 8008 board with 4 KiB of RAM, switches, LEDs and hex digits | 2 MHz | 0.71x | 2.37x | yes |
| [COSMAC ELF](../examples/cosmac_elf): CDP1802 with front panel, hex display and CDP1861 graphics | 1.76 MHz | 0.90x | 2.21x | yes |

TTL-8, EPROMMINT and the SAP-1 build their CPUs from parts: 7400-series chips and EPROMs, or the editor's registers, counters and ROMs. The others have a CPU written in Rust, with chips around it.

EPROMMINT's compiled program goes its own way from 22.5 µs of its run. Its circuit has timing races that the compiled engine, whose gates all take the same time, settles differently from the simulator. The first is at the 21.5 µs clock edge, where the address register latches the data bus while the splash ROM's address changes: the simulator gives the ROM its 100 ns access time, so the register catches the old byte, while compiled the new byte comes first. Up to 0.12.0 the compiled engine delayed the ROM's address by a step through a bus tap it ran as a part, and the first race was the one at 24.5 µs, between an address decoder's enable and its select lines ([#9](https://github.com/ellisgl/digilogisim/issues/9#issuecomment-7971456352)). Its compiled speed is for that run.

The compiled micro6502 and COSMAC ELF figures are below 0.12.0's, but they are not slower: measured beside a build of 0.12.0's compiled engine on the same day, they ran 2% and 4% faster ([#25](https://github.com/ellisgl/digilogisim/pull/25)). From one day to another this computer runs some programs several percent faster or slower.

## Engine benchmarks

`cargo bench -p dls-parts --bench engine`: the interactive simulator on circuits built for the purpose, version 0.13.0.

| Benchmark | Measures | Run | Events a second | Evaluations a second |
|---|---|---|---|---|
| Inverter chain: 1,000,000 inverters, 4 edges through them | Raw event throughput | 403 ms | 12.4 M | 12.4 M |
| Inverter chain: 1,000 inverters, 2,000 edges | The same, in a small circuit | 195 ms | 10.3 M | 10.3 M |
| 64-bit accumulator (a register and an adder), 200,000 clocks | A small clocked circuit | 80 ms | 15.1 M | 10.0 M |
| 2048-bit accumulator, 200,000 clocks | Wide values | 138 ms | 8.7 M | 5.8 M |
| 65,536-bit accumulator, 5,000 clocks | Very wide values | 30 ms | 0.99 M | 0.66 M |

Building the million-inverter circuit takes 1.3 s; the others build in under a millisecond.

## Example computers benchmark

`cargo bench -p dls-format --bench circuits`: three example machines in the interactive simulator and as a four-state block, version 0.13.0.

| Machine | Simulated | Interactive simulator | Four-state block |
|---|---|---|---|
| SAP-1 | 200 ms | 3.76x (85 parts, 8.7 M events a second) | 4.31x (67 parts outside the block) |
| micro6502 | 100 ms | 0.66x (37 parts, 8.5 M events a second) | 0.67x (21 parts outside the block) |
| TTL-8 | 20 ms | 0.22x (106 parts, 7.7 M events a second) | 0.17x (106 parts outside the block) |

A gate in the block is not an event, so the two compare by speed only. TTL-8 keeps all 106 of its parts outside the block, and runs slower as a block than without one.

## History

Every release's Linux download from GitHub, run on the computer above with the examples it shipped with: `dls run --until 100ms`, the median of three runs, taken in rounds over all the releases. These are interactive-simulator speeds only. A download has no source to build a compiled program from. A dash means the machine was not in that release yet.

| Release | SAP-1 | micro6502 | TTL-8 | BE-6502-LCD | EPROMMINT | MCS-4 | i8008 | COSMAC ELF | BE-6502-SER |
|---|---|---|---|---|---|---|---|---|---|
| 0.2.0 | 0.26x | – | – | – | – | – | – | – | – |
| 0.3.0 | 0.44x | 0.71x | – | – | – | – | – | – | – |
| 0.4.0 | 0.43x | 0.64x | – | – | – | – | – | – | – |
| 0.5.0 | 0.44x | 0.66x | 0.20x | – | – | – | – | – | – |
| 0.6.0 | 0.43x | 0.66x | 0.19x | – | – | – | – | – | – |
| 0.6.1 | 0.43x | 0.64x | 0.20x | – | – | – | – | – | – |
| 0.6.2 | 0.44x | 0.66x | 0.20x | – | – | – | – | – | – |
| 0.7.0 | 0.43x | 0.64x | 0.20x | 1.2x | – | – | – | – | – |
| 0.7.1 | 0.45x | 0.67x | 0.19x | 1.2x | – | – | – | – | – |
| 0.8.0 | 0.43x | 0.66x | 0.21x | 1.2x | 0.090x | – | – | – | – |
| 0.8.1 | 0.41x | 0.63x | 0.20x | 1.2x | 0.089x | – | – | – | – |
| 0.9.0 | 0.42x | 0.66x | 0.19x | 1.1x | 0.088x | – | – | – | – |
| 0.10.0 | 0.42x | 0.64x | 0.20x | 1.1x | 0.088x | 0.52x | 0.66x | 0.88x | – |
| 0.11.0 | 3.7x (new design) | 0.67x | 0.21x | 1.2x | 0.091x | 0.55x | 0.69x | 0.83x | 0.70x |
| 0.11.1 | 3.5x | 0.68x | 0.20x | 1.2x | 0.092x | 0.55x | 0.68x | 0.90x | 0.76x |
| 0.12.0 | 3.8x | 0.66x | 0.22x | 1.2x | 0.093x | 0.56x | 0.70x | 0.87x | 0.74x |
| 0.13.0 | 3.5x | 0.66x | 0.23x | 1.2x | 0.14x | 0.57x | 0.71x | 0.90x | 0.74x |

* **0.3.0** brought the engine's first speed work. Events are grouped by timestamp, clocked parts sample their data inputs instead of being woken by them, values up to 64 bits wide take fast paths, and splitters and mergers are derived nets. The SAP-1 did 31% fewer evaluations and ran 1.7x faster.
* **From 0.3.0 to 0.11.1** every machine ran at the same speed, within the noise: runs of one release varied by up to 10%, and a few by 20%. TTL-8, micro6502 and the SAP-1 changed in 0.6.1, but did exactly the same number of evaluations as before, so their rows compare across it.
* **0.11.0** replaced the SAP-1 with a new design that has a front panel. It runs at its 100 kHz FAST clock, where the old one ran at 1 MHz, so its speeds before and after do not compare.
* **0.12.0** skips falling clock edges ([below](#0120)): six of the machines did 8% to 30% fewer evaluations, but only TTL-8 ran clearly faster, by about 10%. Most of the time is the simulator's own work rather than the parts' ([Where the time goes](#where-the-time-goes)).
* **0.13.0** joins two-way bus taps whose wires cross ([below](#0130)), which makes EPROMMINT 1.5x faster, and has DIP chips read only the inputs that changed, a few percent for TTL-8 and EPROMMINT. Its row comes from a local build of the release commit, measured before the download existed.
* The 0.12.0 download runs within a few percent of a local build (Example machines, above).

## Changes by version

### 0.13.0

* **Two-way bus taps whose wires cross are joined too** ([#23](https://github.com/ellisgl/digilogisim/issues/23)). The interactive simulator keeps the nets such taps join as one net ([#24](https://github.com/ellisgl/digilogisim/pull/24)), and the compiled kernel keeps them in one word ([#25](https://github.com/ellisgl/digilogisim/pull/25)), as they already did for taps whose wires are in a row. Three of EPROMMINT's four two-way taps cross wires. Measured beside the build before each change:

  | Machine | Interactive | Compiled |
  |---|---|---|
  | EPROMMINT | 1.46x faster | 1.13x faster (9% fewer parts computed) |
  | COSMAC ELF | within noise | 1.04x faster |
  | SAP-1 | within noise | 1.03x faster |
  | micro6502 | within noise | 1.02x faster |

  The compiled gains outside EPROMMINT come from splitters and mergers that put bits in another order, which the kernel now leaves out too.

* **A DIP chip reads only the inputs that changed since its last evaluation** ([#22](https://github.com/ellisgl/digilogisim/issues/22)). A chip reads about 9.4 inputs, and about 2.4 of them have changed. Interactive, measured beside the build before, over 100 ms: TTL-8 3.7–4.6% faster, EPROMMINT 3.1–3.9%, the others within 2%.

### 0.12.0

* **The interactive simulator skips clocked parts on a falling clock edge** ([#10](https://github.com/ellisgl/digilogisim/issues/10)). Measured with the skip on and off in the same build, over 20 ms:

  | Machine | Evaluations | Speed |
  |---|---|---|
  | TTL-8 | 998,552 → 698,552 (−30%) | 0.17x → 0.19x |
  | SAP-1 | 76,317 → 58,325 (−24%) | within noise |
  | EPROMMINT | 967,917 → 859,630 (−11%) | within noise |
  | micro6502 | 515,459 → 477,823 (−7%) | within noise |

* **Two-state code for the 7414, 74151, 74153, 74238 and 74573** ([#9](https://github.com/ellisgl/digilogisim/issues/9)). EPROMMINT, which uses 11 of these chips, runs 0.35x → 0.50x in the compiled kernel (run in-process without generated code, as the tests run it, over 20 ms).

## Where the time goes

A profile of TTL-8 in the interactive simulator (`perf`, 100 ms simulated), version 0.13.0:

| Where | Share |
|---|---|
| Evaluating DIP chips (`DipChip::evaluate`) | 23% |
| The main loop (`Simulator::run_until`) | 21% |
| Calling parts (`Simulator::call_part`) | 11% |
| Resolving nets (`Simulator::resolve`) | 10% |
| Derived nets (`Simulator::derive`) | 5% |
| Scheduling drives and queueing parts | 8% |
| The event queue | 8% |

Most of the time is the simulator's own work rather than the parts. Even free DIP chips would make TTL-8 at most about 1.3x faster ([#11](https://github.com/ellisgl/digilogisim/issues/11)).

## Tried and dropped

Ideas that were measured and left out, so that they are not tried again without something new. Speeds are interactive, measured beside the build without the change.

* **Two-state code for DIP chips when nothing is unknown** ([#11](https://github.com/ellisgl/digilogisim/issues/11)). A prototype for TTL-8's combinational chips gave TTL-8 +2.7% and EPROMMINT nothing. The registers and counters would need two state layouts kept in step, for at most about 1% more. Closed as not worth it.
* **Telling a DIP chip which pins woke it** ([#22](https://github.com/ellisgl/digilogisim/issues/22)): a bitmask of woken pins. It was dropped in favour of a stamp of when each net last changed.
* **Net change stamps kept on the simulator** (#22), reached through a field of the part's context. Machines without DIP chips ran 1.6–3% slower. Keeping the stamps in the scheduler, which the context reaches already, costs them no cycles (1.3% more instructions).
* **Handing parts the stamp as an argument** rather than in their context (#22). No gain; reverted.
* **Calling simple parts directly instead of through `dyn Component`**, as [gsim](https://github.com/artentus/gsim) keeps its simple components in an enum. Measured before trying it: the indirect call is about 0.8% of micro6502's run, which calls gates more than any other example. On TTL-8 and EPROMMINT almost every call goes to a DIP chip, ROM, RAM or the clock. Not worth moving the gates into `dls-core`.
* **Clearing only the bits that were set**, as perfect6502 does. Nothing to gain: queued parts and changed nets are marked with stamps and never cleared, the block clears each dirty bit as it takes the item, and work lists clear in constant time.
* **Recomputing derived nets of one bit regardless** of whether their bit changed ([#31](https://github.com/ellisgl/digilogisim/pull/31)). That test is a coin flip the processor guesses wrong about half the time, which costs BE-6502-SER about 2% in cycles. But skipping it gave up the gain on every machine: nearly all the savings come from one-bit fields. Joining the test to the next ones with `&` instead of `&&` left the branch misses as they were (0.56M against 0.34M on main) and added instructions. Queueing a derived net without a branch at all, by always writing it and advancing the list by 0 or 1, would need `unsafe` code and was not tried.
* **A tally of drivers on nets with four or more** strong drivers ([#32](https://github.com/ellisgl/digilogisim/pull/32)). SAP-1 and micro6502 ran about 3% slower: their buses have a few tri-state drivers of all eight bits, and updating eight bits of tally costs more than visiting six drivers. Nets need at least nine.

## Measuring

Measure on a quiet computer, plugged in, with nothing else heavy running (a build in the background slows a run several times over), from a release build, and take the median of three runs. When adding results, say which version or commit they come from.

**Interactive simulator.** `dls run` prints the speed of the run itself, not counting loading:

```sh
cargo build --release -p dls-cli
target/release/dls run --until 100ms --watch clock_out examples/ttl8/computer.ron
```

`--watch` names any one net, so that the run does not end by printing every net.

**Compiled program.** Write the program's crate, then run it for a stretch of simulated time:

```sh
target/release/dls compile examples/ttl8/computer.ron --out ttl8
cd ttl8
cargo run --release -- 1s                # speed
cargo run --release -- 100ms --verify    # matches the interactive simulator?
```

Each generated crate is a workspace of its own. Setting `CARGO_TARGET_DIR` to one directory for several of them builds Digilogisim's crates once instead of once each.

**Older releases.** A release's download holds `dls` and the examples it shipped with, so `dls run` measures it the same way.

**Benchmarks.** `cargo bench -p dls-parts --bench engine` and `cargo bench -p dls-format --bench circuits`. `DLS_BENCH_SCALE` shrinks or grows their work; CI runs both at 0.1 to catch large regressions.

**Profiles.** `perf record -g target/release/dls run --until 100ms ...`, then `perf report --no-children`, shows where the time goes.

**Small changes.** A change of a few percent is within the noise of a median of three. Run the two builds alternately, at least five runs each. Compare cycles and instructions from `perf stat -e cycles:u,instructions:u` as well as speed, and drop each measure's highest and lowest run. Run this way, main against itself still differs by up to 2%. Moving code also shifts how the loop's machine code lines up, which can change a machine's cycles by 1–4% with exactly the same instructions. A gain is believable when the instructions fall too. When cycles rise with fewer instructions, `perf stat -e branch-misses:u`, and `perf record -e branch-misses:u` to find where, often explain it.
