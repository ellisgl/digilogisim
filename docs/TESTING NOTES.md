# Testing notes

This is an optional form for writing down what you find while trying
Digilogisim. Fill in only the parts you tried and leave the rest blank.
A few lines about one part are as welcome as a whole form.

To send your notes, open an issue at
https://github.com/ellisgl/digilogisim/issues and paste the form in, or
attach the filled-in file. If something went wrong, attach the circuit
file (`.ron`) too if you can: it is usually the quickest way to find the
cause.

## How to fill it in

Start each line you fill in with one of these marks, then write what you
saw after it:

| Mark | Meaning                                     |
|------|---------------------------------------------|
| OK   | Works as you expected                       |
| ODD  | Works, but something looks or feels wrong   |
| BUG  | Doesn't work, gives a wrong result, or crashes |
| IDEA | A suggestion rather than a problem          |

For example:

```text
- Clock: ODD The period field accepts "0ms" and the clock then never ticks.
- LED: OK
```

For anything marked BUG, the [bug report](#bug-report) section at the end
has room for the steps that cause it.

## About you and your setup

- Digilogisim version (from the download's name, or `dls --version`):
- Desktop or web version:
- Operating system and version:
- Browser and version (web version only):
- Screen size and scaling (if anything looked wrong):
- How you know digital logic (new to it, student, hobbyist, professional):
- Other simulators you have used (Logisim, Digital, ...):

## General

- First start (download, unpacking, starting it up):
- Look and layout of the window:
- Editor:
  - Placing parts:
  - Drawing, bending and deleting wires:
  - Selecting, moving, rotating:
  - Copy, cut, paste:
  - Undo and redo:
  - Properties panel:
  - Naming nets:
  - Zooming, panning, fit (F):
  - Keyboard shortcuts:
- Simulation:
  - Run, pause, step:
  - Speed setting:
  - Waveforms:
  - Breakpoints:
  - Speed of big circuits (which circuit, how fast):
- Files:
  - New, open, save, save as:
  - Subcircuits from other files:
  - Exporting pictures:
- Front panel:
- Drawings (text, rectangles, ellipses, lines):
- Test scripts:
- Command line (`dls`, including `--vcd` waveform files):
- Compiled programs (`dls compile`):
- Plugins:
- Web version (opening and saving files, speed):
- Screen reader and keyboard-only use:
- User guide and tutorials:
  - 1. Half adder:
  - 2. Counter:
  - 3. Subcircuits:
  - 4. Front panel:
  - 5. Command line:
  - 6. Plugins:
  - Parts reference:
- Examples (which ones you opened, and how they ran):
  - Small examples (`examples/*.ron`):
  - SAP-1 (`examples/sap1`):
  - micro6502 (`examples/micro6502`):
  - TTL-8 (`examples/ttl8`):
  - Displays and video (`examples/displays`, `examples/video`):
  - BE-6502-LCD (`examples/BE-6502-LCD`):
  - BE-6502-SER (`examples/BE-6502-SER`):

## Parts

The names and groups below match the palette and the
[parts reference](guide/parts.md).

- Inputs:
  - Switch:
  - Button:
  - SPDT switch:
  - SPDT button:
  - Clock:
  - Constant:
- Gates (AND, OR, XOR, NAND, NOR, XNOR, NOT, Buffer, Tri-state):
- Arithmetic:
  - Adder:
  - ALU:
  - Multiplier:
  - Divider:
  - Shifter:
  - Comparator:
- Memory:
  - Register:
  - Counter:
  - Shift register:
  - Random source:
  - ROM:
  - RAM:
  - 62256:
  - 28C256:
- Selection:
  - Multiplexer:
  - Decoder:
  - Priority encoder:
- Flip-flops & latches:
  - D flip-flop:
  - T flip-flop:
  - JK flip-flop:
  - D latch:
  - SR latch:
- Outputs:
  - LED:
  - Probe:
- Subcircuits:
  - Input port:
  - Output port:
- Wiring:
  - Tunnel:
  - Bus tap:
  - Pull-up:
  - Pull-down:
- Processors:
  - 6502:
  - 65C02:
- Displays:
  - monitor:
  - text_screen:
  - 7seg:
  - rgb_led:
  - led_matrix:
  - char_lcd:
  - oled:
  - nokia_lcd:
- Input devices:
  - serial:
  - midi_in:
  - mouse:
  - joystick:
  - keyboard:
- Interfaces:
  - 6520:
  - 6821:
  - 6522:
  - W65C22:
  - 6532:
  - 6845:
  - 6545:
  - 6850:
  - 6551:
  - W65C51:
- Sound:
  - midi_out:
  - speaker:
- Timers:
  - 555:
  - 556:
- 7400 series (name each chip you tried, e.g. "74161: OK"):
- 4000 series (name each chip you tried):
- Parts you missed (what they are and what you would use them for):

## Bug report

Copy this block once for each problem marked BUG.

```text
What I did (step by step):
1.
2.
3.

What I expected:

What happened instead (error messages, screenshots):

Does it happen every time?

Circuit file attached: yes / no
```

## Anything else

Anything that doesn't fit above: what you liked, what got in your way,
what you would like to build with it.
