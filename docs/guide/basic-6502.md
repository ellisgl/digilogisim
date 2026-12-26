# BASIC on the 6502 computers

Two examples are Ben Eater's 6502 computer with a serial port and a full BASIC: [BE-6502-SER](../../examples/BE-6502-SER), and [BE-6502-SD](../../examples/BE-6502-SD), which can keep programs on an SD card. Their BASIC is the Commodore 64's, so most books and listings for that computer apply, apart from graphics, sound and the [differences below](#what-is-different-from-a-commodore-64).

If you have never programmed before, read this from the top and type everything in. For something smaller to start with, there is also the [EGL80's BASIC](basic-egl80.md).

## Starting

1. Open the circuit in the editor, set the speed to **1 s/s (real time)** and press Space to run it.
2. Click the terminal's window. It says `BEN EATER 6502 BASIC`, how much memory is free, and `READY.`
3. Type `PRINT 6*7` and press Enter. It answers `42`.

You can type small letters; they turn into capitals. Backspace takes back a character. Control-C stops a program that is running. You can type up to ten keys ahead while the computer is busy.

## Your first program

A line that starts with a number is not done at once. It is kept, as part of a program:

```basic
10 PRINT "HELLO"
20 PRINT "FROM THE 6502"
```

Type `RUN` and Enter to run it:

```text
HELLO
FROM THE 6502
```

The lines run in the order of their numbers, whatever order you typed them in. Counting in tens leaves room to add lines between them later.

| Type | To |
|---|---|
| `LIST` | see the program; `LIST 20-50` shows a part of it |
| `10 PRINT "BYE"` | put a new line 10 in place of the old one |
| `10` | take line 10 out |
| `NEW` | throw the program away and start another |

There is no way to edit a line but to type it again.

## Variables

A variable is a box with a name. One that ends in `$` holds text, called a *string*; the others hold numbers, with fractions if need be:

```basic
10 PRICE=2.5
20 COUNT=3
30 NAME$="APPLES"
40 PRINT COUNT;NAME$;" COST";PRICE*COUNT
```

```text
 3 APPLES COST 7.5
```

A number is printed with a space before it (or its minus sign) and one after it. In `PRINT`, a `;` puts things side by side and a `,` moves on to the next tenth column.

**Only the first two letters of a name count.** `PRICE` and `PRINCE` would be one variable. A name must not have a BASIC word in it either: `SCORE` fails because of the `OR`, and `TOTAL` because of the `TO`.

`INPUT` asks whoever runs the program:

```basic
10 INPUT "YOUR NAME";N$
20 INPUT "TWO NUMBERS";A,B
30 PRINT "WELL, ";N$;", THEY MAKE";A+B
```

```text
YOUR NAME? ADA
TWO NUMBERS? 3,4.5
WELL, ADA, THEY MAKE 7.5
```

## Decisions

`IF` does the rest of the line only when something is true. `THEN` can be followed by a statement, or by the number of a line to go to:

```basic
10 INPUT "PASSWORD";P$
20 IF P$="SESAME" THEN 50
30 PRINT "WRONG"
40 END
50 PRINT "COME IN"
```

```text
PASSWORD? SESAME
COME IN
```

## Doing things again

`FOR` and `NEXT` repeat what is between them, and count meanwhile:

```basic
10 FOR I=1 TO 4
20 PRINT I,I*I,SQR(I)
30 NEXT
40 FOR X=1 TO 0 STEP -0.25:PRINT X;:NEXT
```

```text
 1         1         1 
 2         4         1.41421356 
 3         9         1.73205081 
 4         16        2 
 1  .75  .5  .25  0 
```

The part between is always done at least once. `GOTO 10` goes to line 10; a program that does so for ever stops with Control-C, and `CONT` goes on from there. (After Control-C at an `INPUT`, it cannot.)

## Subroutines

`GOSUB` goes to a line too, but `RETURN` comes back to just after it. `END` keeps the program from running on into the subroutine:

```basic
10 A$="LOUD":GOSUB 100
20 A$="CLEAR":GOSUB 100
30 END
100 PRINT "*** ";A$;" ***"
110 RETURN
```

```text
*** LOUD ***
*** CLEAR ***
```

`ON N GOSUB 100,200,300` picks the first, second or third line, by N. `ON N GOTO` does the same without coming back.

## Lists of things

An *array* is a row of variables with numbers. `DIM` says how many there are. `READ` takes the next value from the program's `DATA` lines:

```basic
10 DIM D$(7)
20 FOR I=1 TO 7:READ D$(I):NEXT
30 INPUT "DAY (1-7)";N
40 PRINT "THAT IS ";D$(N)
50 DATA MONDAY,TUESDAY,WEDNESDAY,THURSDAY
60 DATA FRIDAY,SATURDAY,SUNDAY
```

```text
DAY (1-7)? 3
THAT IS WEDNESDAY
```

## Working with text

```basic
10 A$="DIGILOGISIM"
20 PRINT LEN(A$);LEFT$(A$,4);" ";RIGHT$(A$,3);" ";MID$(A$,5,3)
30 FOR I=LEN(A$) TO 1 STEP -1
40 PRINT MID$(A$,I,1);
50 NEXT:PRINT
60 PRINT "HALF"+"WAY",ASC("A"),CHR$(66)
```

```text
 11 DIGI SIM LOG
MISIGOLIGID
HALFWAY    65       B
```

## Single keys

`INPUT` waits for a whole line. `GET` takes one key, if one was typed, and does not wait or show it. To wait for a key, ask until there is one:

```text
10 PRINT "PRESS A KEY, OR Q TO STOP"
20 GET K$:IF K$="" THEN 20
30 PRINT "THAT WAS ";K$;", CODE";ASC(K$)
40 IF K$<>"Q" THEN 20
```

## Chance

`RND(1)` is a number from 0 up to 1, by chance; `INT(RND(1)*6)+1` is a throw of a die.

The numbers are the same each time the computer starts, as it has no clock to begin from. For a different game each time, give `RND` a negative number once at the start of the program, one that the player picks:

```text
10 INPUT "ANY NUMBER";S:S=RND(-ABS(S)-1)
20 N=INT(RND(1)*100)+1
30 INPUT "GUESS, 1 TO 100";G
40 IF G<N THEN PRINT "HIGHER":GOTO 30
50 IF G>N THEN PRINT "LOWER":GOTO 30
60 PRINT "YES!"
```

## Writing on the LCD

`POKE` puts a byte at an address, and the computer's 6522 chip is in memory like everything else. Its port B, at address 24576, is wired to the character LCD: bits 0 to 3 are the data, bit 4 says that it is a character rather than a command, and bit 6 tells the LCD to take it. Each byte goes in two halves:

```text
10 PB=24576:POKE PB,0:POKE PB+2,127
20 FOR I=1 TO 4:READ N:GOSUB 200:NEXT
30 R=0:FOR I=1 TO 4:READ B:GOSUB 100:NEXT
40 A$="HELLO"
50 R=16:FOR I=1 TO LEN(A$)
60 B=ASC(MID$(A$,I,1)):GOSUB 100:NEXT
70 END
100 N=INT(B/16)+R:GOSUB 200
110 N=(B AND 15)+R
200 POKE PB,N:POKE PB,N+64:POKE PB,N
210 RETURN
300 DATA 3,3,3,2,40,12,1,6
```

* Line 10 makes the port an output.
* Lines 20 and 30 set the LCD up, with the values in line 300.
* Lines 100 and 200 send a byte: a command if `R` is 0, a character if it is 16. `R=0:B=192:GOSUB 100` moves to the second row.

You need not type it: it is `hello-lcd.bas` in [examples/BE-6502-SER](../../examples/BE-6502-SER). Pick **Send file…** above the terminal, and then type `RUN`.

## Keeping a program

**On BE-6502-SD**, programs go on the SD card:

| Type | To |
|---|---|
| `LOAD "$"` | list the files on the card; your program stays in memory |
| `SAVE "GAME"` | save the program, over an older `GAME` if there is one |
| `LOAD "GAME"` | load it, in place of the one in memory |
| `VERIFY "GAME"` | check that the file is the same as the program |

Names have up to eight letters and digits. [SD cards](4-front-panel.md#sd-cards) tells you where the card is kept.

**On BE-6502-SER** there is nowhere to save to. Keep your programs as text files on your own computer instead:

* To load one, pick **Send file…** above the terminal.
* To save one, pick **Capture** above the terminal, type `LIST`, and save what it captured.

This works on BE-6502-SD too.

## The words

### Statements

| Word | What it does |
|---|---|
| `PRINT`, `?` | Prints. `TAB(N)` goes to column N, and `SPC(N)` prints N spaces. |
| `INPUT "TEXT";A,B$` | Asks for values. |
| `GET A$` | Takes one key without waiting; `A$` is empty if none was typed. |
| `LET A=1`, `A=1` | Gives a variable a value. |
| `IF … THEN …` | Does the rest of the line if the condition is true. |
| `GOTO`, `GOSUB`, `RETURN`, `ON … GOTO`, `ON … GOSUB` | Go to other lines. |
| `FOR I=1 TO 9 STEP 2`, `NEXT` | Repeats. |
| `READ`, `DATA`, `RESTORE` | Read values from the program; `RESTORE` starts again at the first. |
| `DIM A(20)` | Makes an array, here with the numbers 0 to 20. One of up to 10 needs no `DIM`. |
| `DEF FNA(X)=X*X` | Makes a function of your own, used as `FNA(5)`. |
| `REM` | A remark for people. |
| `END`, `STOP` | End the program; `STOP` says where. `CONT` goes on after either. |
| `POKE A,V` | Puts the byte V in memory at address A. |
| `SYS A` | Runs machine code at address A. |
| `RUN`, `LIST`, `NEW`, `CLR` | `CLR` forgets the variables and keeps the program. |

### Functions

| | |
|---|---|
| Numbers | `ABS` `INT` `SGN` `SQR` `RND` `EXP` `LOG` (natural) `SIN` `COS` `TAN` `ATN` (in radians) |
| Text | `LEN` `LEFT$` `RIGHT$` `MID$` `ASC` `CHR$` `STR$` `VAL` |
| The machine | `PEEK(A)` the byte at an address, `FRE(0)` the memory left, `POS(0)` the column |

Sums use `+ - * /` and `^` for powers, `= < > <= >= <>` to compare, and `AND OR NOT`. A comparison is -1 if true and 0 if not.

### Errors

An error names the line it is in, as in `?SYNTAX  ERROR IN 20`.

| Message | Usually means |
|---|---|
| `SYNTAX` | A word is misspelled, something is missing, or a variable's name has a word in it. |
| `TYPE MISMATCH` | Text where a number should be, or the other way round. |
| `UNDEF'D STATEMENT` | `GOTO` or `GOSUB` to a line that is not there. |
| `ILLEGAL QUANTITY` | A number out of range, such as `SQR(-1)` or `POKE` of more than 255. |
| `OUT OF DATA` | More `READ` than `DATA`. |
| `BAD SUBSCRIPT` | An array without that element: check its `DIM`. |
| `REDIM'D ARRAY` | A second `DIM` for the same array, or one after it was used. |
| `NEXT WITHOUT FOR`, `RETURN WITHOUT GOSUB` | Often a missing `END` before a subroutine. |
| `DIVISION BY ZERO`, `OVERFLOW` | |
| `FILE NOT FOUND`, `MISSING FILE NAME` | With `LOAD` and `SAVE` on BE-6502-SD. |
| `DEVICE NOT PRESENT` | `LOAD` or `SAVE` on BE-6502-SER, which has nothing to save to. |

`?REDO FROM START` after an `INPUT` means that it wants a number: type it again.

## What is different from a Commodore 64

* **Control-C is the STOP key,** and it stops an `INPUT` as well.
* **There is no clock:** `TI` and `TI$` never change. Use a `FOR` loop to wait.
* **`WAIT` can wait for ever,** and Control-C does not stop it. Resetting the machine does, but loses the program.
* There are no colours, sprites, sound or cursor codes, so a listing that uses `POKE 53280`, `CHR$(147)` and the like does not do what it does there.
* A line has up to 80 characters; the rest is cut off.
