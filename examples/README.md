# Examples

Circuits to open, use and take apart. In the editor, pick **File > Open**; the browser version has them under **File > Examples**. `dls run` and `dls compile` take them too.

To use one:

1. Open its `.ron` file. The computers' folders each have a page that says what to do there.
2. Set the speed next to the Step buttons. **1 s/s (real time)** suits the computers.
3. Press Space to run it, and Space again to pause.
4. Press P for its front panel, if it has one, and I for the Interact tool, which works the switches and buttons.
5. Click a screen's or terminal's window before you type to it.

The examples are protected, so you can change one and not lose the original. **Save** asks where to put a circuit of your own, and copies the files it uses there. What you record on an example's tapes, disks and cards is kept too, in [a folder of your own](../docs/guide/4-front-panel.md#the-examples-save-files).

The bigger computers run slower than the real ones in the editor. [Compiled](../docs/guide/4-front-panel.md#compile-it-into-a-program), all of them keep to real time. [BENCHMARKS.md](../docs/BENCHMARKS.md#example-machines) has the speeds.

## Computers

| Example | What it is | What to do with it |
|---|---|---|
| [EGL80](egl80) | Z80 home computer after the ZX81, with a cassette deck | Write programs in [its BASIC](../docs/guide/basic-egl80.md) |
| [Sprite-80](sprite80) | Z80 home computer with a TMS9918A for the picture and an AY-3-8910 for the sound | Play its game, Rockfall, with a joystick |
| [BE-6502-SER](BE-6502-SER) | Ben Eater's 6502 computer with a serial port and an LCD | Write programs in [its BASIC](../docs/guide/basic-6502.md) |
| [BE-6502-SD](BE-6502-SD) | The same with an SD card | Write programs, and keep them on the card |
| [BE-6502-LCD](BE-6502-LCD) | Ben Eater's 6502 computer with an LCD and buttons | Look through its memory with a monitor |
| [Altair 8800](altair8800) | Intel 8080 with switches and lamps, and a terminal | Key in programs in binary, or use its monitor |
| [Altair 8800 with floppy disks](altair_cpm) | The same with 64K and two disk drives | Use CP/M 2.2, and write programs with it |
| [COSMAC ELF](cosmac_elf) | CDP1802 with a hex display, graphics and a cassette deck | Key in programs, and load a picture from tape |
| [SAP-1](sap1) | 8-bit microcoded computer with 16 bytes of RAM | Program it with its switches, and watch each step |
| [i8008](i8008) | Intel 8008 board | Set its switches and watch its lights |
| [MCS-4](mcs4) | Intel 4004 trainer with a hex keypad | Press its keys |
| [micro6502](micro6502) | 6502 with a text screen, keyboard and speaker | Type on its screen |
| [TTL-8](ttl8) | 8-bit computer made of 7400-series chips | Type on its screen |
| [SLICE-16](slice16) | 16-bit computer made of Am2900 bit slices | Watch it list prime numbers, or give it an instruction of your own |
| [Z80 stopwatch](z80_stopwatch) | Z80 with a CTC, a PIO, an 8254 and an 8255, run by interrupts | Time something, and see what each chip does for it |
| [EPROMMINT](eprommint) | 8-bit CPU made of EPROM lookup tables | Watch it write its name |

New to programming? Start with the [EGL80](egl80): its manual begins from nothing.

## Small circuits

### Logic and arithmetic

| Circuit | What to try |
|---|---|
| [half_adder.ron](half_adder.ron), [full_adder.ron](full_adder.ron) | Click the switches: they are added in binary. |
| [adder4.ron](adder4.ron) | Four of `full_adder.ron`, used as subcircuits, add two 4-bit numbers. |
| [alu.ron](alu.ron) | Set `a`, `b` and the operation `op`: 0 add, 1 subtract, 2 AND, 3 OR, 4 XOR, 5 NOT a, 6 shift left, 7 shift right. |
| [drawn_wires.ron](drawn_wires.ron) | A half adder whose wires were drawn by hand. Drag one to bend it. |

### Counters and clocks

| Circuit | What to try |
|---|---|
| [counter.ron](counter.ron) | A 4-bit counter: watch it in the waveforms. |
| [ripple_counter.ron](ripple_counter.ron) | T flip-flops, each clocking the next. Step it to see the ripple. |
| [two_clocks.ron](two_clocks.ron) | Two counters on clocks of 1 MHz and 3.3 MHz. |
| [ring_oscillator.ron](ring_oscillator.ron) | Set `enable` to 1 and it oscillates, which the editor reports. |

### Buses

| Circuit | What to try |
|---|---|
| [tristate_bus.ron](tristate_bus.ron) | Turn on `oe_a` or `oe_b` to drive the bus. With both, they fight. |
| [tunnel_bus.ron](tunnel_bus.ron) | A bus that goes on without a drawn wire. |

### Switches and front panels

| Circuit | What to try |
|---|---|
| [switches.ron](switches.ron) | Every style of switch and button. |
| [switches_spdt.ron](switches_spdt.ron) | Double-throw switches with real contacts. |
| [relays.ron](relays.ron) | Relays: one that holds itself in, a buzzer, and a staircase lamp. |
| [front_panel.ron](front_panel.ron) | A 12-bit counter behind a panel: press P, set a number, press LOAD, flip RUN. |
| [controls.ron](controls.ron) | A mouse, a joystick and an NES controller. |

### Displays and video

| Circuit | What to try |
|---|---|
| [displays/oled_picture.ron](displays/oled_picture.ron) | Sends a picture to a 128 x 64 OLED. Run it for 9 ms. |
| [displays/nokia_picture.ron](displays/nokia_picture.ron) | The same with the LCD of an old Nokia phone. Run it for 5 ms. |
| [displays/clock.ron](displays/clock.ron) | A DS1307's time on eight digits by a MAX7219, with no processor. Run it in real time. |
| [video/test_pattern.ron](video/test_pattern.ron) | Two counters make a PAL test pattern on a monitor. |

### 7400-series and other chips

| Circuit | What to try |
|---|---|
| [ttl/counter_7448.ron](ttl/counter_7448.ron) | A 74LS161 counts on a 7-segment digit. |
| [ttl/hex_displays.ron](ttl/hex_displays.ron) | A counter in hex, on two TIL311s and on 7-segment digits with a 9368 each. Run it in real time. |
| [ttl/blinker_555.ron](ttl/blinker_555.ron) | A 555 blinks an LED once a second. Run it in real time. |
| [ttl/lcd_hello.ron](ttl/lcd_hello.ron) | A counter and a ROM write on an LCD, with no processor. |

### Sound

| Circuit | What to try |
|---|---|
| [sound/ay_3_8910_tune.ron](sound/ay_3_8910_tune.ron) | An AY-3-8910 plays the same minuet, with its envelope and with noise for the beat. |
| [sound/sn76489_tune.ron](sound/sn76489_tune.ron) | An SN76489 plays a minuet from a ROM, with no processor. Turn Sound on and run it in real time. |

### Serial ports and MIDI

| Circuit | What to try |
|---|---|
| [serial_echo.ron](serial_echo.ron) | Type in the terminal, and it comes back over the wire. |
| [acia_echo.ron](acia_echo.ron) | A 65C02 echoes what you type in capitals. |
| [midi.ron](midi.ron) | Click the keyboard's window and play it with the keys A to `;`, with Sound on. |

### For the tutorials, and more

* [tutorial/](tutorial) has the finished circuits of the [tutorials](../docs/guide/README.md#tutorials).
* [params/registers.ron](params/registers.ron) uses one subcircuit at two widths.
* [plugins/lfsr-noise](plugins/lfsr-noise) has a chip written in Rust, which needs [a build of its own](../docs/guide/6-plugins.md).
