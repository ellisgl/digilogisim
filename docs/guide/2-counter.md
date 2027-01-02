# Tutorial 2: a counter

A counter counts clock ticks. This one is 4 bits wide, so it counts from 0 to 15, then wraps around to 0. It has three parts:

* A **register** holds the count. On each rising edge of its clock input, it stores the value on its `d` input, and its output `q` shows the stored value from then on.
* An **adder** works out the count plus one.
* A **clock** makes the ticks.

The register's output goes into the adder, and the adder's output goes back into the register. On each tick, the register takes the count plus one.

In this tutorial you build the counter, step it one tick at a time, go back in time, watch it as waveforms, stop it at a chosen count, and test it with a script. It ends like this:

![The counter, stepped six ticks, with its waveforms below](images/counter.png)

This tutorial assumes you know how to place, name and wire parts, as in [tutorial 1](1-half-adder.md).

## Build it

Press **Ctrl+N** to start a new circuit, then place these parts from left to right:

1. A **Clock**, from Inputs, near the top left. Its **Frequency** in Properties is 1MHz: it ticks once every microsecond.
2. A **Constant**, from Inputs, below the clock. A constant always gives the same value. In Properties, set its **Width** to 4 and its **Value** to 1.
3. An **Adder**, from Arithmetic, to the right of the constant. Its width is already 4.
4. A **Register**, from Memory, up and to the right of the adder. Its width is also 4, and its **Initial** value is 0.
5. A **Probe**, from Outputs, to the right of the register. A probe shows the value on its input. Name it `count`.

Set the constant's width before you wire it. A wire joins pins of the same width only, and the editor refuses a wire between a 1-bit pin and a 4-bit pin.

Now wire it:

1. From the constant's output to the adder's `b` input.
2. From the adder's `sum` output to the register's `d` input.
3. From the clock's output to the register's `clk` input, which is marked with a triangle.
4. From the register's `q` output to the probe.
5. From the register's `q` output to the adder's `a` input. This is the loop that feeds the count back.

The adder's `cin` and `cout` pins, and the register's `en` and `clr` pins, stay unconnected. With `en` (enable) and `clr` (clear) unconnected, the register stores its input on every tick.

Wires that carry more than one bit are drawn thicker, and show their value beside them: `0b0001` is 1 in binary.

## Name the nets

Each net gets a name like `n3` from the editor. You will look for the count and the clock by name later, so give those two nets names of their own:

1. Click the wire between the register and the probe to select it.
2. In Properties, set **Net name** to `count` and press Enter.
3. Click the wire from the clock to the register, and name its net `clk`.

A click on a wire, or on a connected pin, highlights its whole net: every wire, pin and tunnel on it. Properties lists the parts it connects; click one to go there. This also works while the circuit runs, with the Interact tool.

## Step it

The circuit is paused. The toolbar shows the simulated time, after `t =`.

1. Press **,** (comma), or click **Step clock** in the toolbar. The circuit runs to the next rising edge of the clock and settles. The probe shows `0b0001`.
2. Press , twice more. The count is 3.

To go further at once, click **x1** beside Step clock and set **Cycles**; Step clock and , then run that many. In a circuit with several clocks, choose there whose rising edges to count: any clock's, one clock's, or those of any net of one bit that you name, such as a divided clock. A long run can be paused like any other, and stops at a breakpoint.

**Step** (or **.**) is finer: it runs to the next event, a single change of one part's output.

## Go back in time

Press **B**, or click **Back** in the toolbar. The circuit goes back to the moment before the last step, and the count is 2 again.

The slider beside Back moves through the whole run so far, to go back or forward to any moment. If you change the circuit, or run on from an earlier moment, the moments after it are forgotten.

**Reset** starts again from time 0.

## Watch it as waveforms

A waveform plots a net's value over time.

1. Press **W**, or choose **View > Show waveforms**. The Waveforms panel opens below the canvas.
2. Select the `count` probe, and click **Add selected** in the panel. The panel adds the net the probe shows.
3. Type `clk` into the panel's **Net** field and press Enter.
4. Press , a few times. Each tick of `clk` adds a step to `count`.

**Zoom in**, **Zoom out** and **Show all** change how much time the panel shows. **Remove** takes a net out of the panel.

**Save as VCD...** writes the nets in the panel to a file that GTKWave and other waveform viewers open, from when each was added up to now.

## Run it to a breakpoint

So far the counter has moved only when you stepped it. To run it on its own, press **Space** or click **Run**. Simulated time then moves on at the speed chosen in the toolbar: 10us/s, ten microseconds a second, is ten ticks a second. Press Space again to pause.

While the circuit runs, it cannot be edited. The editor switches to the Interact tool until you pause it.

A breakpoint pauses a run when a net takes a value. To stop at a count of 9:

1. Select the `count` probe.
2. Press **Ctrl+B**, or choose **Simulation > Breakpoints...**, to open the Breakpoints window.
3. Click **Add breakpoint**. Its **Net** is already `count`, the net of the selected probe.
4. Set its **Value** to 9. Values can be decimal, binary (`0b1001`) or hex (`0x9`).
5. Press Space to run.

The run pauses when the count changes to 9, and the status bar says why: `Stopped at ...: count changed to 9`. With no value, a breakpoint stops at any change of its net.

## Test it with a script

A truth table, as in tutorial 1, suits a circuit whose outputs depend only on its inputs. A counter's output depends on how long it has run. For a circuit like that, write a **script**: steps that run the circuit and check values along the way.

1. Press **Ctrl+T** to open the Tests window, and click **New script**.
2. Open the new test, named `script`. Its definition, in the text box, runs the circuit for 1us and checks nothing. A test that checks nothing fails, so there is something to add.
3. Replace the definition with:

   ```ron
   Script(name: "counts to 5", steps: [Run("5us"), Expect({"count": "5"})])
   ```

4. Click **Apply**, then **Run all**. The test shows **PASS**.

The clock first rises at 0.5us, then every microsecond after that. So in 5us it rises 5 times, and the count is 5.

A script can use these steps:

| Step | What it does |
|------|--------------|
| `Set({"a": "1", "b": "0"})` | Sets switches and other inputs, then lets the circuit settle |
| `Expect({"count": "5"})` | Checks values: of a part with one pin, such as a probe or LED, or of a net |
| `Run("5us")` | Runs for a time |
| `Pulse("load")` | Sets a 1-bit input to 1, then to 0, letting the circuit settle after each |
| `Until(name: "count", value: "9", within: "20us")` | Runs until a value shows, and fails if it takes longer than `within` |

## Save it

Save the circuit as `counter.ron`. The finished file is [`examples/tutorial/counter.ron`](../../examples/tutorial/counter.ron).

Waveforms and breakpoints are part of the editor, not of the circuit, so the file does not keep them.
