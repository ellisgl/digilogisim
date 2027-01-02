# Tutorial 3: subcircuits

A circuit can use another circuit as one of its parts: a **subcircuit**. You build a piece once, test it once, and then use it as many times as you need. Real designs are built this way: an adder from full adders, a CPU from an adder, registers and a control unit.

In this tutorial you turn the half adder from [tutorial 1](1-half-adder.md) into a part, then use two of them to build a **full adder**. A full adder adds three bits: `a`, `b`, and a carry in, `cin`, from the column to its right. Its outputs are `sum` and the carry out, `cout`:

* The first half adder adds `a` and `b`.
* The second adds that sum and `cin`, to give `sum`.
* If either half adder carries, so does the full adder: an OR gate joins the two carries into `cout`.

You will end up with this:

![The full adder, made of two half adders and an OR gate](images/full_adder.png)

## Give the half adder ports

A part needs pins. In a subcircuit, the pins are its **ports**: an **Input port** for each input, and an **Output port** for each output. Each pin takes its name from its port.

Open your `half_adder.ron` from tutorial 1, then save it under a new name, `half.ron`, so the original stays as it is. On the desktop, use **File > Save As...**. In the browser, use **File > Save...** and type the new name.

Now replace each switch and LED with a port of the same name:

1. Select switch `a` and press Delete. Its wires go with it.
2. From the palette's **Subcircuits** group, place an **Input port** where the switch was, and name it `a`.
3. Wire it to the top inputs of the XOR and AND gates, as switch `a` was.
4. Do the same for switch `b`, with an Input port named `b`.
5. Replace the `sum` and `carry` LEDs with **Output ports** named `sum` and `carry`, and wire the gates to them.

Ports still work like switches and lights in the circuit itself. With the Interact tool, you can click an input port to change it, and an output port shows its value. The truth table from tutorial 1 still passes: it takes its inputs from ports as it did from switches. Open the Tests window with Ctrl+T and click **Run all** to check.

Save the circuit again.

## Build the full adder

1. Press **Ctrl+N** for a new circuit.
2. Save it right away as `full_adder.ron`, in the same folder as `half.ron`. A circuit names the subcircuits it uses by their path, relative to its own folder. Until it is saved, it has no folder, and it would name `half.ron` by its full path.
3. Place three Input ports on the left, and name them `a`, `b` and `cin`.
4. At the top of the palette, click **Use a circuit file...** and choose `half.ron`. Click the canvas to place it, to the right of `a` and `b`. Do it again to place a second one, lower down and further right. The two parts are named `half1` and `half2`, after the file. Each has the pins `a`, `b`, `sum` and `carry`.
5. Place an **OR** gate below the second half adder, and two Output ports on the right, named `sum` and `cout`.

In the browser, **Use a circuit file...** copies the file you choose into the browser's memory, beside your circuit. When you download both files, keep them in one folder, so that the full adder finds `half.ron` again.

Now wire it:

1. `a` to `half1`'s `a` pin, and `b` to its `b` pin.
2. `half1`'s `sum` to `half2`'s `a`, and `cin` to `half2`'s `b`.
3. `half2`'s `sum` to the `sum` port.
4. Both half adders' `carry` pins to the OR gate's inputs, and the OR gate's output to `cout`.

## Test it

Open the Tests window (Ctrl+T) and click **Record truth table**. The table has eight rows, one for each combination of `a`, `b` and `cin`. Check it: in each row, `cout sum` read as a 2-bit binary number is the number of inputs that are 1.

| a | b | cin | cout | sum |
|---|---|-----|------|-----|
| 0 | 0 | 0   | 0    | 0   |
| 0 | 0 | 1   | 0    | 1   |
| 0 | 1 | 1   | 1    | 0   |
| 1 | 1 | 1   | 1    | 1   |

The table above shows four of the eight rows.

Save the circuit. The finished files are [`examples/tutorial/half.ron`](../../examples/tutorial/half.ron) and [`examples/tutorial/full_adder.ron`](../../examples/tutorial/full_adder.ron).

## Inside a subcircuit

Double-click `half1` to look inside it, or select it and click **Look inside** in Properties. You see its circuit with the values it has in this place, also while it runs: flip `a`, and compare `half1` with `half2`. Press Backspace to go back out.

Looking inside changes nothing. Select `half1` and click **Open subcircuit** in Properties to open `half.ron` in the editor. If you change it and save it, every circuit that uses it gets the change the next time it loads.

A subcircuit's own nets get the part's name in front: inside `half1`, a net `n3` is `half1/n3`. Use these names in the Waveforms panel, in breakpoints and in test scripts.

## Make a subcircuit from parts you have

You don't have to plan ahead. When part of a circuit has grown big enough to be one of its own, select its parts (drag a box around them) and pick **Edit > Make subcircuit...**, or click **Make subcircuit...** in Properties. Save the circuit first: the new file goes in the same folder.

Give it a name, and look through its ports. There is one for each connection between the selected parts and the rest, named after the net, tunnel, switch or light on it if that has a name, and you can change the names. Click **Make subcircuit**: the parts are now in the new file, and a subcircuit is in their place, wired as they were. The circuit does exactly what it did before, and its tests still work.

* Undo puts the parts back. The new file stays in the folder.
* Tunnels only join wires within one circuit. Where they joined the selected parts to others, there is now a port, with a tunnel of the same label on both sides.
* Ports of the circuit, parts on its front panel, and parts that its parameters set have to stay in it. Leave them out of the selection.
* Nobody can work a switch or button inside a subcircuit, so you usually leave those out too.
* A memory with **Keep contents** on starts afresh, as what it keeps goes by its name, and that is now the subcircuit's name and its own.
* In the browser, the new file is downloaded too. Keep it in one folder with the circuit.

## Going further

* [`examples/adder4.ron`](../../examples/adder4.ron) chains four full adders into a 4-bit adder.
* A subcircuit can have **parameters**, such as its width, which each part that uses it sets in Properties. [`examples/params`](../../examples/params) has a register of any width, and a circuit that uses it at two widths. [DESIGN.md](../DESIGN.md#subcircuits-and-parameters) shows how to declare parameters in a circuit file.
