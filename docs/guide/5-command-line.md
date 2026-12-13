# Tutorial 5: circuit files and the command line

A circuit file is plain text, in a format called [RON](https://github.com/ron-rs/ron). You can write one by hand, change one in a text editor, and see how it changed with git. The command-line program `dls` checks, runs and tests circuit files without the editor, so you can test circuits in scripts and in continuous integration.

In this tutorial you write a circuit file by hand, check it, test it, and run it with `dls`.

## Write a circuit

A majority vote circuit has three inputs. Its output is 1 when at least two of them are 1. That is the same as: `a` and `b` are both 1, or `b` and `c` are, or `c` and `a` are. That is three AND gates and an OR gate.

Save this as `majority.ron`:

```ron
// Majority vote: out is 1 when at least two of a, b and c are 1.
Circuit(
    format_version: 3,
    name: "majority",
    description: "1 when at least two of three inputs are 1",
    nets: { "a": 1, "b": 1, "c": 1, "ab": 1, "bc": 1, "ca": 1, "out": 1 },
    parts: {
        "in_a": (kind: Input(), pins: { "out": "a" }),
        "in_b": (kind: Input(), pins: { "out": "b" }),
        "in_c": (kind: Input(), pins: { "out": "c" }),
        "and_ab": (kind: And(), pins: { "in0": "a", "in1": "b", "out": "ab" }),
        "and_bc": (kind: And(), pins: { "in0": "b", "in1": "c", "out": "bc" }),
        "and_ca": (kind: And(), pins: { "in0": "c", "in1": "a", "out": "ca" }),
        "or": (kind: Or(inputs: 3), pins: { "in0": "ab", "in1": "bc", "in2": "ca", "out": "out" }),
        "vote": (kind: Led, pins: { "in": "out" }),
    },
    tests: [
        Table(
            name: "votes",
            inputs: ["in_a", "in_b", "in_c"],
            outputs: ["vote"],
            rows: [
                "0 0 0 | 0",
                "0 0 1 | 0",
                "0 1 0 | 0",
                "0 1 1 | 1",
                "1 0 0 | 0",
                "1 0 1 | 1",
                "1 1 0 | 1",
                "1 1 1 | 1",
            ],
        ),
    ],
)
```

Here is what each part of the file does:

* `nets` lists every net and its width in bits.
* `parts` lists every part by name. Each part has a `kind`, with its settings in brackets, and `pins`, which says which net each of its pins is on. Two pins on the same net are connected. An `Or(inputs: 3)` has three inputs, `in0` to `in2`. Settings left out take their defaults: `And()` has two 1-bit inputs.
* `tests` holds the circuit's tests, written as in tutorials [1](1-half-adder.md) and [2](2-counter.md). Inputs are named by part. Outputs are named by part (a probe, LED or output port) or by net.
* Lines that start with `//` are comments.

The file says nothing about where parts go on the schematic. The editor lays such parts out itself when it opens the file, and saves their places with `pos: (x, y)` from then on.

The [parts reference](parts.md) lists every kind of part, with its settings and pins.

## Check it

`dls check` loads a circuit, builds it, and reports problems:

```console
$ dls check majority.ron
majority.ron: 8 part(s), 7 net(s), 0 combinational loop(s)
```

A mistake gets a message that names the part, the pin and the net. If `in2` were written `in3`:

```console
$ dls check majority.ron
error: majority.ron: part "or" (or) has no pin "in3"; its pins are: in0, in1, in2, out
```

If the net `ca` were declared 2 bits wide:

```console
error: majority.ron: part "and_ca" pin "out" is 1 bit(s) wide but net "ca" is 2 bit(s) wide
```

A **combinational loop** is a path from a gate's output back to its own input with no register on it. Some loops are on purpose, as in a latch built from gates, so `dls check` warns about them, and names the parts on each, rather than refusing them:

```console
$ dls check examples/ring_oscillator.ron
warning: combinational loop through 5 part(s): inv1, inv2, inv3, inv4, nand
examples/ring_oscillator.ron: 6 part(s), 6 net(s), 1 combinational loop(s)
```

## Test it

`dls test` runs the tests in one or more circuit files:

```console
$ dls test majority.ron
majority.ron:
  ok      votes (8 checks)
1 passed, 0 failed
```

If a row is wrong, the test fails, and says where:

```console
$ dls test majority.ron
majority.ron:
  FAILED  votes (1 failed, 8 checks)
          at 40ns row 4 (0 1 1): vote = 1, expected 0
0 passed, 1 failed
```

`dls test` exits with status 1 when any test fails, so a script or a continuous integration job can stop on it. `dls test examples/*.ron` tests many files at once.

## Run it

`dls run` simulates a circuit for a stretch of time. `--set` sets an input part at time 0, or at a later time after `@`. `--trace` prints every change as it happens:

```console
$ dls run majority.ron --until 100ns --set in_a=1 --set in_b=1@50ns --trace
         0ps  a = 1
         0ps  b = 0
         0ps  c = 0
        10ns  ab = 0
        10ns  ca = 0
        10ns  bc = 0
        20ns  out = 0
        50ns  b = 1
        60ns  ab = 1
        70ns  out = 1
Final values at 100ns:
  a    1
  ab   1
  b    1
  bc   0
  c    0
  ca   0
  out  1
13 events, 11 net changes, 13 evaluations in 0.000s wall time (0.005x real time)
```

Each gate takes 10ns, its **propagation delay**, to change its output. So `ab` changes 10ns after `b`, and `out` 10ns after that. A part's delay can be set with `delay: "5ns"` in the file, or `delay: "8ns/12ns"` for different rising and falling delays. In the editor, the **Delay** field in Properties sets it.

Other options:

* `--watch a,out` traces and prints only those nets.
* `--vcd majority.vcd` writes the run as a waveform file, for a viewer such as [GTKWave](https://gtkwave.sourceforge.net/).
* Values for `--set` can be decimal, binary (`0b1010`) or hex (`0xff`), or `X` and `Z`.

`dls run --help` lists every option. `dls compile`, from [tutorial 4](4-front-panel.md), and the `--plugin` option, from [tutorial 6](6-plugins.md), are also part of `dls`.

The finished file is [`examples/tutorial/majority.ron`](../../examples/tutorial/majority.ron). Open it in the editor to see the layout the editor gives it.
