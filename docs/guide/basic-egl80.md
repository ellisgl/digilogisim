# EGL80 BASIC

The [EGL80](../../examples/egl80) is a small home computer with a BASIC of its own, in the style of the early 1980s: whole numbers, one-letter variables and 32 columns. This page teaches it from the start, and then lists every word it knows.

If you have never programmed before, read it from the top and type everything in. Nothing you type can break the machine: at worst, press **RESET** on its front panel.

## Starting

1. Open `examples/egl80/egl80.ron` in the editor, set the speed to **1 s/s (real time)** and press Space to run it. The editor runs this machine well below its real speed. For full speed, [compile it](4-front-panel.md#compile-it-into-a-program) first.
2. Click the monitor's window. After a moment it says `EGL80 BASIC`, how much memory is free, and `READY`.
3. Type `PRINT 6*7` and press Enter. It answers `42`.

Backspace takes back a character. Escape is BREAK: it stops a program that is running.

## Your first program

A line that starts with a number is not done at once. It is kept, as part of a program:

```basic
10 PRINT "HELLO"
20 PRINT "FROM THE EGL80"
```

Type `RUN` and Enter to run it:

```text
HELLO
FROM THE EGL80
```

The lines run in the order of their numbers, whatever order you typed them in. Counting in tens leaves room to add lines between them later.

| Type | To |
|---|---|
| `LIST` | see the program; `LIST 50` starts at line 50 |
| `EDIT 10` | get line 10 back to change: Backspace, type, Enter |
| `10 PRINT "BYE"` | put a new line 10 in place of the old one |
| `10` | take line 10 out |
| `NEW` | throw the program away and start another |

## Variables

A variable is a box with a name, from `A` to `Z`, that holds a number. `LET` puts a number in it, and you can leave the word out:

```basic
10 LET A=7
20 B=A*2+1
30 PRINT "A IS ";A
40 PRINT "B IS ";B
```

```text
A IS 7
B IS 15
```

In `PRINT`, a `;` between two things puts them side by side, and a `,` moves on to the next eighth column. At the end of the line, either keeps the next `PRINT` on the same row.

`INPUT` asks whoever runs the program for a number:

```basic
10 INPUT "HOW OLD ARE YOU";A
20 PRINT "IN MONTHS: ";A*12
```

```text
HOW OLD ARE YOU? 11
IN MONTHS: 132
```

## Decisions

`IF` does the rest of the line only when something is true. `THEN` can be followed by a statement, or by the number of a line to go to:

```basic
10 INPUT "A NUMBER";N
20 IF N%2=0 THEN PRINT "EVEN":GOTO 40
30 PRINT "ODD"
40 IF N>100 THEN PRINT "AND BIG"
```

```text
A NUMBER? 128
EVEN
AND BIG
```

`%` gives what is left over after a division. The `:` puts two statements on one line; both belong to the `IF`.

## Doing things again

`FOR` and `NEXT` repeat what is between them, and count meanwhile:

```basic
10 FOR I=1 TO 5
20 PRINT I,I*I
30 NEXT I
40 FOR I=10 TO 0 STEP -5
50 PRINT I;" ";
60 NEXT I
```

```text
1       1
2       4
3       9
4       16
5       25
10 5 0
```

The part between is always done at least once, even in `FOR I=3 TO 1`.

`GOTO` goes to a line. On its own it repeats for ever, until BREAK (Escape):

```text
10 PRINT "HELP ";
20 GOTO 10
```

## Subroutines

`GOSUB` goes to a line too, but `RETURN` comes back to just after it. That way one piece of a program can be used from several places. `STOP` keeps the program from running on into it:

```basic
10 N=5
20 GOSUB 100
30 N=12
40 GOSUB 100
50 STOP
100 FOR I=1 TO N
110 PRINT "*";
120 NEXT I
130 PRINT
140 RETURN
```

```text
*****
************
```

## The screen and the keyboard

The screen has 24 rows of 32 characters. `CLS` clears it, and `PRINT AT row,column;` prints anywhere on it, from `0,0` at the top left.

`KEY` is the code of the key held down now, or 0. In a sum, a character in quotes is its code, so `IF KEY="Q"` asks whether Q is held. This moves an `O` with the keys A and D until you press Q:

```text
10 CLS
20 X=15
30 PRINT AT 10,X;"O";
40 K=KEY
50 IF K="Q" THEN STOP
60 PRINT AT 10,X;" ";
70 IF K="A" AND X>0 THEN X=X-1
80 IF K="D" AND X<30 THEN X=X+1
90 GOTO 30
```

`RND(6)` is a whole number from 1 to 6, by chance, like a die.

## A game

```text
10 REM GUESS THE NUMBER
20 N=RND(100)
30 T=0
40 PRINT "I HAVE A NUMBER FROM 1 TO 100."
50 INPUT "YOUR GUESS";G
60 T=T+1
70 IF G<N THEN PRINT "MORE."
80 IF G>N THEN PRINT "LESS."
90 IF G<>N THEN 50
100 PRINT "YES! TRIES: ";T
```

You need not type this one: `DEMO 2` does it for you. `DEMO 1` types in a program that finds prime numbers, and `DEMO 3` a bouncing ball. Then `LIST` and `RUN` them, and try changing them. `DEMO` replaces the program in memory.

## Keeping a program

Programs go on a cassette. The deck is on the front panel (press P, then use the Interact tool).

1. Type `SAVE "GAME"`, press **REC** on the deck, then press Enter. The picture goes away while the tape turns, as the processor is too busy to draw it.
2. When the picture is back, press **STOP**.

To load it again:

1. Press **REW** on the deck, and type `LOAD "GAME"`.
2. Press **PLAY**, then Enter. It shows the names of the programs it finds on the way.

`LOAD` without a name takes the next program on the tape. Space stops either. Names have up to 11 characters.

The deck keeps the tape in a file by itself. [Cassettes](4-front-panel.md#cassettes) tells you where, and how to give a tape a name or put in a blank one.

## All the words

### Statements

| Word | What it does |
|---|---|
| `PRINT "A";B,C` | Prints. `;` goes straight on, `,` goes to the next eighth column. Alone, it prints an empty row. |
| `PRINT AT R,C;"X"` | Prints at row R, column C. |
| `INPUT A`, `INPUT "NAME";A` | Asks for a number. It also takes a sum, such as `3*4`. Only in a program. |
| `LET A=1`, `A=1` | Gives a variable a value. |
| `IF … THEN …` | Does the rest of the line if the condition is not 0. `THEN 50` goes to line 50. |
| `GOTO 50` | Goes to a line. The number may be a sum: `GOTO 100*N`. |
| `GOSUB 100`, `RETURN` | Goes to a subroutine, and comes back. |
| `FOR I=1 TO 9 STEP 2`, `NEXT I` | Repeats. `STEP` is 1 if left out; `NEXT` alone ends the innermost `FOR`. |
| `STOP` | Ends the program. |
| `REM …` | A remark for people: the rest of the line is ignored. |
| `CLS` | Clears the screen. |
| `POKE A,V` | Puts the byte V in memory at address A. |
| `RUN`, `RUN 50` | Sets all variables to 0, then runs the program, from line 50 if given. |
| `LIST`, `LIST 50` | Shows the program, from line 50 if given. |
| `EDIT 50` | Gives you line 50 to change. |
| `NEW` | Throws the program away. |
| `DEMO 1` | Types in demonstration 1, 2 or 3. |
| `SAVE "NAME"`, `LOAD "NAME"` | Writes the program to tape, and reads it back. |

### Sums

From what is done first to what is done last:

| | |
|---|---|
| `( )` | parentheses |
| `* / %` | multiply, divide, what is left over |
| `+ -` | add, subtract |
| `= < > <= >= <>` | compare: -1 if true, 0 if not |
| `NOT` | the opposite |
| `AND` | both |
| `OR` | either |

| Function | Is |
|---|---|
| `RND(N)` | a number from 1 to N, by chance |
| `ABS(N)` | N without its minus |
| `PEEK(A)` | the byte in memory at address A |
| `KEY` | the code of the key held, or 0 |
| `MEM` | how many bytes are free |
| `"X"` | the code of a character |
| `CHR(N)` | in `PRINT` only: the character with code N, 32 or more |

### Errors

An error names the line it is in, as in `SYNTAX ERROR IN 20`. `EDIT 20` is then a good next step.

| Message | Usually means |
|---|---|
| `SYNTAX ERROR` | A word is misspelled, or something is missing. |
| `NUMBER TOO BIG` | A number is beyond 32767 or -32768, or out of range for what it is used for. |
| `DIVISION BY 0` | |
| `NO SUCH LINE` | `GOTO`, `GOSUB` or `EDIT` to a line that is not there. |
| `NEXT WITHOUT FOR` | |
| `RETURN WITHOUT GOSUB` | Often a missing `STOP` before a subroutine. |
| `OUT OF MEMORY` | The program is too big, or a subroutine calls itself for ever. |
| `TAPE ERROR` | The recording is damaged or incomplete. The old program is gone. |
| `BREAK` | You stopped it. |

After a wrong answer, `INPUT` just asks again.

## Limits

* Numbers are whole, from -32768 to 32767. `7/2` is 3. To work with money, count in cents.
* Variables are the 26 letters. There are no arrays and no variables for text.
* Line numbers go from 1 to 9999, and a line has up to 64 characters.
* Memory is 16K with the memory pack in, and 1K without it, which leaves 789 bytes. Flip the slide switch, then press RESET. Changing it loses your program.
