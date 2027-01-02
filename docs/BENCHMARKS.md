# Benchmarks

How fast Digilogisim runs its example machines and its engine benchmarks, measured on one computer and recorded release by release. Speeds are a multiple of **real time**: at 1.00x a machine runs as fast as the hardware it models, and at 0.20x a second of the machine's time takes five seconds.

## The computer

Every result here comes from the same computer, unless it says otherwise:

* **CPU:** Intel Core i3-1125G4, a low-power laptop chip (4 cores, 8 threads, 2.0 GHz base, 3.7 GHz boost)
* **System:** Linux, x86-64
* **Build:** release, Rust 1.101.0, guided by a profile (`scripts/build-pgo.sh`) for the interactive simulator from 0.20.0 on; before that, a plain release build, with Rust 1.100.1 for 0.19.0 and older

Results vary by a few percent from run to run, and by up to 10% from day to day, mostly with the processor's clock. From 0.14.0 each figure is the average of the middle three of five runs, run alternately with the release before ([Measuring](#measuring)); figures up to 0.13.0 are the median of three runs. Compare figures only from the same computer, and best from the same day.

## How a circuit can run

* **Interactive simulator**: what the editor, `dls run` and `dls test` use. It is event-driven and four-state (0, 1, X, Z), and every part has its own delay.
* **Compiled program**: `dls compile` (or the editor's File > Compile) writes a Rust program that runs the circuit two-state: a gate delay at a time, or from 0.26.1 with each part's own delay, if the circuit needs that. The program is an engine written for that one circuit, with every part and net as code of its own. Given a time, such as `cargo run --release -- 1s`, it runs that long as fast as it can and prints its speed. With `--verify`, it runs beside the interactive simulator and checks that every net agrees.
* **Four-state block**: the plain gates, and the combinational parts that need no timers, sorted into one block that runs with no delay inside the interactive simulator, keeping `X` and `Z`, while every other part runs as usual. `dls compile --four-state` writes the block as Rust code; the "compiled" rows of `cargo bench -p dls-format`, measured here, interpret it instead.

## Example machines

Version 0.30.0, and 0.31.0 runs them as fast. Interactive: `dls run --until 100ms` (the SAP-1 400 ms, the COSMAC ELF 200 ms). Compiled: the program `dls compile` writes, run for 1 s (the SAP-1 10 s); "matches" is `--verify` over 100 ms, for EPROMMINT over 700 ms, and for SLICE-16 and the COSMAC ELF over 1 s.

| Machine | Clock | Interactive | Compiled | Compiled matches the simulator |
|---|---|---|---|---|
| [SAP-1](../examples/sap1): 8-bit microcoded computer with 16 bytes of RAM and a front panel | 100 kHz (FAST) | 5.85x | 200x | yes |
| [micro6502](../examples/micro6502): 6502 microcomputer with text screen, keyboard and speaker | 1 MHz | 1.128x | 14.3x | yes |
| [TTL-8](../examples/ttl8): 8-bit computer built from 7400-series chips | 1 MHz | 0.668x | 8.92x | yes |
| [EPROMMINT](../examples/eprommint): 8-bit CPU whose ALU, addressing and sequencing are EPROM lookup tables | 1 MHz | 0.388x | 2.53x | yes, with its parts' own delays (below) |
| [BE-6502-SER](../examples/BE-6502-SER): Ben Eater's 6502 computer with a serial port, running BASIC | 1 MHz | 1.074x | 8.28x | yes |
| [BE-6502-SD](../examples/BE-6502-SD): the same with an SD card for BASIC's programs | 1 MHz | 1.086x | 8.19x | yes |
| [BE-6502-LCD](../examples/BE-6502-LCD): Ben Eater's 6502 computer with a character LCD | 1 MHz | 1.924x | 15.8x | yes |
| [MCS-4](../examples/mcs4): Intel 4004 trainer with ROMs, RAM, a shift register and a hex keypad | 2.96 MHz | 0.739x | 13.3x | yes |
| [i8008](../examples/i8008): Intel 8008 board with 4 KiB of RAM, switches, LEDs and hex digits | 2 MHz | 1.018x | 22.2x | yes |
| [COSMAC ELF](../examples/cosmac_elf): CDP1802 with front panel, hex display and CDP1861 graphics | 1.76 MHz | 1.231x | 8.33x | yes |
| [Altair 8800](../examples/altair8800): Intel 8080 with the front panel's switches and lamps, and a serial terminal | 2 MHz | 0.251x | 4.57x | yes |
| [Altair 8800 with floppy disks](../examples/altair_cpm): the same with 64K and two drives, starting CP/M | 2 MHz | 0.243x | 4.16x | yes |
| [EGL80](../examples/egl80): Z80 home computer that draws its own picture, with BASIC | 4 MHz | 0.187x | 2.54x | yes |
| [SLICE-16](../examples/slice16): 16-bit computer made of Am2900 bit slices, with its microcode in ROM | 1 MHz | 0.177x | 1.11x | yes, with its parts' own delays (below) |
| [Sprite-80](../examples/sprite80): Z80 home computer with a TMS9918A and an AY-3-8910, playing a game | 3.58 MHz | 0.385x | 4.44x | yes |
| [Z80 stopwatch](../examples/z80_stopwatch): Z80 with a CTC, a PIO, an 8254 and an 8255, run by interrupts | 2 MHz | 0.443x | 1.86x | yes |

TTL-8, EPROMMINT and the SAP-1 build their CPUs from parts: 7400-series chips and EPROMs, or the editor's registers, counters and ROMs. The others have a CPU written in Rust, with chips around it.

The Altairs are measured with the RUN switch held, and the COSMAC ELF with RUN up, as they otherwise wait for someone at the front panel; the Altair with floppy disks also has a jump to its boot ROM at address 0, and reads CP/M from its disk meanwhile. SLICE-16, the Z80 stopwatch, the EGL80 and EPROMMINT are the slowest machines when compiled. The EGL80's shift register runs from an 8 MHz dot clock, and its processor draws the picture, so that hardly any of the circuit is ever at rest.

EPROMMINT needs its parts' own delays, and `dls compile` finds that out by itself. At the 21.5 µs clock edge its address register latches the data bus while the splash ROM's address changes: the ROM takes its 100 ns access time, so the register catches the old byte. Without the delays (`--timing steps`), as in every version before 0.26.1, all gates and chips take the same time and the new byte comes first. The program then runs at 7.60x and goes its own way from 22.5 µs. With them it is alike through the whole splash. Up to 0.12.0 the compiled engine delayed the ROM's address by a step through a bus tap it ran as a part, and the first race was the one at 24.5 µs, between an address decoder's enable and its select lines ([#9](https://github.com/ellisgl/digilogisim/issues/9#issuecomment-7971456352)).

SLICE-16 waits for its RUN key, so a 4 kHz clock presses it. With its parts' own delays, its program is alike at all 1,004,000 edges of a second. Without them it ran at 1.66x in 0.26.1, and is alike at 2223 clock edges, until a bit of its serial line changes within 50 ns of one: a program without delays counts in gate delays and not in nanoseconds, so the bit comes just after the edge in one and just before it in the other. The machine's test of its own processor still runs alike from start to end, in the project's tests. `dls compile` notices the difference only because the key is pressed here: for the example as it comes, ask for `--timing delays`.

**The COSMAC ELF was measured in reset** up to 0.26.1, as nobody had put its RUN switch up. That goes for its figures in the [history](#history) and in the sections [by version](#changes-by-version), unless they say that RUN was up. Its processor stood still, and only the clock and the video chip had something to do; with RUN up, 1.4 times as many parts are computed. It also hid that the compiled program was one machine cycle off: as RUN goes up, the simulator's video chip counted a pulse that the program's did not, so that the picture began a machine cycle apart, which cannot be seen. In 0.26.2 neither counts it, and the two are alike at all 1,760,642 clock edges of a second.

Speeds differ from day to day: 0.26.0's programs, measured beside these, ran up to 13% below the figures that stood here before. Compare versions in the sections [below](#changes-by-version), where both ran on the same day, and not with older figures.

## Engine benchmarks

`cargo bench -p dls-parts --bench engine`: the interactive simulator on circuits built for the purpose, version 0.20.0, in a plain build.

| Benchmark | Measures | Run | Events a second | Evaluations a second |
|---|---|---|---|---|
| Inverter chain: 1,000,000 inverters, 4 edges through them | Raw event throughput | 322 ms | 15.5 M | 15.5 M |
| Inverter chain: 1,000 inverters, 2,000 edges | The same, in a small circuit | 167 ms | 12.0 M | 12.0 M |
| 64-bit accumulator (a register and an adder), 200,000 clocks | A small clocked circuit | 67 ms | 18.0 M | 12.0 M |
| 2048-bit accumulator, 200,000 clocks | Wide values | 119 ms | 10.1 M | 6.7 M |
| 65,536-bit accumulator, 5,000 clocks | Very wide values | 34 ms | 0.89 M | 0.59 M |

Building the million-inverter circuit takes 1.4 s; the others build in under a millisecond. Run alternately with 0.19.0's benchmark on the same day, the two inverter chains take 5–8% longer and the others 2–4%: every part now has a check of whether it can be left alone ([below](#0200)), which never saves anything here.

## Example computers benchmark

`cargo bench -p dls-format --bench circuits`: three example machines in the interactive simulator and as a four-state block, version 0.20.0, in a plain build.

| Machine | Simulated | Interactive simulator | Four-state block |
|---|---|---|---|
| SAP-1 | 200 ms | 4.91x (85 parts, 11.4 M events a second) | 4.03x (67 parts outside the block) |
| micro6502 | 100 ms | 0.95x (37 parts, 12.3 M events a second) | 0.71x (21 parts outside the block) |
| TTL-8 | 20 ms | 0.56x (106 parts, 9.9 M events a second) | 0.17x (106 parts outside the block) |

Run alternately with 0.19.0's benchmark on the same day, the interactive simulator was 1.29 times as fast on micro6502, 1.10 on the SAP-1 and the same on TTL-8, and the block 2–5% slower. The interactive simulator is now the faster of the two on all three, and much the faster on TTL-8, whose chips take their pins as words only there. A gate in the block is not an event, so the two compare by speed only. TTL-8 keeps all 106 of its parts outside the block, and gains nothing from it.

## History

Every release's Linux download from GitHub, run on the computer above with the examples it shipped with: `dls run --until 100ms`, the median of three runs, taken in rounds over all the releases. These are interactive-simulator speeds only. A download has no source to build a compiled program from. A dash means the machine was not in that release yet. Three rows were measured on days when the computer ran everything about 6% slower: 0.21.0, 0.23.0 and 0.31.0. They are corrected for that, as the notes below the table say.

| Release | SAP-1 | micro6502 | TTL-8 | BE-6502-LCD | EPROMMINT | MCS-4 | i8008 | COSMAC ELF | BE-6502-SER | Altair 8800 | EGL80 | SLICE-16 | Sprite-80 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 0.2.0 | 0.26x | – | – | – | – | – | – | – | – | – | – | – | – |
| 0.3.0 | 0.44x | 0.71x | – | – | – | – | – | – | – | – | – | – | – |
| 0.4.0 | 0.43x | 0.64x | – | – | – | – | – | – | – | – | – | – | – |
| 0.5.0 | 0.44x | 0.66x | 0.20x | – | – | – | – | – | – | – | – | – | – |
| 0.6.0 | 0.43x | 0.66x | 0.19x | – | – | – | – | – | – | – | – | – | – |
| 0.6.1 | 0.43x | 0.64x | 0.20x | – | – | – | – | – | – | – | – | – | – |
| 0.6.2 | 0.44x | 0.66x | 0.20x | – | – | – | – | – | – | – | – | – | – |
| 0.7.0 | 0.43x | 0.64x | 0.20x | 1.2x | – | – | – | – | – | – | – | – | – |
| 0.7.1 | 0.45x | 0.67x | 0.19x | 1.2x | – | – | – | – | – | – | – | – | – |
| 0.8.0 | 0.43x | 0.66x | 0.21x | 1.2x | 0.090x | – | – | – | – | – | – | – | – |
| 0.8.1 | 0.41x | 0.63x | 0.20x | 1.2x | 0.089x | – | – | – | – | – | – | – | – |
| 0.9.0 | 0.42x | 0.66x | 0.19x | 1.1x | 0.088x | – | – | – | – | – | – | – | – |
| 0.10.0 | 0.42x | 0.64x | 0.20x | 1.1x | 0.088x | 0.52x | 0.66x | 0.88x | – | – | – | – | – |
| 0.11.0 | 3.7x (new design) | 0.67x | 0.21x | 1.2x | 0.091x | 0.55x | 0.69x | 0.83x | 0.70x | – | – | – | – |
| 0.11.1 | 3.5x | 0.68x | 0.20x | 1.2x | 0.092x | 0.55x | 0.68x | 0.90x | 0.76x | – | – | – | – |
| 0.12.0 | 3.8x | 0.66x | 0.22x | 1.2x | 0.093x | 0.56x | 0.70x | 0.87x | 0.74x | – | – | – | – |
| 0.13.0 | 3.5x | 0.66x | 0.23x | 1.2x | 0.14x | 0.57x | 0.71x | 0.90x | 0.74x | – | – | – | – |
| 0.14.0 | 3.7x | 0.66x | 0.22x | 1.1x | 0.15x | 0.52x | 0.65x | 0.83x | 0.69x | – | – | – | – |
| 0.15.0 | 3.8x | 0.67x | 0.23x | 1.2x | 0.15x | 0.53x | 0.67x | 0.83x | 0.70x | – | – | – | – |
| 0.16.0 | 4.5x | 0.77x | 0.26x | 1.3x | 0.16x | 0.67x | 0.85x | 0.91x | 0.77x | – | – | – | – |
| 0.17.0 | 4.6x | 0.78x | 0.26x | 1.3x | 0.16x | 0.66x | 0.86x | 0.91x | 0.77x | 0.19x | 0.13x | – | – |
| 0.18.0 | 4.6x | 0.78x | 0.26x | 1.3x | 0.16x | 0.65x | 0.84x | 0.92x | 0.78x | 0.19x | 0.14x | – | – |
| 0.19.0 | 4.7x | 0.80x | 0.62x | 1.5x | 0.34x | 0.69x | 0.86x | 0.96x | 0.86x | 0.19x | 0.14x | – | – |
| 0.20.0 | 5.8x | 1.1x | 0.69x | 1.9x | 0.39x | 0.76x | 1.0x | 1.1x | 1.1x | 0.25x | 0.20x | – | – |
| 0.21.0 | 5.9x | 1.1x | 0.68x | 1.9x | 0.40x | 0.77x | 1.1x | 1.1x | 1.0x | 0.25x | 0.19x | – | – |
| 0.22.0 | 5.8x | 1.1x | 0.65x | 1.9x | 0.38x | 0.75x | 1.0x | 1.1x | 1.1x | 0.25x | 0.19x | – | – |
| 0.23.0 | 5.9x | 1.1x | 0.67x | 1.9x | 0.38x | 0.75x | 1.0x | 1.1x | 1.1x | 0.25x | 0.19x | – | – |
| 0.24.0 | 5.9x | 1.1x | 0.67x | 1.9x | 0.38x | 0.74x | 1.0x | 1.1x | 1.1x | 0.25x | 0.19x | 0.17x | – |
| 0.25.0 | 5.8x | 1.1x | 0.68x | 1.9x | 0.38x | 0.74x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.17x | 0.39x |
| 0.26.0 | 5.8x | 1.1x | 0.67x | 1.9x | 0.38x | 0.73x | 1.0x | 1.1x | 1.1x | 0.25x | 0.19x | 0.17x | 0.39x |
| 0.26.1 | 5.8x | 1.1x | 0.66x | 1.9x | 0.38x | 0.73x | 1.0x | 1.0x | 1.1x | 0.25x | 0.19x | 0.17x | 0.39x |
| 0.26.2 | 5.8x | 1.1x | 0.67x | 1.9x | 0.37x | 0.74x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.18x | 0.39x |
| 0.27.0 | 5.7x | 1.1x | 0.67x | 1.9x | 0.38x | 0.73x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.17x | 0.38x |
| 0.28.0 | 5.7x | 1.1x | 0.67x | 1.9x | 0.38x | 0.74x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.18x | 0.39x |
| 0.29.0 | 5.7x | 1.1x | 0.66x | 1.9x | 0.38x | 0.71x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.17x | 0.39x |
| 0.30.0 | 5.8x | 1.1x | 0.67x | 1.9x | 0.39x | 0.74x | 1.0x | 1.2x | 1.1x | 0.25x | 0.19x | 0.18x | 0.39x |
| 0.31.0 | 5.8x | 1.1x | 0.65x | 2.0x | 0.39x | 0.73x | 1.0x | 1.2x | 1.1x | 0.25x | 0.18x | 0.18x | 0.39x |

* **0.3.0** brought the engine's first speed work. Events are grouped by timestamp, clocked parts sample their data inputs instead of being woken by them, values up to 64 bits wide take fast paths, and splitters and mergers are derived nets. The SAP-1 did 31% fewer evaluations and ran 1.7x faster.
* **From 0.3.0 to 0.11.1** every machine ran at the same speed, within the noise: runs of one release varied by up to 10%, and a few by 20%. TTL-8, micro6502 and the SAP-1 changed in 0.6.1, but did exactly the same number of evaluations as before, so their rows compare across it.
* **0.11.0** replaced the SAP-1 with a new design that has a front panel. It runs at its 100 kHz FAST clock, where the old one ran at 1 MHz, so its speeds before and after do not compare.
* **0.12.0** skips falling clock edges ([below](#0120)): six of the machines did 8% to 30% fewer evaluations, but only TTL-8 ran clearly faster, by about 10%. Most of the time is the simulator's own work rather than the parts' ([Where the time goes](#where-the-time-goes)).
* **0.13.0** joins two-way bus taps whose wires cross ([below](#0130)), which makes EPROMMINT 1.5x faster, and has DIP chips read only the inputs that changed, a few percent for TTL-8 and EPROMMINT. Its row comes from a local build of the release commit, measured before the download existed.
* **0.14.0** recomputes derived nets only when their bits change, and keeps a tally of the drivers of busy nets ([below](#0140)). Its row comes from a local build of main before the release, run alternately with a build of 0.13.0, five runs each, the middle three averaged; that day 0.13.0 ran several percent below its own row, so compare 0.14.0 with 0.13.0 through the table in [0.14.0](#0140), not through these two rows.
* **0.15.0** has the compiler build the event loop better ([below](#0150)): 1–5% faster on every machine. Its row comes from a local build before the release, run alternately with a build of 0.14.0.
* **0.16.0** stops the event loop stalling on values it has just written, and no longer wakes parts for clock edges that do nothing to them ([below](#0160)): 8–26% faster on every machine. Its row comes from a local build before the release, run alternately with a build of 0.15.0.
* **0.17.0** adds the Altair 8800 and the EGL80; the others run as before. Its row comes from a local build before the release, run alternately with a build of 0.16.0.
* **0.18.0** speeds up compiled programs, which this table does not show ([below](#0180)). Its row comes from a local build before the release, run alternately with a build of 0.17.0.
* **0.19.0** simulates the common 7400-series chips a word of pins at a time ([below](#0190)): TTL-8 2.2x and EPROMMINT 2.1x as fast. Its row comes from a local build before the release, run alternately with a build of 0.18.0. That one ran up to 11% above its own row that day, so compare the two in [0.19.0](#0190).
* **0.20.0** leaves out many evaluations that change nothing, and its programs are built guided by a profile ([below](#0200)): 1.08 to 1.44 times as fast. Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.19.0.
* **0.21.0** adds media that can change while a circuit runs, and simulates as fast as 0.20.0 ([below](#0210)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.20.0. That was a slow day, with 0.20.0 about 6% below its own row, so each figure is raised by as much as 0.20.0 fell short on that machine. What was measured is in [0.21.0](#0210).
* **0.21.1** has no row: it only corrects the ROMs of BE-6502-SER and BE-6502-SD, and was not measured.
* **0.21.2** has no row: it only changes how the cassette deck is shown and worked, and was not measured.
* **0.21.3** has no row: it changes the BASIC of the 6502 computers and how the 6551 and 6850 time their bits in compiled programs, and was not measured.
* **0.22.0** takes a clock of unknown level as an edge that may have been, which costs machines with many clocked chips up to about 2% ([below](#0220)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.21.3. That one ran within 3% of 0.21.0's row that day.
* **0.23.0** imports circuits and adds parts, and simulates as fast as 0.22.0 ([below](#0230)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.22.0. That was a slow day too, with 0.22.0 about 6% below its own row, and the figures are raised in the same way. What was measured is in [0.23.0](#0230).
* **0.24.0** adds the Am2900 chips and SLICE-16, and simulates as fast as 0.23.0 ([below](#0240)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.23.0. That one ran within 4% of its own row that day.
* **0.25.0** adds parts and two computers with a Z80, and simulates as fast as 0.24.0 ([below](#0250)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.24.0. That one ran within 3% of its own row that day.
* **0.26.0** adds game pads and keys for front panels, and simulates as fast as 0.25.0 ([below](#0260)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.25.0. That one ran within 3% of its own row that day.
* **0.26.1** gives compiled programs their parts' own delays where they need them, which this table does not show, and simulates as fast as 0.26.0 ([below](#0261)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.26.0. That one ran within 3% of its own row that day.
* **0.26.2** speeds up the COSMAC ELF's video chip; the others simulate as fast as in 0.26.1 ([below](#0262)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.26.1. That one ran within 4% of its own row that day.
* **0.27.0** adds relays, and switches with contacts in compiled programs, and simulates about 1% slower than 0.26.2 ([below](#0270)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.26.2. That one ran within 5% of its own row that day.
* **0.27.1** has no row: it only corrects the code of compiled programs with contacts in a ring, and was not measured.
* **0.27.2** has no row: it adds the VCC and GND symbols and changes how LEDs and relays are drawn, and was not measured.
* **0.28.0** looks for updates and installs them, and simulates as fast as 0.27.0 ([below](#0280)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.27.0. That one ran within 5% of its own row that day.
* **0.28.1** has no row: it adds the examples to the menu of the desktop editor, and was not measured.
* **0.28.2** has no row: it only corrects a message in the status bar, and was not measured.
* **0.29.0** keeps unsaved changes in case of a crash and reads Intel HEX files, and simulates as fast as 0.28.0 ([below](#0290)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.28.0. That one ran within 5% of its own row that day.
* **0.30.0** looks inside subcircuits and colors wires, and simulates as fast as 0.29.0 ([below](#0300)). Its row comes from a local build before the release, built as the download is, run alternately with a build of 0.29.0. That one ran within 6% of its own row that day.
* **0.30.1** has no row: it adds colors to serial terminals. Run alternately with 0.30.0 before the release, `dls run` carried out the same instructions on every machine, and the speeds averaged 0.995x of 0.30.0's, and 1.003x in the editor. Compiled programs were not measured.
* **0.31.0** speeds up the editor, which this table does not show, and simulates as fast as 0.30.1 ([below](#0310)). Its row comes from the download, run alternately with 0.30.0's on the day of the release, in two sets of five runs. The computer was slow, with 0.30.0 about 6% below its own row, and the figures are raised in the same way as 0.21.0's.
* **0.31.1** has no row: it lets programs compiled for a browser simulate for more of the time ([below](#0311)). `dls run` runs the machines as it does in 0.31.0, and was not measured again.
* The COSMAC ELF's column is of a machine in reset up to 0.26.1 ([above](#example-machines)), and from 0.26.2 of one with RUN up. So measured, 0.26.0 runs it at 0.85x, 0.26.1 at 0.86x (0.93x on the day of 0.26.2), and 0.26.2 at 1.2x.
* The 0.12.0 download runs within a few percent of a local build (Example machines, above).

## Changes by version

### 0.31.1

Programs compiled for a browser run up to twice as fast. They drew a picture at every second refresh of the screen, and now draw one at each ([#230](https://github.com/ellisgl/digilogisim/pull/230)). They simulate only between two pictures, for up to 12 ms, so that gives them twice the time. Nothing was changed in how `dls run`, the editor and other compiled programs run the machines, and they were not measured again.

Three of the slowest machines, in headless Chromium with 60 refreshes a second, the two versions run alternately, five runs each, the highest and lowest dropped and the middle three averaged. "While simulating" is the speed with the time for drawing left out.

| Machine | 0.31.0 | 0.31.1 | Ratio | While simulating |
|---|---|---|---|---|
| EGL80 | 0.64x | 1.00x | 1.57 | 1.69x |
| Z80 stopwatch | 0.46x | 0.89x | 1.94 | 1.20x |
| SLICE-16 | 0.27x | 0.53x | 1.98 | 0.69x |

* **The EGL80 reaches real time**, and a program goes no faster than that.
* **The machines simulated for 37% of the time** before, and do now for up to 76%. A thread of its own could bring a program the rest ([#229](https://github.com/ellisgl/digilogisim/issues/229)).
* The processor ran at 3.4 GHz, as on the other [slow days](#measuring).

### 0.31.0

The editor draws only what changed since the last frame, and simulates on while it waits for the screen. Nothing was changed in how `dls run` or compiled programs run these machines since 0.30.1: `dls compile` writes the same code for all sixteen, so their programs were not measured again. Measured against 0.30.1 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged. Both were built guided by a profile.

"The editor" is `digilogisim --measure 500ms --hz 60`, which draws as for a window on a screen that refreshes 60 times a second, but has no graphics card to wait for. "A frame" is the time it takes to lay out and draw one while the circuit is paused.

| Machine | The editor, 0.30.1 | 0.31.0 | Ratio | A frame, 0.30.1 | 0.31.0 | `dls run`, 0.30.1 | 0.31.0 | Ratio | Instructions |
|---|---|---|---|---|---|---|---|---|---|
| SAP-1 | 4.33x | 5.01x | 1.16 | 1.8 ms | 0.8 ms | 5.51x | 5.47x | 0.99 | 0 |
| micro6502 | 0.903x | 0.999x | 1.11 | 1.0 ms | 0.7 ms | 1.075x | 1.094x | 1.02 | 0 |
| TTL-8 | 0.485x | 0.563x | 1.16 | 4.3 ms | 1.1 ms | 0.642x | 0.631x | 0.98 | +0.2% |
| EPROMMINT | 0.211x | 0.294x | 1.40 | 16.8 ms | 2.1 ms | 0.356x | 0.352x | 0.99 | +0.3% |
| BE-6502-SER | 0.829x | 1.015x | 1.22 | 1.9 ms | 0.8 ms | 1.003x | 1.018x | 1.02 | 0 |
| BE-6502-SD | 0.875x | 1.026x | 1.17 | 1.4 ms | 0.8 ms | 1.016x | 1.009x | 0.99 | 0 |
| BE-6502-LCD | 1.461x | 1.756x | 1.20 | 1.7 ms | 0.7 ms | 1.818x | 1.805x | 0.99 | 0 |
| MCS-4 | 0.588x | 0.656x | 1.12 | 1.0 ms | 0.7 ms | 0.691x | 0.690x | 1.00 | 0 |
| i8008 | 0.798x | 0.899x | 1.13 | 1.2 ms | 0.8 ms | 0.985x | 0.968x | 0.98 | 0 |
| COSMAC ELF | 0.898x | 1.057x | 1.18 | 1.5 ms | 1.1 ms | 1.142x | 1.150x | 1.01 | 0 |
| Altair 8800 | 0.176x | 0.221x | 1.26 | 2.8 ms | 0.9 ms | 0.235x | 0.237x | 1.01 | 0 |
| Altair 8800 with floppy disks | 0.161x | 0.208x | 1.30 | 3.1 ms | 1.0 ms | 0.226x | 0.227x | 1.01 | 0 |
| EGL80 | 0.136x | 0.164x | 1.21 | 2.1 ms | 1.2 ms | 0.176x | 0.177x | 1.01 | 0 |
| SLICE-16 | 0.115x | 0.150x | 1.31 | 3.4 ms | 1.0 ms | 0.167x | 0.163x | 0.97 | 0 |
| Sprite-80 | 0.288x | 0.330x | 1.15 | 1.2 ms | 0.8 ms | 0.349x | 0.370x | 1.06 | 0 |
| Z80 stopwatch | 0.322x | 0.391x | 1.21 | 1.8 ms | 0.8 ms | 0.418x | 0.412x | 0.98 | 0 |

* **The editor runs circuits 1.20 times as fast** on average, from 1.11 times for micro6502 to 1.40 times for EPROMMINT. That goes for circuits that cannot keep up with the speed they are set to; others have nothing to gain.
* **Only what changed is drawn** ([#225](https://github.com/ellisgl/digilogisim/issues/225)). Each net and part on the canvas keeps its triangles until it would be drawn from something else. Schematics with many wires gain the most: EPROMMINT's frames took 16.8 ms, more than a 60 Hz screen has for one. The less time a frame takes, the more is left for the simulation.
* **The time between frames is used** ([#227](https://github.com/ellisgl/digilogisim/issues/227)). Once a frame is laid out, another thread has the simulator until the next one begins. In that time the frame goes to the graphics card and waits for the screen, and the simulation used to stand still. Without a screen to wait for (`--measure` without `--hz`), there is less of it, and the editor runs 1.12 times as fast as 0.30.1's.
* **`dls run` is as fast as before**, with the same instructions to within 0.3%. Single machines differ by up to 6%, which is the luck of the layout, and there is no difference on average. It is still 1.08 times as fast as the editor, where it was 1.30 times: the simulation has to wait while a frame is laid out.
* **In a browser** there is no other thread to give the simulator to, so that only the faster drawing helps there. It was not measured.
* **The computer was slow that day.** With `dls run`, 0.30.1's figures here are about 6% below those of [0.30.0](#0300), which is as fast: the processor ran at 3.4 GHz, and at 3.6 GHz when 0.30.0 was measured. The downloads of 0.30.0 and 0.31.0, run alternately in two sets of five runs, differ by 0.3% on average, and 0.31.0 runs from 0.97x (TTL-8) to 1.01x as fast.

### 0.30.0

The editor looks inside subcircuits, finds things, highlights nets and colors wires, and the example machines' wires are colored. Nothing was changed in how the simulator or the compiled programs run these machines since 0.29.0. Measured against 0.29.0 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged. 0.29.0 had its own examples, which are the same without the colors.

The interactive simulator, both versions built guided by a profile. The editor is `digilogisim --measure 500ms`.

| Machine | 0.29.0 | 0.30.0 | Ratio | Instructions | Editor, 0.29.0 | Editor, 0.30.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.86x | 5.85x | 1.00 | +0.1% | 5.03x | 5.02x | 1.00 |
| micro6502 | 1.158x | 1.128x | 0.97 | 0 | 1.028x | 1.042x | 1.01 |
| TTL-8 | 0.671x | 0.668x | 0.99 | +0.1% | 0.501x | 0.476x | 0.95 |
| EPROMMINT | 0.384x | 0.388x | 1.01 | 0 | 0.253x | 0.254x | 1.00 |
| BE-6502-SER | 1.094x | 1.074x | 0.98 | +0.1% | 0.994x | 0.992x | 1.00 |
| BE-6502-SD | 1.057x | 1.086x | 1.03 | +0.1% | 1.044x | 1.037x | 0.99 |
| BE-6502-LCD | 1.882x | 1.924x | 1.02 | +0.1% | 1.743x | 1.730x | 0.99 |
| MCS-4 | 0.729x | 0.739x | 1.01 | 0 | 0.682x | 0.680x | 1.00 |
| i8008 | 1.025x | 1.018x | 0.99 | 0 | 0.945x | 0.932x | 0.99 |
| COSMAC ELF | 1.226x | 1.231x | 1.00 | 0 | 1.075x | 1.074x | 1.00 |
| Altair 8800 | 0.246x | 0.251x | 1.02 | 0 | 0.201x | 0.202x | 1.00 |
| EGL80 | 0.189x | 0.187x | 0.99 | 0 | 0.161x | 0.160x | 1.00 |
| SLICE-16 | 0.176x | 0.177x | 1.01 | 0 | 0.132x | 0.138x | 1.05 |
| Sprite-80 | 0.383x | 0.385x | 1.01 | 0 | 0.335x | 0.334x | 1.00 |
| Z80 stopwatch | 0.445x | 0.443x | 1.00 | 0 | 0.379x | 0.374x | 0.99 |

* **As fast as before.** `dls run` carries out the same instructions on every machine, to within 0.11%; the speeds differ by up to 3%, which is the luck of the layout. On average there is no difference, nor in the editor.
* **Colored wires take time to draw.** TTL-8 has 368 colored nets and takes 3.9 ms to draw a frame instead of 3.4 ms, which makes the editor 5% slower there; EPROMMINT, with all its wires drawn, takes 15.8 ms instead of 12.1 ms.
* **A slowdown found by this measurement** did not make it into the release. The compiler had made the simulator's main loop (`run_while`) part of the editor's own code, where it ran 4% slower on nearly every machine. It is now kept apart, as `dls run`'s loop was already.
* **`digilogisim --measure` is fairer.** It now has the editor on the heap, as the window does. On the stack, each build had it at one distance from the simulator's own variables, and an unlucky one costs a few percent. Both versions were measured the new way here.
* **The Altair with floppy disks** runs at 0.236x with 0.29.0 and 0.243x with 0.30.0.

Compiled programs, run for 1 s (the SAP-1 10 s):

| Machine | 0.29.0 | 0.30.0 | Ratio | Instructions |
|---|---|---|---|---|
| SAP-1 | 200x | 200x | 1.00 | +0.1% |
| micro6502 | 14.0x | 14.3x | 1.02 | 0 |
| TTL-8 | 8.89x | 8.92x | 1.00 | +0.2% |
| EPROMMINT, with its parts' delays | 2.57x | 2.53x | 0.98 | 0 |
| EPROMMINT, without | 7.63x | 7.60x | 1.00 | 0 |
| BE-6502-SER | 8.60x | 8.28x | 0.96 | 0 |
| BE-6502-SD | 8.42x | 8.19x | 0.97 | 0 |
| BE-6502-LCD | 15.6x | 15.8x | 1.01 | +0.1% |
| MCS-4 | 13.2x | 13.3x | 1.01 | 0 |
| i8008 | 22.3x | 22.2x | 1.00 | 0 |
| COSMAC ELF | 8.31x | 8.33x | 1.00 | 0 |
| Altair 8800 | 4.86x | 4.57x | 0.94 | 0 |
| Altair 8800 with floppy disks | 4.04x | 4.16x | 1.03 | 0 |
| EGL80 | 2.58x | 2.54x | 0.99 | 0 |
| SLICE-16, with its parts' delays | 1.10x | 1.11x | 1.01 | 0 |
| Sprite-80 | 4.45x | 4.44x | 1.00 | 0 |
| Z80 stopwatch | 1.98x | 1.86x | 0.94 | 0 |

* **As fast as before**, with the same instructions. The speeds differ by up to 6% either way from one build of a program to another, and not on average.

### 0.29.0

The editor keeps unsaved changes in case of a crash, pastes between windows, and lists the circuits opened last; memories read Intel HEX files; and the 7447 and 7448 have their ripple blanking output. Nothing was changed in how the simulator or the compiled programs run these machines since 0.28.0. Measured against 0.28.0 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged.

The interactive simulator, both versions built guided by a profile. The editor is `digilogisim --measure 500ms`.

| Machine | 0.28.0 | 0.29.0 | Ratio | Instructions | Editor, 0.28.0 | Editor, 0.29.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.71x | 5.73x | 1.00 | 0 | 4.95x | 4.75x | 0.96 |
| micro6502 | 1.145x | 1.145x | 1.00 | 0 | 1.031x | 1.028x | 1.00 |
| TTL-8 | 0.677x | 0.661x | 0.98 | 0 | 0.500x | 0.504x | 1.01 |
| EPROMMINT | 0.380x | 0.383x | 1.01 | 0 | 0.247x | 0.263x | 1.06 |
| BE-6502-SER | 1.079x | 1.085x | 1.01 | 0 | 0.988x | 0.992x | 1.00 |
| BE-6502-SD | 1.081x | 1.076x | 1.00 | 0 | 1.036x | 1.027x | 0.99 |
| BE-6502-LCD | 1.923x | 1.927x | 1.00 | 0 | 1.763x | 1.740x | 0.99 |
| MCS-4 | 0.731x | 0.707x | 0.97 | 0 | 0.668x | 0.681x | 1.02 |
| i8008 | 1.024x | 1.025x | 1.00 | 0 | 0.932x | 0.918x | 0.98 |
| COSMAC ELF | 1.223x | 1.249x | 1.02 | 0 | 1.107x | 1.083x | 0.98 |
| Altair 8800 | 0.250x | 0.246x | 0.98 | 0 | 0.203x | 0.197x | 0.97 |
| EGL80 | 0.193x | 0.188x | 0.97 | 0 | 0.163x | 0.160x | 0.98 |
| SLICE-16 | 0.178x | 0.174x | 0.98 | 0 | 0.134x | 0.137x | 1.02 |
| Sprite-80 | 0.384x | 0.387x | 1.01 | 0 | 0.337x | 0.337x | 1.00 |
| Z80 stopwatch | 0.449x | 0.444x | 0.99 | 0 | 0.383x | 0.385x | 1.00 |

* **As fast as before.** `dls run` carries out the same instructions on every machine; the speeds differ by up to 3%, and the editor's by up to 6%, which is the luck of the layout. On average there is no difference.
* **The Altair with floppy disks** runs at 0.240x with 0.28.0 and 0.239x with 0.29.0.

Compiled programs, run for 1 s (the SAP-1 10 s):

| Machine | 0.28.0 | 0.29.0 | Ratio | Instructions |
|---|---|---|---|---|
| SAP-1 | 199x | 201x | 1.01 | 0 |
| micro6502 | 14.2x | 13.9x | 0.99 | 0 |
| TTL-8 | 8.67x | 8.90x | 1.03 | 0 |
| EPROMMINT, with its parts' delays | 2.55x | 2.56x | 1.00 | 0 |
| EPROMMINT, without | 7.60x | 7.59x | 1.00 | 0 |
| BE-6502-SER | 8.53x | 8.43x | 0.99 | 0 |
| BE-6502-SD | 8.25x | 8.29x | 1.01 | 0 |
| BE-6502-LCD | 15.5x | 15.9x | 1.02 | 0 |
| MCS-4 | 14.1x | 13.3x | 0.95 | 0 |
| i8008 | 21.9x | 21.9x | 1.00 | 0 |
| COSMAC ELF | 8.44x | 8.22x | 0.97 | 0 |
| Altair 8800 | 4.56x | 4.86x | 1.07 | 0 |
| Altair 8800 with floppy disks | 4.23x | 4.04x | 0.96 | 0 |
| EGL80 | 2.52x | 2.59x | 1.03 | 0 |
| SLICE-16, with its parts' delays | 1.11x | 1.11x | 1.00 | 0 |
| Sprite-80 | 4.38x | 4.38x | 1.00 | 0 |
| Z80 stopwatch | 1.89x | 1.94x | 1.02 | 0 |

* **As fast as before**, with the same instructions. The speeds differ by up to 7% either way from one build of a program to another, and not on average.

### 0.28.0

The editor looks for new versions and installs them, protects the examples, and has wires drawn by hand follow the parts they join. Nothing was changed in the simulator or in what `dls compile` writes for these machines since 0.27.0. Measured against 0.27.0 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged.

The interactive simulator, both versions built guided by a profile. The editor is `digilogisim --measure 500ms`.

| Machine | 0.27.0 | 0.28.0 | Ratio | Instructions | Editor, 0.27.0 | Editor, 0.28.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.77x | 5.74x | 0.99 | 0 | 4.96x | 4.91x | 0.99 |
| micro6502 | 1.136x | 1.135x | 1.00 | 0 | 1.017x | 1.041x | 1.02 |
| TTL-8 | 0.664x | 0.665x | 1.00 | 0 | 0.500x | 0.494x | 0.99 |
| EPROMMINT | 0.380x | 0.381x | 1.00 | 0 | 0.259x | 0.252x | 0.97 |
| BE-6502-SER | 1.091x | 1.088x | 1.00 | 0 | 0.997x | 0.993x | 1.00 |
| BE-6502-SD | 1.096x | 1.078x | 0.98 | 0 | 1.028x | 1.016x | 0.99 |
| BE-6502-LCD | 1.865x | 1.917x | 1.03 | 0 | 1.699x | 1.765x | 1.04 |
| MCS-4 | 0.732x | 0.737x | 1.01 | 0 | 0.682x | 0.681x | 1.00 |
| i8008 | 1.010x | 1.025x | 1.01 | 0 | 0.935x | 0.941x | 1.01 |
| COSMAC ELF | 1.186x | 1.225x | 1.03 | 0 | 1.047x | 1.087x | 1.04 |
| Altair 8800 | 0.249x | 0.250x | 1.01 | 0 | 0.203x | 0.202x | 1.00 |
| EGL80 | 0.188x | 0.191x | 1.01 | 0 | 0.159x | 0.158x | 0.99 |
| SLICE-16 | 0.178x | 0.178x | 1.00 | 0 | 0.139x | 0.136x | 0.98 |
| Sprite-80 | 0.389x | 0.393x | 1.01 | 0 | 0.333x | 0.339x | 1.02 |
| Z80 stopwatch | 0.437x | 0.442x | 1.01 | 0 | 0.378x | 0.382x | 1.01 |

* **As fast as before.** `dls run` carries out the same instructions on every machine; the speeds differ by up to 3%, and the editor's by up to 4%, which is the luck of the layout. On average the two are within 1%.
* **The Altair with floppy disks** runs at 0.238x with 0.27.0 and 0.240x with 0.28.0.

Compiled programs, run for 1 s (the SAP-1 10 s):

| Machine | 0.27.0 | 0.28.0 | Ratio | Instructions |
|---|---|---|---|---|
| SAP-1 | 198x | 203x | 1.02 | 0 |
| micro6502 | 14.2x | 14.1x | 0.99 | 0 |
| TTL-8 | 8.83x | 8.87x | 1.00 | 0 |
| EPROMMINT, with its parts' delays | 2.51x | 2.49x | 0.99 | 0 |
| EPROMMINT, without | 7.48x | 7.45x | 1.00 | 0 |
| BE-6502-SER | 8.36x | 8.70x | 1.04 | 0 |
| BE-6502-SD | 8.39x | 8.13x | 0.97 | 0 |
| BE-6502-LCD | 15.8x | 15.4x | 0.98 | 0 |
| MCS-4 | 13.2x | 14.1x | 1.07 | 0 |
| i8008 | 22.3x | 21.7x | 0.97 | 0 |
| COSMAC ELF | 8.32x | 8.38x | 1.01 | 0 |
| Altair 8800 | 4.86x | 4.68x | 0.96 | 0 |
| Altair 8800 with floppy disks | 4.03x | 4.20x | 1.04 | 0 |
| EGL80 | 2.48x | 2.54x | 1.02 | 0 |
| SLICE-16, with its parts' delays | 1.11x | 1.09x | 0.98 | 0 |
| Sprite-80 | 4.43x | 4.39x | 0.99 | 0 |
| Z80 stopwatch | 2.02x | 1.90x | 0.94 | 0 |

* **As fast as before**, with the same instructions. The speeds differ by up to 7% either way from one build of a program to another, and not on average.

### 0.27.0

Compiled programs can have switches with contacts and relays ([#179](https://github.com/ellisgl/digilogisim/pull/179), [#184](https://github.com/ellisgl/digilogisim/pull/184)), and start as the editor does ([#185](https://github.com/ellisgl/digilogisim/pull/185)). Nothing was done for speed. Measured against 0.26.2 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged.

The interactive simulator, both versions built guided by a profile. The editor is `digilogisim --measure 500ms`.

| Machine | 0.26.2 | 0.27.0 | Ratio | Instructions | Editor, 0.26.2 | Editor, 0.27.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.92x | 5.68x | 0.96 | +0.6% | 4.82x | 4.82x | 1.00 |
| micro6502 | 1.149x | 1.100x | 0.96 | +0.6% | 1.034x | 1.011x | 0.98 |
| TTL-8 | 0.667x | 0.666x | 1.00 | +0.4% | 0.506x | 0.499x | 0.99 |
| EPROMMINT | 0.376x | 0.383x | 1.02 | +0.3% | 0.267x | 0.255x | 0.96 |
| BE-6502-SER | 1.082x | 1.066x | 0.99 | +0.6% | 1.005x | 0.968x | 0.96 |
| BE-6502-SD | 1.076x | 1.067x | 0.99 | +0.6% | 1.039x | 1.031x | 0.99 |
| BE-6502-LCD | 1.934x | 1.922x | 0.99 | +0.7% | 1.754x | 1.731x | 0.99 |
| MCS-4 | 0.742x | 0.729x | 0.98 | +0.7% | 0.691x | 0.672x | 0.97 |
| i8008 | 1.010x | 1.016x | 1.01 | +0.7% | 0.930x | 0.933x | 1.00 |
| COSMAC ELF | 1.208x | 1.236x | 1.02 | +0.7% | 1.082x | 1.080x | 1.00 |
| Altair 8800 | 0.253x | 0.251x | 0.99 | +0.6% | 0.202x | 0.197x | 0.98 |
| EGL80 | 0.192x | 0.190x | 0.99 | +0.6% | 0.162x | 0.158x | 0.97 |
| SLICE-16 | 0.177x | 0.175x | 0.99 | +0.2% | 0.136x | 0.138x | 1.01 |
| Sprite-80 | 0.393x | 0.383x | 0.98 | +0.6% | 0.343x | 0.337x | 0.98 |
| Z80 stopwatch | 0.445x | 0.442x | 0.99 | +0.5% | 0.379x | 0.380x | 1.00 |

* **About 1% slower** on average, with 0.2% to 0.7% more instructions on every machine. A single machine's speed differs by up to 4% either way, which the layout can do by luck, but the instructions are a small cost of this version. What part of it they come from was not traced.
* **The Altair with floppy disks** runs at 0.242x with 0.26.2 and 0.241x with 0.27.0.

Compiled programs, run for 1 s (the SAP-1 10 s):

| Machine | 0.26.2 | 0.27.0 | Ratio | Instructions |
|---|---|---|---|---|
| SAP-1 | 203x | 196x | 0.97 | +0.2% |
| micro6502 | 13.9x | 14.3x | 1.03 | -1.9% |
| TTL-8 | 8.80x | 8.98x | 1.02 | +0.3% |
| EPROMMINT, with its parts' delays | 2.54x | 2.52x | 0.99 | +0.1% |
| EPROMMINT, without | 7.74x | 7.53x | 0.97 | +0.3% |
| BE-6502-SER | 8.10x | 8.32x | 1.03 | +0.1% |
| BE-6502-SD | 8.33x | 8.45x | 1.01 | +0.1% |
| BE-6502-LCD | 15.8x | 15.8x | 1.00 | +0.1% |
| MCS-4 | 13.9x | 13.3x | 0.96 | 0 |
| i8008 | 23.0x | 22.7x | 0.99 | +0.1% |
| COSMAC ELF | 8.45x | 8.51x | 1.01 | +0.1% |
| Altair 8800 | 4.82x | 4.88x | 1.01 | +0.1% |
| Altair 8800 with floppy disks | 4.16x | 4.02x | 0.97 | +0.1% |
| EGL80 | 2.53x | 2.48x | 0.98 | 0 |
| SLICE-16, with its parts' delays | 1.11x | 1.10x | 1.00 | 0 |
| Sprite-80 | 4.32x | 4.47x | 1.03 | 0 |
| Z80 stopwatch | 1.92x | 2.04x | 1.06 | 0 |

* **As fast as before**, on average. The instructions are the same within 0.4%, but for micro6502's, 1.9% fewer; the rest is the luck of the layout, which here comes to 6% at most.
* **Starting** takes a program less than a millisecond longer, as it first lets the circuit settle as the editor does.

### 0.26.2

The COSMAC ELF's video chip, the CDP1861, is corrected and faster ([#174](https://github.com/ellisgl/digilogisim/pull/174)), and nothing else that takes time has changed. Both versions built guided by a profile, on the same day, run alternately, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.26.1 | 0.26.2 | Ratio | Instructions | Editor, 0.26.1 | Editor, 0.26.2 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.80x | 5.76x | 0.99 | -0.1% | 4.92x | 4.80x | 0.98 |
| micro6502 | 1.148x | 1.145x | 1.00 | -0.1% | 1.028x | 1.014x | 0.99 |
| TTL-8 | 0.669x | 0.667x | 1.00 | 0 | 0.500x | 0.488x | 0.98 |
| EPROMMINT | 0.380x | 0.371x | 0.98 | 0 | 0.255x | 0.255x | 1.00 |
| BE-6502-SER | 1.074x | 1.094x | 1.02 | 0 | 1.015x | 1.004x | 0.99 |
| BE-6502-SD | 1.081x | 1.097x | 1.02 | 0 | 1.051x | 1.029x | 0.98 |
| BE-6502-LCD | 1.867x | 1.878x | 1.01 | 0 | 1.729x | 1.738x | 1.01 |
| MCS-4 | 0.742x | 0.738x | 1.00 | -0.1% | 0.686x | 0.684x | 1.00 |
| i8008 | 1.030x | 1.030x | 1.00 | -0.1% | 0.935x | 0.918x | 0.98 |
| COSMAC ELF | 0.925x | 1.215x | 1.31 | -22.6% | 0.827x | 1.086x | 1.31 |
| Altair 8800 | 0.248x | 0.252x | 1.02 | -0.1% | 0.205x | 0.203x | 0.99 |
| EGL80 | 0.188x | 0.193x | 1.03 | -0.1% | 0.162x | 0.161x | 1.00 |
| SLICE-16 | 0.173x | 0.176x | 1.02 | 0 | 0.138x | 0.138x | 1.00 |
| Sprite-80 | 0.383x | 0.391x | 1.02 | -0.1% | 0.340x | 0.341x | 1.00 |
| Z80 stopwatch | 0.444x | 0.437x | 0.98 | -0.1% | 0.375x | 0.376x | 1.00 |

* **The COSMAC ELF** runs 1.31 times as fast, with RUN up for both versions, and takes 23% fewer instructions. Its video chip asked for memory each time it drove its pins; now it drives only those that change and asks for none, as no example machine does while it runs. The profile that guides the build was recorded with RUN up too, for the first time. Compiled, it runs at 7.75x instead of 7.55x, with 6% fewer instructions.
* **The others** differ by up to 3%, with the same instructions to within 0.1%: the luck of the layout. Their compiled programs were not measured, as they are the same as before.

### 0.26.1

A compiled program now has its parts' own delays if its circuit depends on them ([#171](https://github.com/ellisgl/digilogisim/pull/171)): EPROMMINT's and SLICE-16's do what the simulator does. Such a program is slower than one without. The BE-6502 machines' programs run faster than before. The interactive simulator runs as before. Measured against 0.26.0 on the same day, the two run alternately, five runs each, the highest and lowest dropped and the middle three averaged.

Compiled programs, run for 1 s:

| Machine | 0.26.0 | 0.26.1 | Ratio | Instructions |
|---|---|---|---|---|
| SAP-1 | 195x | 195x | 1.00 | 0 |
| micro6502 | 13.0x | 13.2x | 1.01 | 0 |
| TTL-8 | 7.93x | 8.37x | 1.06 | -0.9% |
| EPROMMINT, with its parts' delays | 6.00x | 2.37x | 0.40 | +115% |
| EPROMMINT, without | 5.94x | 7.20x | 1.21 | -17% |
| BE-6502-SER | 6.99x | 7.93x | 1.14 | -4.4% |
| BE-6502-SD | 7.05x | 7.88x | 1.12 | -4.4% |
| BE-6502-LCD | 13.4x | 14.9x | 1.11 | -5.3% |
| MCS-4 | 13.5x | 13.1x | 0.97 | -0.3% |
| i8008 | 21.0x | 21.6x | 1.03 | 0 |
| COSMAC ELF | 10.6x | 10.5x | 0.99 | 0 |
| Altair 8800 | 4.59x | 4.62x | 1.01 | 0 |
| Altair 8800 with floppy disks | 3.88x | 3.93x | 1.01 | 0 |
| EGL80 | 2.38x | 2.33x | 0.98 | -0.7% |
| SLICE-16, with its parts' delays | 1.65x | 1.04x | 0.63 | +68% |
| SLICE-16, without | 1.63x | 1.66x | 1.01 | -0.3% |
| Sprite-80 | 4.05x | 4.06x | 1.00 | 0 |
| Z80 stopwatch | 1.79x | 1.81x | 1.01 | 0 |

* **With delays,** what a pin does comes at its own time, where a step has many pins change together, so there is more to do: about twice the instructions for EPROMMINT, and two thirds more for SLICE-16. Without them, 0.26.0's programs went wrong from 22.5 µs and from 2.2 ms on. To find out what a circuit needs takes `dls compile` less than a second for each example.
* **The BE-6502 machines** run 11 to 14% faster, with 4 to 5% fewer instructions. A memory on a bus is now read straight from its cells, and their EEPROM too while it has nothing to write. Some of the gain in speed may be the layout of the program in memory.
* **EPROMMINT without delays** runs 1.21x as fast, as its EPROMs are read straight from their cells too, and a part that reads several bits of a net is now woken once for all of them.
* **The others** carry out the same instructions within 1%, and differ by no more than the layout can do by luck.

The interactive simulator, both versions built guided by a profile. The editor is `digilogisim --measure 500ms`.

| Machine | 0.26.0 | 0.26.1 | Ratio | Instructions | Editor, 0.26.0 | Editor, 0.26.1 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.70x | 5.81x | 1.02 | 0 | 4.77x | 4.99x | 1.05 |
| micro6502 | 1.143x | 1.122x | 0.98 | 0 | 1.003x | 1.006x | 1.00 |
| TTL-8 | 0.666x | 0.659x | 0.99 | 0 | 0.504x | 0.502x | 1.00 |
| EPROMMINT | 0.374x | 0.375x | 1.00 | +0.2% | 0.257x | 0.258x | 1.01 |
| BE-6502-SER | 1.097x | 1.056x | 0.96 | 0 | 0.988x | 0.988x | 1.00 |
| BE-6502-SD | 1.102x | 1.084x | 0.98 | 0 | 1.047x | 1.044x | 1.00 |
| BE-6502-LCD | 1.910x | 1.935x | 1.01 | 0 | 1.720x | 1.755x | 1.02 |
| MCS-4 | 0.730x | 0.733x | 1.00 | 0 | 0.660x | 0.689x | 1.04 |
| i8008 | 1.016x | 1.022x | 1.01 | 0 | 0.893x | 0.919x | 1.03 |
| COSMAC ELF | 1.137x | 1.020x | 0.90 | +5.9% | 1.043x | 1.049x | 1.01 |
| Altair 8800 | 0.245x | 0.251x | 1.02 | 0 | 0.196x | 0.197x | 1.01 |
| EGL80 | 0.186x | 0.185x | 1.00 | 0 | 0.152x | 0.163x | 1.07 |
| SLICE-16 | 0.175x | 0.173x | 0.99 | 0 | 0.135x | 0.138x | 1.02 |
| Sprite-80 | 0.387x | 0.388x | 1.00 | 0 | 0.336x | 0.340x | 1.01 |
| Z80 stopwatch | 0.438x | 0.439x | 1.00 | 0 | 0.380x | 0.369x | 0.97 |

* **All but the COSMAC ELF** run as fast as before: with `dls run` they average 0.1% slower, and in the editor all average 1.5% faster, with the same instructions.
* **The COSMAC ELF** was in reset for these tables ([above](#example-machines)). There it runs 10% slower with `dls run`, with 6% more instructions, although nothing it uses has changed. Its video chip, the CDP1861, asks for memory each time it drives its pins, which in reset is all the time, and what that costs depends on how the program's memory happens to lie: the downloads of the two versions differ by 1%. With RUN up, 0.26.1 runs as fast as 0.26.0: 0.86x and 0.85x with `dls run`, 0.76x and 0.77x in the editor, 7.65x and 7.69x compiled.

### 0.26.0

As fast as 0.25.0. This version brings game pads, keys for front panels and joysticks in compiled programs, and leaves the simulator's core as it was. Both versions built guided by a profile, run alternately on the same circuits, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.25.0 | 0.26.0 | Ratio | Instructions | Editor, 0.25.0 | Editor, 0.26.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.86x | 5.75x | 0.98 | 0 | 4.92x | 4.95x | 1.01 |
| micro6502 | 1.149x | 1.145x | 1.00 | 0 | 1.021x | 1.013x | 0.99 |
| TTL-8 | 0.672x | 0.671x | 1.00 | 0 | 0.507x | 0.499x | 0.98 |
| EPROMMINT | 0.383x | 0.380x | 0.99 | -0.1% | 0.253x | 0.259x | 1.02 |
| BE-6502-SER | 1.110x | 1.101x | 0.99 | 0 | 1.004x | 0.996x | 0.99 |
| BE-6502-SD | 1.109x | 1.095x | 0.99 | 0 | 1.050x | 1.037x | 0.99 |
| BE-6502-LCD | 1.951x | 1.862x | 0.95 | 0 | 1.704x | 1.701x | 1.00 |
| MCS-4 | 0.750x | 0.726x | 0.97 | 0 | 0.674x | 0.664x | 0.98 |
| i8008 | 1.028x | 1.012x | 0.98 | 0 | 0.898x | 0.911x | 1.01 |
| COSMAC ELF | 1.177x | 1.133x | 0.96 | 0 | 0.979x | 1.050x | 1.07 |
| Altair 8800 | 0.251x | 0.249x | 0.99 | 0 | 0.199x | 0.201x | 1.01 |
| EGL80 | 0.192x | 0.187x | 0.98 | 0 | 0.158x | 0.156x | 0.99 |
| SLICE-16 | 0.171x | 0.175x | 1.02 | 0 | 0.138x | 0.138x | 1.00 |
| Sprite-80 | 0.391x | 0.391x | 1.00 | 0 | 0.335x | 0.336x | 1.00 |
| Z80 stopwatch | 0.449x | 0.451x | 1.00 | 0 | 0.385x | 0.378x | 0.98 |

* **With `dls run`** 0.26.0 averages 1.3% slower, carrying out the same instructions: no more than the layout of a program in memory can do by luck. The editor averages 0.3% faster.
* **The Sprite-80** ran 0.25.0's copy of its circuit with both, as 0.25.0 cannot read the key its reset has now.
* **Compiled** programs were not measured again: for every machine here, and the Altair with floppy disks, `dls compile` writes the same code as 0.25.0.

### 0.25.0

As fast as 0.24.0, with `dls run` and in the editor. This version adds parts and two computers, and leaves the simulator's core as it was. Both versions built guided by a profile, run alternately on the same circuits, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.24.0 | 0.25.0 | Ratio | Instructions | Editor, 0.24.0 | Editor, 0.25.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.77x | 5.79x | 1.00 | 0 | 4.94x | 4.96x | 1.00 |
| micro6502 | 1.135x | 1.140x | 1.00 | 0 | 0.999x | 1.019x | 1.02 |
| TTL-8 | 0.654x | 0.681x | 1.04 | 0 | 0.499x | 0.504x | 1.01 |
| EPROMMINT | 0.382x | 0.383x | 1.00 | +0.1% | 0.271x | 0.255x | 0.94 |
| BE-6502-SER | 1.098x | 1.101x | 1.00 | 0 | 1.017x | 0.998x | 0.98 |
| BE-6502-SD | 1.091x | 1.100x | 1.01 | 0 | 1.042x | 1.052x | 1.01 |
| BE-6502-LCD | 1.954x | 1.906x | 0.97 | 0 | 1.747x | 1.744x | 1.00 |
| MCS-4 | 0.743x | 0.738x | 0.99 | 0 | 0.679x | 0.690x | 1.02 |
| i8008 | 1.022x | 1.007x | 0.98 | 0 | 0.924x | 0.921x | 1.00 |
| COSMAC ELF | 1.145x | 1.154x | 1.01 | 0 | 1.015x | 0.987x | 0.97 |
| Altair 8800 | 0.249x | 0.249x | 1.00 | 0 | 0.201x | 0.202x | 1.00 |
| EGL80 | 0.192x | 0.189x | 0.98 | 0 | 0.157x | 0.157x | 1.00 |
| SLICE-16 | 0.176x | 0.175x | 0.99 | 0 | 0.138x | 0.138x | 1.00 |

* **The differences in speed are noise**: on average there is none with `dls run`, with the same instructions, and 0.3% in the editor. The largest, EPROMMINT's in the editor, is no more than its runs differ among themselves: 0.247x to 0.283x with 0.24.0, and 0.243x to 0.273x with 0.25.0.
* **The Sprite-80** is new. It runs at 0.390x with `dls run`, 0.333x in the editor and 4.43x compiled. The 100 ms of `dls run` are its start and the title of its game.
* **The Z80 stopwatch** is new too: 0.448x with `dls run`, 0.382x in the editor and 2.01x compiled, waiting for its START button.
* **Compiled** programs of the other machines were not measured again: for every one of them, `dls compile` writes the same code as 0.24.0.

### 0.24.0

As fast as 0.23.0, with `dls run` and in the editor. This version adds the Am2900 chips and a computer made of them, and leaves the simulator's core as it was. Both versions built guided by a profile, run alternately on the same circuits, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.23.0 | 0.24.0 | Ratio | Instructions | Editor, 0.23.0 | Editor, 0.24.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.80x | 5.91x | 1.02 | 0 | 5.01x | 5.02x | 1.00 |
| micro6502 | 1.145x | 1.131x | 0.99 | 0 | 1.047x | 1.023x | 0.98 |
| TTL-8 | 0.663x | 0.671x | 1.01 | 0 | 0.497x | 0.502x | 1.01 |
| EPROMMINT | 0.379x | 0.382x | 1.01 | 0 | 0.261x | 0.260x | 0.99 |
| BE-6502-SER | 1.104x | 1.105x | 1.00 | 0 | 1.027x | 1.004x | 0.98 |
| BE-6502-SD | 1.095x | 1.105x | 1.01 | 0 | 1.060x | 1.040x | 0.98 |
| BE-6502-LCD | 1.941x | 1.926x | 0.99 | +0.1% | 1.747x | 1.729x | 0.99 |
| MCS-4 | 0.735x | 0.742x | 1.01 | 0 | 0.692x | 0.689x | 1.00 |
| i8008 | 1.037x | 1.027x | 0.99 | 0 | 0.932x | 0.932x | 1.00 |
| COSMAC ELF | 1.153x | 1.148x | 1.00 | 0 | 1.041x | 1.013x | 0.97 |
| Altair 8800 | 0.245x | 0.247x | 1.01 | 0 | 0.203x | 0.200x | 0.98 |
| EGL80 | 0.193x | 0.189x | 0.98 | 0 | 0.158x | 0.156x | 0.99 |

* **The differences in speed are noise**: with `dls run` they average 0.1%, with the same instructions. In the editor 0.24.0 averages 1% slower, no more than the layout of a program can do by luck.
* **SLICE-16** is new. It runs at 0.174x with `dls run`, 0.140x in the editor and 1.66x compiled. It is the slowest machine of all: for the same stretch of time the simulator carries out as many instructions as for the EGL80, 7.0 thousand million for 100 ms.
* **Compiled** programs of the other machines were not measured again: for every one of them, `dls compile` writes the same code as 0.23.0.

### 0.23.0

As fast as 0.22.0, with `dls run` and in the editor. This version imports circuits and adds parts, and leaves the simulator's core as it was. Both versions built guided by a profile, on the same day, run alternately on the circuits of 0.22.0, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.22.0 | 0.23.0 | Ratio | Instructions | Editor, 0.22.0 | Editor, 0.23.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.31x | 5.42x | 1.02 | 0 | 4.58x | 4.57x | 1.00 |
| micro6502 | 1.072x | 1.064x | 0.99 | 0 | 0.955x | 0.952x | 1.00 |
| TTL-8 | 0.619x | 0.633x | 1.02 | 0 | 0.451x | 0.457x | 1.01 |
| EPROMMINT | 0.351x | 0.346x | 0.98 | 0 | 0.258x | 0.261x | 1.01 |
| BE-6502-SER | 1.039x | 1.028x | 0.99 | 0 | 1.004x | 1.012x | 1.01 |
| BE-6502-SD | 1.035x | 1.036x | 1.00 | 0 | 1.033x | 1.062x | 1.03 |
| BE-6502-LCD | 1.804x | 1.832x | 1.02 | -0.1% | 1.746x | 1.736x | 0.99 |
| MCS-4 | 0.686x | 0.692x | 1.01 | 0 | 0.675x | 0.689x | 1.02 |
| i8008 | 0.968x | 0.975x | 1.01 | 0 | 0.919x | 0.916x | 1.00 |
| COSMAC ELF | 1.057x | 1.064x | 1.01 | -1.2% | 1.014x | 1.047x | 1.03 |
| Altair 8800 | 0.233x | 0.237x | 1.02 | -0.2% | 0.201x | 0.204x | 1.01 |
| EGL80 | 0.180x | 0.180x | 1.00 | 0 | 0.156x | 0.156x | 1.00 |

* **The differences in speed are noise.** An earlier round the same day gave other ones, from 0.98 to 1.04, with the same instructions.
* **Compiled** programs were not measured again: for every example machine, `dls compile` writes the same code as 0.22.0, but for two comments and the circuit's fingerprint in the two Altairs'.

### 0.22.0

About half a percent slower on average with `dls run`, and the same in the editor to within the noise. Flip-flops, registers, counters, RAM and clocked chips now check whether a clock came from, or went to, an unknown level ([#13](https://github.com/ellisgl/digilogisim/issues/13)). Both versions built guided by a profile, on the same day, run alternately on the circuits of 0.21.3, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.21.3 | 0.22.0 | Ratio | Instructions | Editor, 0.21.3 | Editor, 0.22.0 | Ratio |
|---|---|---|---|---|---|---|---|
| SAP-1 | 5.84x | 5.82x | 1.00 | +0.7% | 4.93x | 4.92x | 1.00 |
| micro6502 | 1.157x | 1.132x | 0.98 | 0 | 1.006x | 1.021x | 1.01 |
| TTL-8 | 0.666x | 0.654x | 0.98 | +1.4% | 0.500x | 0.498x | 0.99 |
| EPROMMINT | 0.388x | 0.382x | 0.98 | +0.7% | 0.272x | 0.255x | 0.94 |
| BE-6502-SER | 1.065x | 1.089x | 1.02 | 0 | 0.978x | 1.006x | 1.03 |
| BE-6502-SD | 1.081x | 1.092x | 1.01 | 0 | 1.024x | 1.040x | 1.01 |
| BE-6502-LCD | 1.916x | 1.920x | 1.00 | 0 | 1.706x | 1.742x | 1.02 |
| MCS-4 | 0.757x | 0.745x | 0.98 | +1.4% | 0.686x | 0.672x | 0.98 |
| i8008 | 1.042x | 1.030x | 0.99 | +1.4% | 0.938x | 0.904x | 0.96 |
| COSMAC ELF | 1.111x | 1.124x | 1.01 | 0 | 1.018x | 1.041x | 1.02 |
| Altair 8800 | 0.253x | 0.250x | 0.99 | +1.3% | 0.200x | 0.200x | 1.00 |
| EGL80 | 0.193x | 0.189x | 0.98 | +1.0% | 0.154x | 0.156x | 1.01 |

* **The cost is in the instructions**: 0.7% to 1.4% more on the machines with many clocked parts or 7400-series chips, and none on the others. Speeds differ by more than that in both directions, which is noise; the editor's EPROMMINT, at 0.94, is the furthest out, and was not looked into.
* **The Altair with floppy disks** is new. It runs at 0.235x with `dls run` and 0.186x in the editor.
* **Compiled**, against programs from 0.21.3 of the same circuits: TTL-8 9.04x (8.93x), the BE-6502-SER 8.01x (8.21x), the BE-6502-SD 7.89x (8.19x) and the Altair 4.95x (4.81x). The rule for unknown clocks does not apply there, as compiled programs only know 0 and 1.

### 0.21.0

No change in speed was meant, and there is none: the simulator's core and the code of compiled programs are as they were. Both versions built guided by a profile, on the same day, run alternately on the circuits of 0.20.0, five runs each, the highest and lowest dropped and the middle three averaged. The editor is `digilogisim --measure 500ms`.

| Machine | 0.20.0 | 0.21.0 | Ratio | Editor, 0.20.0 | Editor, 0.21.0 | Ratio |
|---|---|---|---|---|---|---|
| SAP-1 | 5.41x | 5.52x | 1.02 | 4.98x | 5.00x | 1.00 |
| micro6502 | 1.069x | 1.071x | 1.00 | 1.013x | 1.009x | 1.00 |
| TTL-8 | 0.637x | 0.627x | 0.98 | 0.503x | 0.499x | 0.99 |
| EPROMMINT | 0.355x | 0.364x | 1.03 | 0.259x | 0.268x | 1.03 |
| BE-6502-SER | 1.065x | 1.061x | 1.00 | 0.991x | 0.989x | 1.00 |
| BE-6502-LCD | 1.860x | 1.833x | 0.99 | 1.709x | 1.718x | 1.01 |
| MCS-4 | 0.711x | 0.715x | 1.01 | 0.691x | 0.683x | 0.99 |
| i8008 | 0.961x | 0.990x | 1.03 | 0.925x | 0.939x | 1.02 |
| COSMAC ELF | 1.082x | 1.065x | 0.98 | 1.049x | 1.033x | 0.98 |
| Altair 8800 | 0.245x | 0.243x | 0.99 | 0.205x | 0.200x | 0.98 |
| EGL80 | 0.183x | 0.178x | 0.97 | 0.156x | 0.157x | 1.01 |

* The differences are noise: on the five machines counted (micro6502, the BE-6502-SER, the BE-6502-LCD, the Altair and the EGL80), the two versions run the same number of instructions to within 0.1%.
* **Three examples changed**, and the tables above have them as they are now. The COSMAC ELF and the EGL80 have a cassette deck, which costs nothing measurable while it is stopped. BE-6502-SER's serial port now finds the baud rate out, and its circuit takes 1.5% more instructions; it ran 2–7% slower than the old one in the simulator, over three rounds of five runs.
* **Compiled**, against programs from 0.20.0 of the circuits as they were: BE-6502-SER 7.05x (7.18x), the COSMAC ELF 10.0x (10.3x) and the EGL80 2.34x (2.34x), with runs of one program up to 20% apart.

### 0.20.0

The interactive simulator runs the example machines 1.23 times as fast on average, and the editor 1.46 times. The compiled engine runs as before. Measured against a build of 0.19.0 on the same day, both with Rust 1.101, the builds run alternately, 100 ms simulated (the SAP-1 400 ms), five runs each, the highest and lowest dropped and the middle three averaged. "Plain" is `cargo build --release`, for what the code brings; the release itself is guided by a profile.

| Machine | 0.19.0, plain | 0.20.0, plain | 0.20.0, as released | Speed |
|---|---|---|---|---|
| EGL80 | 0.137x | 0.171x (1.25) | 0.197x | **1.44** |
| micro6502 | 0.802x | 1.053x (1.31) | 1.146x | **1.43** |
| BE-6502-LCD | 1.462x | 1.692x (1.16) | 1.923x | **1.32** |
| BE-6502-SER | 0.866x | 0.936x (1.08) | 1.126x | **1.30** |
| Altair 8800 | 0.197x | 0.227x (1.15) | 0.254x | **1.29** |
| SAP-1 | 4.95x | 5.30x (1.07) | 5.78x | **1.17** |
| i8008 | 0.884x | 0.936x (1.06) | 1.030x | **1.17** |
| EPROMMINT | 0.339x | 0.346x (1.02) | 0.386x | **1.14** |
| COSMAC ELF | 0.973x | 0.949x (0.98) | 1.105x | **1.14** |
| TTL-8 | 0.628x | 0.632x (1.01) | 0.687x | **1.09** |
| MCS-4 | 0.704x | 0.682x (0.97) | 0.762x | **1.08** |

* **Parts that have nothing to do are left alone** ([#73](https://github.com/ellisgl/digilogisim/pull/73)): 1.08 on average, 1.26 on micro6502, 1.24 on the EGL80 and 1.15 on the Altair. A third to two thirds of all evaluations changed nothing. An AND gate with a 0 on one input is now evaluated again only when that input changes, and likewise multiplexers, tri-state buffers and ROMs; a flip-flop that already holds what is on its input ignores its clock, as do registers and counters that are not enabled and RAMs that are not written. The EGL80 evaluates 43% fewer parts. MCS-4 and the COSMAC ELF have next to nothing to leave out, and pay for the checks.
* **Memory chips are left alone while they stay off** ([#68](https://github.com/ellisgl/digilogisim/pull/68)): about 5% fewer cycles on the two BE-6502 machines and 2% on EPROMMINT.
* **Releases are built guided by a profile** ([#70](https://github.com/ellisgl/digilogisim/pull/70), [#74](https://github.com/ellisgl/digilogisim/pull/74)): the programs are built once to record what they do, run the example machines, and are built again. That is worth 1.12 on average over the plain build here. These are the machines it was trained on. With only five of them in the training, the six others gained about 1.09, against 1.14 with all eleven.

The editor, running the circuit for half a second and drawing frames in between, without a window (`digilogisim --measure 500ms`):

| Machine | 0.19.0, plain | 0.20.0, plain | 0.20.0, as released | Speed |
|---|---|---|---|---|
| TTL-8 | 0.259x | 0.450x (1.74) | 0.510x | **1.97** |
| BE-6502-LCD | 0.959x | 1.459x (1.52) | 1.707x | **1.78** |
| EPROMMINT | 0.151x | 0.235x (1.56) | 0.263x | **1.74** |
| BE-6502-SER | 0.601x | 0.795x (1.32) | 0.969x | **1.61** |
| micro6502 | 0.664x | 0.901x (1.36) | 1.015x | **1.53** |
| EGL80 | 0.105x | 0.133x (1.27) | 0.157x | **1.50** |
| Altair 8800 | 0.151x | 0.177x (1.17) | 0.207x | **1.37** |
| SAP-1 | 3.90x | 4.41x (1.13) | 5.00x | **1.28** |
| i8008 | 0.755x | 0.825x (1.09) | 0.940x | **1.25** |
| COSMAC ELF | 0.834x | 0.787x (0.94) | 0.990x | **1.19** |
| MCS-4 | 0.615x | 0.595x (0.97) | 0.694x | **1.13** |

* **The editor no longer brings every net up to date after each time step** ([#69](https://github.com/ellisgl/digilogisim/pull/69)), but once a frame, as `dls run` does once a run: 1.17 on average, and 1.64 on TTL-8.
* **A frame takes about 12% less time to draw**, from the profile.
* **Frames are fitted to the screen** ([#72](https://github.com/ellisgl/digilogisim/pull/72)), which this table does not show, as it has no screen. In a window on the computer above (60 Hz, KDE on Wayland), BE-6502-SER went from about 51 frames a second, with 13 in 100 late, to about 60 with 1 in 100 late. Waiting for the screen, a window runs slower than the table.
* The COSMAC ELF's figures here were measured with the system's allocator told to keep freed memory. Otherwise `--measure` in 0.20.0 gives the memory of its video picture back and asks for it again in each frame, which a comparison with 0.19.0 would show as slower drawing.

### 0.19.0

The interactive simulator runs machines built from 7400-series chips about twice as fast. The compiled engine runs as before. Measured against a build of 0.18.0 on the same day, the two run alternately, 100 ms simulated (the SAP-1 400 ms), five runs each, the highest and lowest dropped and the middle three averaged:

| Machine | 0.18.0 | 0.19.0 | Speed |
|---|---|---|---|
| TTL-8 | 0.276x | 0.618x | **2.24x as fast** |
| EPROMMINT | 0.165x | 0.341x | **2.06x** |
| BE-6502-LCD | 1.389x | 1.477x | 1.06x |
| BE-6502-SER | 0.842x | 0.861x | 1.02x |
| micro6502 | 0.801x | 0.804x | 1.00x |
| COSMAC ELF | 0.974x | 0.955x | 0.98x |
| i8008 | 0.881x | 0.861x | 0.98x |
| EGL80 | 0.140x | 0.136x | 0.97x |
| SAP-1 | 4.889x | 4.743x | 0.97x |
| Altair 8800 | 0.200x | 0.193x | 0.97x |
| MCS-4 | 0.722x | 0.689x | 0.96x |

* **The common 7400-series chips take their pins as the bits of words** ([#58](https://github.com/ellisgl/digilogisim/pull/58)): TTL-8 2.2x, EPROMMINT 1.8x. Most of what a pin cost was in the simulator: an event, a net and a driver each. Now the wires that the same chips drive are one net, the outputs that change together are one event, and a chip is evaluated only for inputs that matter to it at the time.
* **Nets put together from scattered pins are kept up to date a source at a time** ([#59](https://github.com/ellisgl/digilogisim/pull/59)): EPROMMINT 1.1x. Its memory addresses are made of about 14 pieces, and were worked out from all of them whenever one changed.
* **The nine others have no such chips**, and run within 1% of the same number of instructions but for the two BE-6502 machines, which run 2–3% fewer. Most of their differences are where code and data land in memory ([Measuring](#measuring)): over eight random layouts they averaged within 1% of 0.18.0, with MCS-4 and the i8008 1.5–2% slower.

### 0.18.0

Compiled programs run 4.6 to 12.7 times as fast, 6.8 times on average. The interactive simulator runs as before. Measured against 0.17.0's programs on the same day, the two run alternately, 1 s simulated, five runs each, the highest and lowest dropped and the middle three averaged:

| Machine | 0.17.0 | 0.18.0 | Speed |
|---|---|---|---|
| SAP-1 | 14.9x | 190x | **12.7x as fast** |
| Altair 8800 | 0.40x | 4.62x | **11.6x** |
| MCS-4 | 1.36x | 13.5x | **9.9x** |
| i8008 | 2.25x | 21.6x | **9.6x** |
| EGL80 | 0.36x | 2.38x | **6.6x** |
| BE-6502-LCD | 2.28x | 13.1x | **5.7x** |
| EPROMMINT | 1.17x | 5.96x | **5.1x** |
| TTL-8 | 1.75x | 8.45x | **4.8x** |
| COSMAC ELF | 2.19x | 10.5x | **4.8x** |
| micro6502 | 2.84x | 13.4x | **4.7x** |
| BE-6502-SER | 1.48x | 6.81x | **4.6x** |

What each step brought over the one before, as the average of the eleven machines unless it names some:

* **The generated code has its own loop and state: 3.1x**, from 1.9x on EPROMMINT to 5.9x on the i8008. Before, a loop in the kernel kept lists of what was waiting, looked up which part came next and called its code, for one part or one drive at a time. Now the program's state is one struct, and what waits is bits of a few words that stay in registers.
* **A part's code is compiled for its own pins: 1.16x**, with the COSMAC ELF 1.9x and MCS-4 1.5x. The processors and I/O chips looked up each pin as they ran.
* **The bus memories work on plain words:** BE-6502-LCD and BE-6502-SER 1.8x, EPROMMINT 1.6x. They made a four-state value of each word they read or wrote.
* **The lamps and the keypad have two-state code:** the Altair 1.7x, the EGL80 1.2x. They ran their simulation code.
* **The usual steps are written out: 1.23x**, with micro6502 and the SAP-1 1.7x. The parts computed together in a step are mostly the same few sets over and over. `dls compile` runs the circuit for a moment, counts them, and writes the most frequent ones as straight code.
* **The 7400-series chips work on whole words:** TTL-8 and EPROMMINT 1.8x. They read and drove their pins one at a time, and computed all four gates of a 7400 when one had to be.
* **Clock falls that nothing can see are passed over:** the Altair, MCS-4, the i8008 and the EGL80 1.06x to 1.17x.
* **Parts are left alone at the clock edges they ignore:** the i8008 1.11x, MCS-4 1.05x.
* **The code of a large circuit is divided into functions:** 2.4x for one of 962 parts and 6.4x for one of 3,842, whose program also builds in 21 s instead of 27 s. No example is large enough to need it. In one long loop, there were too many words of waiting parts to keep in registers.
* **What usually follows a usual step is written behind it: 1.06x**, with the SAP-1 1.3x and the i8008 1.2x.

An example's own code takes the compiler 1.2 to 2.0 s, where it took 3.1 to 4.6 s. `dls compile` itself takes about half a second longer, for the moment it runs the circuit.

Larger circuits gain more, as the old loop searched longer lists for them. These are free-running 16-bit counters of gates and flip-flops, on a 1 MHz clock:

| Parts | Speed, 0.17.0 | 0.18.0 | Building, 0.17.0 | 0.18.0 |
|---|---|---|---|---|
| 242 | 0.18x | 5.9x | 3.7 s | 2.7 s |
| 962 | 0.04x | 1.1x | 7.2 s | 4.8 s |
| 3,842 | 0.01x | 0.18x | 48 s | 21 s |

All of their counters step together, which suits written-out steps best. With the counters out of step, the 962 parts run at 0.41x.

### 0.17.0

No change meant for speed. Two machines are new, the Altair 8800 and the EGL80, and the compiled engine starts a circuit differently: its gates settle before any clocked part looks at its clock ([#52](https://github.com/ellisgl/digilogisim/pull/52)). That happens once, at time 0. Run alternately with 0.16.0, the nine machines both have were within 2.5%, interactive and compiled.

### 0.16.0

Two changes to the interactive simulator; the compiled engine runs as before. Measured against a build of 0.15.0 on the same day, the two run alternately, 100 ms simulated: three rounds of five runs each, the highest and lowest of each round dropped and the rest averaged:

| Machine | Instructions | Cycles | Speed |
|---|---|---|---|
| i8008 | −17.3% | −20.6% | **+25.6%** |
| MCS-4 | −15.6% | −19.7% | **+23.5%** |
| SAP-1 | −15.7% | −15.7% | **+19.7%** |
| micro6502 | −11.7% | −12.9% | **+14.5%** |
| TTL-8 | −12.1% | −12.5% | **+14.4%** |
| BE-6502-LCD | −7.8% | −9.8% | **+11.3%** |
| BE-6502-SER | −6.8% | −8.6% | **+9.6%** |
| EPROMMINT | −7.1% | −7.5% | **+8.1%** |
| COSMAC ELF | −5.0% | −7.4% | **+7.9%** |

* **The event loop no longer stalls on values it has just written** ([#43](https://github.com/ellisgl/digilogisim/pull/43)). A value was written 8 bytes at a time and then copied 16 bytes at a time, which the processor has to wait for: about 14 million times in MCS-4's 100 ms. A net with one driver is now updated where it is, the event queue's lists stay in place, and its times are a plain sorted list. This is most of the gain on every machine.
* **Parts are not woken for clock edges that do nothing to them** ([#45](https://github.com/ellisgl/digilogisim/pull/45)). A register was queued for each fall of its clock, and its inputs looked at, only to be passed over. Nets now keep such readers apart. TTL-8 gains 6% from it and the SAP-1 4%; EPROMMINT loses about 2%, although it runs fewer instructions.

### 0.15.0

No new work in the simulator, only better machine code for it ([#34](https://github.com/ellisgl/digilogisim/issues/34), [#40](https://github.com/ellisgl/digilogisim/pull/40)). Measured against a build of 0.14.0 on the same day, the two run alternately, 100 ms simulated: three rounds of five runs each, the highest and lowest of each round dropped and the rest averaged:

| Machine | Instructions | Cycles | Speed |
|---|---|---|---|
| i8008 | −3.8% | −4.3% | **+4.7%** |
| micro6502 | −2.8% | −3.6% | **+3.9%** |
| MCS-4 | −4.1% | −4.3% | **+3.6%** |
| BE-6502-LCD | −2.3% | −3.9% | **+3.6%** |
| SAP-1 | −3.1% | −3.0% | +2.8% |
| BE-6502-SER | −1.9% | −1.4% | +2.5% |
| EPROMMINT | −1.8% | −1.5% | +1.9% |
| TTL-8 | −1.5% | −1.3% | +1.6% |
| COSMAC ELF | −2.3% | −1.3% | +1.3% |

* **Two small functions are inlined into the event loop again.** The compiler had stopped inlining them when 0.14.0 made the loop bigger, which was most of the instructions MCS-4 and the i8008 had gained.
* **`dls-core` and `dls-parts` are built as one codegen unit each** in release builds. Divided into several, how fast the loop ran depended on how the compiler happened to divide them.
* MCS-4 and the i8008 take within about 1% of the cycles they took in 0.13.0, and run fewer instructions. The gains of 0.14.0 are kept.

### 0.14.0

Three changes to the interactive simulator; the compiled engine runs as before. Measured against a build of 0.13.0 on the same day, the two run alternately, five runs each, 100 ms simulated, the highest and lowest dropped and the middle three averaged:

| Machine | Instructions | Cycles | Speed |
|---|---|---|---|
| EPROMMINT | −9.9% | −7.4% | **+8.2%** |
| micro6502 | −4.6% | −4.8% | **+5.5%** |
| SAP-1 | −6.0% | −6.1% | **+5.4%** |
| BE-6502-LCD | −2.9% | +0.8% | +0.7% |
| TTL-8 | −2.8% | +0.5% | −0.7% |
| COSMAC ELF | +0.9% | +0.8% | −0.7% |
| BE-6502-SER | −0.3% | +2.0% | −1.2% |
| i8008 | +1.4% | +4.1% | −1.7% |
| MCS-4 | +2.7% | +6.0% | **−4.7%** |

* **Derived nets are recomputed only when their bits change** ([#31](https://github.com/ellisgl/digilogisim/pull/31)). About half of all recomputes found nothing changed. Most of the instructions saved, on every machine with derived nets, come from this. BE-6502-SER pays in branch misses: its derived nets are mostly single chip pins, and whether a pin's bit changed is hard for the processor to guess.
* **Nets with nine or more strong drivers keep a tally of them** ([#32](https://github.com/ellisgl/digilogisim/pull/32)), so resolving one reads three words instead of every driver. Only EPROMMINT's buses are that busy, with 75 drivers on its data bus, where it saves about 4% of instructions.
* **AND, OR and XOR on values of up to 64 bits are inlined** ([#30](https://github.com/ellisgl/digilogisim/pull/30)). micro6502, half of whose part calls are AND gates, runs about 4% fewer cycles.
* **MCS-4 and the i8008 got slower** ([#34](https://github.com/ellisgl/digilogisim/issues/34)), though neither does the new work much: switching tallies off, or giving every derived net all bits, leaves their instructions as they are. The cost is in how the extra code changes the simulator's hot loop and `resolve` as the compiler builds them. Neither machine was among those measured for #30–#32. Won back in [0.15.0](#0150).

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

A profile of TTL-8 in the interactive simulator (`perf`, 1 s simulated), after 0.18.0, with the common 7400-series chips taking their pins as words:

| Where | Share |
|---|---|
| The main loop (`Simulator::run_to`) | 23% |
| Choosing which chips to evaluate, and scheduling what they drive (`evaluate_words`) | 17% |
| Changes of chips' outputs (`apply_word`) | 11% |
| Changes of chips' inputs (`change_inputs`) | 11% |
| Waking, calling and scheduling the other parts | 13% |
| The chips themselves (`DipChip::evaluate_word`) | 7% |
| Derived nets (`Simulator::derive`) | 5% |
| Resolving nets (`Simulator::resolve`) | 4% |

Before, with a pin at a time, the chips took 22%, and even free ones would have made TTL-8 at most about 1.3x faster ([#11](https://github.com/ellisgl/digilogisim/issues/11)). Taking words made it 2.2x as fast, as most of what a pin costs is not in the chip but in the simulator: its event, its net and its driver.

## Tried and dropped

Ideas that were measured and left out, so that they are not tried again without something new. Speeds are measured beside the build without the change.

In compiled programs, all with 0.18.0's engine and as the average of the eleven machines unless they name some:

* **Settling the gates in one pass**, without their delays. It was the option `--at-once` in 0.17.0, where it made TTL-8 1.04x and EPROMMINT 1.10x as fast. With the new engine ten machines run at 0.95x to 1.00x and the EGL80 at 0.88x, so the option is gone.
* **Other build settings.** Fat link-time optimization 1.00x, `panic = "abort"` 1.01x, code for this computer's own processor (`target-cpu=native`) 1.01x.
* **More of the usual steps written out**, 64 or 128 instead of 32: 1.01x and 0.99x, for programs that take longer to build. Writing out more than four of the steps that follow one gained nothing either.

In the interactive simulator:

* **Folding the constant pins of chips** ([#226](https://github.com/ellisgl/digilogisim/issues/226)): code for a 7400-series chip with the pins that are tied high or low already worked out. Measured before trying it: the chips' own code takes 4.1% of TTL-8's run and 4.3% of EPROMMINT's, the two machines with the most of them. Pins that never change wake nothing, so there are no evaluations to save either, which leaves about 2% to gain at most. Compiled programs do have them worked out.
* **The compiled engine without generated code** (`kernel::Interpreted`), as a quick two-state mode for the editor that needs no build. It runs at 0.52x of the interactive simulator's speed on average, from 0.38x on BE-6502-LCD to 1.7x on EPROMMINT. A compiled program's speed comes from its generated code.
* **Two-state code for DIP chips when nothing is unknown** ([#11](https://github.com/ellisgl/digilogisim/issues/11)). A prototype for TTL-8's combinational chips gave TTL-8 +2.7% and EPROMMINT nothing. The registers and counters would need two state layouts kept in step, for at most about 1% more. Closed as not worth it. That code still read and drove a pin at a time; with the simulator working on whole words as well, two-state code pays ([Where the time goes](#where-the-time-goes)).
* **Telling a DIP chip which pins woke it** ([#22](https://github.com/ellisgl/digilogisim/issues/22)): a bitmask of woken pins. It was dropped in favour of a stamp of when each net last changed.
* **Net change stamps kept on the simulator** (#22), reached through a field of the part's context. Machines without DIP chips ran 1.6–3% slower. Keeping the stamps in the scheduler, which the context reaches already, costs them no cycles (1.3% more instructions).
* **Handing parts the stamp as an argument** rather than in their context (#22). No gain; reverted.
* **Calling simple parts directly instead of through `dyn Component`**, as [gsim](https://github.com/artentus/gsim) keeps its simple components in an enum. Measured before trying it: the indirect call is about 0.8% of micro6502's run, which calls gates more than any other example. On TTL-8 and EPROMMINT almost every call goes to a DIP chip, ROM, RAM or the clock. Not worth moving the gates into `dls-core`.
* **Clearing only the bits that were set**, as perfect6502 does. Nothing to gain: queued parts and changed nets are marked with stamps and never cleared, the block clears each dirty bit as it takes the item, and work lists clear in constant time.
* **Recomputing derived nets of one bit regardless** of whether their bit changed ([#31](https://github.com/ellisgl/digilogisim/pull/31)). That test is a coin flip the processor guesses wrong about half the time, which costs BE-6502-SER about 2% in cycles. But skipping it gave up the gain on every machine: nearly all the savings come from one-bit fields. Joining the test to the next ones with `&` instead of `&&` left the branch misses as they were (0.56M against 0.34M on main) and added instructions. Queueing a derived net without a branch at all, by always writing it and advancing the list by 0 or 1, would need `unsafe` code and was not tried.
* **A tally of drivers on nets with four or more** strong drivers ([#32](https://github.com/ellisgl/digilogisim/pull/32)). SAP-1 and micro6502 ran about 3% slower: their buses have a few tri-state drivers of all eight bits, and updating eight bits of tally costs more than visiting six drivers. Nets need at least nine.
* **Other ways to win back MCS-4 and i8008 after 0.14.0** ([#34](https://github.com/ellisgl/digilogisim/issues/34)). The slowdown was the compiler no longer inlining two small functions into the event loop as it grew, and where it placed the code. None of these changed cycles by more than the noise:
  * making a driver's record 80 bytes again instead of 88, with a flag in place of its tally's number;
  * keeping each derived net and its bits in one table entry, which added instructions (0.6%);
  * moving the tally's part of `resolve`, or the walk over derived nets, into functions of their own.
* **Link-time optimization** (#34), thin or fat, over the whole program with one codegen unit. No faster on MCS-4 and i8008, beyond the noise, than one codegen unit for `dls-core` and `dls-parts` alone, and a clean build of `dls` takes about three minutes.
* **Events without the value they carry.** A driver already holds the value it is heading for, so an event need only name the driver, which makes it a third the size. Tried twice, before and after the event queue stopped moving its lists about: it saves stalls but no cycles on any example machine, and parts with transport delays would need a value of their own for each event.
* **Asking, for each part a clock wakes, whether the edge does anything to it.** Letting the MCS-4 chips skip two of their four clock edges this way saved a quarter of MCS-4's evaluations and still cost 3% more instructions: looking at which inputs changed is as much work as evaluating a small part. Nets now keep the parts that ignore an edge in a list of their own, and do not wake them.
* **Stopping a plain register chip (74377, 74374 and the like) early when only its clock changed since the last clock.** Nothing for TTL-8, although nine in ten of its 74377 evaluations change no output. The chip has read its inputs by then, which is most of the work.
* **Choosing where on the stack a run starts** (after 0.18.0). `dls run` keeps the simulator on the stack, and with some of its fields and the running functions' variables a multiple of 4096 bytes apart, the processor takes loads to depend on stores they have nothing to do with. Swept over 4096 bytes, about a quarter of the distances were slower, by up to 3.5% on MCS-4. Moving down the stack to a good place before each run made that zone go away, but builds of all kinds were no faster for it on average (1.00x over eight random layouts of seven machines).
* **Aligning blocks of code** to 32 bytes (`-align-all-nofallthru-blocks=5`): 1.00x over the same layouts, no steadier, and `dls` 2.4 MB larger.
* **Optimizing seldom-run functions for size** with `#[optimize(size)]`, stable since Rust 1.101 (after 0.19.0): the four marked `#[cold]`, and setting up a circuit, laying out its nets and looking for loops. It takes 0.4% more cycles on average over the eleven machines and eight random layouts of each build, which is within the noise. Setting up a circuit shrinks from 107 KB to 82 KB, but nothing runs it once the circuit is going, and the event loop comes out the same size. `#[optimize(speed)]` changes nothing in a release build, which optimizes for speed already.

## Measuring

Measure on a quiet computer, plugged in, with nothing else heavy running (a build in the background slows a run several times over), from a release build. A build from `scripts/build-pgo.sh`, as the released binaries are from 0.20.0, is faster than one from `cargo build --release`: compare two of the same kind, and say which they are. Run the build being measured alternately with the one it is compared with, the release before for a release's figures, five runs each; drop each figure's highest and lowest run and average the other three. Measure every example machine, not a few: a change can cost machines it was not aimed at. When adding results, say which version or commit they come from.

**Slow days.** The processor does not run at the same clock every day: at 3.6 GHz for the releases from 0.26.2 to 0.30.1, but at 3.4 GHz for 0.31.0, though the computer was quiet and not hot. Why is not known. `perf stat -e cycles:u,task-clock` shows it, as cycles over time. Two versions run alternately still compare on such a day, but not with the figures of another day. If the release before falls short of its own row in the [history](#history), raise each new figure by as much as it fell short on that machine, and say so there.

**Interactive simulator.** `dls run` prints the speed of the run itself, not counting loading:

```sh
cargo build --release -p dls-cli
target/release/dls run --until 100ms --watch clock_out examples/ttl8/ttl8.ron
```

`--watch` names any one net, so that the run does not end by printing every net.

**Machines that wait.** The Altairs, the COSMAC ELF and SLICE-16 do nothing until someone works their front panel, and measured as they come they show little more than the speed of their clock. Measure a copy in which something else holds the switch: the Altairs' `run_key` is an input that starts at 1, SLICE-16's a 4 kHz clock, and the ELF's `run_switch` is `Clock(period: "100s", duty: 0.99, phase: "20us")`, which leaves the processor in reset for 20 µs and then puts RUN up. If in doubt whether a machine is running, `dls run --vcd` writes a file that shows which of its nets move.

**Compiled program.** Write the program's crate, then run it for a stretch of simulated time:

```sh
target/release/dls compile examples/ttl8/ttl8.ron --out ttl8
cd ttl8
cargo run --release -- 1s                # speed
cargo run --release -- 100ms --verify    # matches the interactive simulator?
```

Each generated crate is a workspace of its own. Setting `CARGO_TARGET_DIR` to one directory for several of them builds Digilogisim's crates once instead of once each.

**Older releases.** A release's download holds `dls` and the examples it shipped with, so `dls run` measures it the same way.

**Benchmarks.** `cargo bench -p dls-parts --bench engine` and `cargo bench -p dls-format --bench circuits`. `DLS_BENCH_SCALE` shrinks or grows their work; CI runs both at 0.1 to catch large regressions.

**Profiles.** `perf record -g target/release/dls run --until 100ms ...`, then `perf report --no-children`, shows where the time goes.

**Small changes.** Run this way, main against itself still differs by up to 2%. Compare cycles and instructions from `perf stat -e cycles:u,instructions:u` as well as speed. Moving code also shifts how the loop's machine code lines up, which can change a machine's cycles by 1–4% with exactly the same instructions. A gain is believable when the instructions fall too. When cycles rise with fewer instructions, `perf stat -e branch-misses:u`, and `perf record -e branch-misses:u` to find where, often explain it. When a change moves cycles much more than instructions, look at `ld_blocks.store_forward:u` the same way (on Intel processors): it counts reads that stalled on something only just written in smaller pieces, such as a `Value` copied right after it was made.

**Luck of the layout.** A change to a struct's size or to any function moves others, and moves a machine's speed by 2% or so, up to 5%, with the same instructions. To tell such luck from a change's own cost, link each version several times with its functions in random order, and compare the averages. Linking again takes under a second (on Linux):

```sh
for seed in 1 2 3 4 5 6 7 8; do
  cargo rustc --release -p dls-cli --bin dls -- -C link-arg=-Wl,--shuffle-sections=.text*=$seed
  cp target/release/dls dls-$seed
done
```
