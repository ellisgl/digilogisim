# Tutorial 1: a half adder

A half adder adds two bits, `a` and `b`. It has two outputs: `sum`, the low bit of the result, and `carry`, the high bit.

| a | b | carry | sum |
|---|---|-------|-----|
| 0 | 0 | 0     | 0   |
| 0 | 1 | 0     | 1   |
| 1 | 0 | 0     | 1   |
| 1 | 1 | 1     | 0   |

`sum` is 1 when exactly one input is 1, which is what an XOR gate does. `carry` is 1 only when both inputs are 1, which is what an AND gate does.

In this tutorial you build the half adder in the editor, try it, give it a test, and save it. You will end up with this:

![The finished half adder in the editor](images/half_adder.png)

## Start the editor

Open the editor in a browser at <https://ellisgl.github.io/digilogisim/>, or run `digilogisim` from a [release](https://github.com/ellisgl/digilogisim/releases). It starts with an empty circuit.

The window has three columns:

* The **palette** on the left lists the parts you can place.
* The **canvas** in the middle shows the circuit.
* The **Properties** panel on the right shows the settings of the selected part.

To move around the canvas, scroll it, or drag with the right or middle mouse button. Ctrl + scroll zooms. F fits the whole circuit in the window.

## Place the parts

1. In the palette, under **Inputs**, click **Switch**. The status bar says the switch is being placed, and a box follows the pointer on the canvas.
2. Hold **Shift** and click the canvas near its left edge. Shift keeps the switch selected in the palette, so you can place another one.
3. Click a little lower to place the second switch. Without Shift, this click ends the placing.
4. Under **Gates**, click **XOR** and place it to the right of the top switch.
5. Click **AND** and place it to the right of the bottom switch.
6. Under **Outputs**, click **LED**. Shift-click to place one to the right of the XOR gate, then click to place one to the right of the AND gate.

To place a part, you can also type its name into **Find a part** above the palette (press / to get there) and press Enter. Esc stops placing.

Each part gets a name from its kind and a number: `switch1`, `xor1`, `led1`. Names show above the parts.

If a part lands in the wrong place, drag it somewhere else. You can also select it and press the arrow keys. To remove a part, select it and press Delete. Ctrl+Z undoes any change.

To select several parts, drag a box around them, starting on an empty spot. Dragged to the right, the box takes the parts that are inside it; dragged to the left, when its edge is dashed, also those it only touches. Shift adds to what is selected. **Edit > Align and space** then puts the parts in line, or makes the gaps between them equal.

## Name the switches and lights

Names like `switch1` say little about what a part is for. Give the switches and LEDs the names from the table:

1. Click the top switch to select it. Its settings show in Properties.
2. Click the **Name** field, replace `switch1` with `a`, and press Enter.
3. Name the bottom switch `b`, the LED beside the XOR gate `sum`, and the LED beside the AND gate `carry`.

## Wire it

To connect two pins, drag from one to the other. Pins are the small dots on the edges of parts. When the pointer is over a pin, the pin is highlighted.

1. Drag from the pin on the right of switch `a` to the top input of the XOR gate.
2. Drag from switch `a` to the top input of the AND gate.
3. Drag from switch `b` to the bottom input of the XOR gate, and from `b` to the bottom input of the AND gate.
4. Drag from the XOR gate's output, on its right, to the `sum` LED.
5. Drag from the AND gate's output to the `carry` LED.

The editor draws the wires itself. It routes them around parts, and redraws them when you move a part. If you drag a wire, you take over its route: it bends where you drop it.

Each set of pins that you connect is called a **net**. The editor names nets for you: `n1`, `n2`, and so on.

To remove a wire, click it to select it, and press Delete.

## Try it

The **Edit** tool, which you have used so far, places, moves and wires parts. The **Interact** tool works the circuit: it flips switches and presses buttons. Both are on the left of the toolbar.

1. Press **I**, or click **Interact** in the toolbar.
2. Click switch `a`. It shows 1, and the `sum` LED lights up.
3. Click switch `b`. Now `sum` goes off and `carry` lights up: 1 + 1 is binary 10.

Wires change color with the value they carry. Each value also has its own line style, so you don't need to see color to tell the values apart. A net that carries 0 or 1 has a solid line.

The circuit is paused, so it settles as soon as you click. Press **Space** (or **Run** in the toolbar) to let simulated time run instead. You need that for circuits with clocks, as in the next tutorials.

Press **E** to go back to the Edit tool.

## Test it

A test checks that the circuit still does what it should, after any later change.

1. Press **Ctrl+T**, or choose **Simulation > Tests...**, to open the Tests window.
2. Click **Record truth table**. The editor tries every combination of the switches and writes down what the LEDs show, as a test named `truth table`.
3. Click **Run all**. The test shows **PASS**.

Open the test to see the table it recorded. Check it against the table at the top of this page: a recorded table only proves that the circuit still does what it did when you recorded it.

You can edit the table in the test's text, and click **Apply**. If you change a row to something the circuit does not do, **Run all** shows **FAIL** and the rows that fail.

### See the truth table

**Simulation > Truth table...** shows the same table without making a test of it. The row that the switches are at now is marked, also as you flip them. **Keep as a test** adds the table to the circuit's tests, and **Copy** copies it for a spreadsheet.

To see what a few parts do on their own, select them and pick **Simulation > Truth table of the selection...**, or click **Truth table...** in Properties. The inputs are then the wires that come from the other parts.

Only some circuits have a truth table. If the outputs also depend on what happened before, as with a clock, a register or a latch, the window says so. All inputs together can have 10 bits at most, which is 1024 rows. Buttons and momentary switches are not among the inputs: they stay as they are when nobody presses them.

## Save it

Press **Ctrl+S** and save the circuit as `half_adder.ron`. In the browser, Save asks for a file name, and your browser downloads the file.

**File > Recent** opens it again later, without looking for it (on the desktop).

Until you save, the desktop editor keeps your changes in its own data folder, never in the circuit's file. If the editor or the computer crashes, the editor offers them to you when it next starts.

The circuit takes the name of its file: `half_adder`. A circuit file is plain text, so you can read it, and see how it changed in a version control system such as git. The finished file is [`examples/tutorial/half_adder.ron`](../../examples/tutorial/half_adder.ron).

The command-line program `dls` can run the tests in a circuit file without the editor:

```sh
dls test half_adder.ron
```
