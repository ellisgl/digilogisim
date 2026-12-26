; The EGL80's ROM: it makes the picture, reads the keyboard, and runs a
; small BASIC. build.py assembles it into rom.bin, with the characters'
; patterns from font.txt at CHARS.
;
; The BASIC, whose numbers are whole, from -32768 to 32767:
;
;   PRINT "A";B,C   ; goes on at once, a comma at the next eighth column
;   PRINT AT R,C;   goes to a place; CHR(N) prints a character's code
;   INPUT "NAME";A  LET A=1 (LET can be left out)     POKE A,V
;   IF A=1 THEN ..  GOTO N   GOSUB N   RETURN         STOP   REM ..
;   FOR I=1 TO 9 STEP 2   NEXT I                      CLS
;   RUN  LIST  LIST N  NEW  EDIT N  DEMO N
;   SAVE "NAME"  LOAD "NAME"   LOAD takes the next one; SPACE stops either
;   + - * / %  = < > <= >= <>  AND OR NOT  ( )
;   RND(N) from 1 to N   ABS(N)   PEEK(A)   KEY the key held   MEM free
;   A "X" in a sum is that character's code, as in IF KEY="X"
;
; ---- Memory ---------------------------------------------------------------
;
;   0000  ROM
;   4000  variables, the line typed, and the picture's text, which grows
;         up; then free memory; then the stack, which grows down from
;   PROG  the program, up against the top of memory
;
; So the picture never moves, whatever happens to the program.

ptop    EQU 0x4000      ; the 255 after the program, memory's last byte
prog    EQU 0x4002      ; the program's first line
dend    EQU 0x4004      ; the end of the picture's text
curp    EQU 0x4006      ; where the next character goes in it,
row     EQU 0x4008      ; and on the screen
col     EQU 0x4009
curl    EQU 0x400a      ; the line that runs, or 0 for one just typed
phase   EQU 0x400c      ; bit 0: the picture is next, or was last
last    EQU 0x400d      ; the key down when last looked at, or 255
stick   EQU 0x400e      ; SHIFT has been tapped, for the next key
kin     EQU 0x400f      ; the place in KQ of the last key typed
kheld   EQU 0x4010      ; the key down
brk     EQU 0x4011      ; BREAK has been typed
seed    EQU 0x4012
frames  EQU 0x4014
keys    EQU 0x4016      ; the keyboard's eight groups of five
sink    EQU 0x401e      ; where printing goes, or 0 for the screen
lastc   EQU 0x4020      ; the last character printed
avars   EQU 0x4022      ; A to Z
buf     EQU 0x4056      ; the line typed: 64 characters and a 0
num     EQU 0x4098
optr    EQU 0x409a
insp    EQU 0x409c      ; the stack to go back to if an INPUT is wrong
fvar    EQU 0x409e
flim    EQU 0x40a0
fstep   EQU 0x40a2
demop   EQU 0x40a4      ; the demonstration being typed in, or 0
kout    EQU 0x40a6      ; the place in KQ of the last key taken
kbrk    EQU 0x40a7      ; KIN when BREAK was typed
kq      EQU 0x40a8      ; the keys typed: 16, round and round
tname   EQU 0x40b8      ; the name of the program on the tape, and a 0
dfile   EQU 0x40c4      ; the picture's text

; The text of the picture is 24 rows, each of up to 32 characters and an
; EOR, with one EOR more after them. The processor runs it, 0x8000 higher.
; The circuit gives it a NOP for each character and draws that; bit 6
; makes a byte an instruction instead, and EOR is a HALT.
eor     EQU 0x76
linelen EQU 64

chars   EQU 0x1e00

keyport EQU 0xfe        ; in: the keys of the row chosen by A8 to A12, and
                        ; in bit 7 the sound from the tape
control EQU 0xfe        ; out: bit 0 NMIs on, bit 1 the vertical sync, bit 2
                        ; the sound for the tape, bit 3 its motor
wait    EQU 0xfd        ; in: waits for a set place in the scan line

top     EQU 63          ; lines from the vertical sync to the picture
bottom  EQU 53          ; and from the picture to the sync

; ---- Picture ----------------------------------------------------------------

        org 0
        di
        jp start

; An interrupt comes at the end of a line of characters: R has counted
; them, and its bit 6 has fallen. BC has the character rows left and the
; lines left in this one, HL the row.
        org 0x38
        pop de                  ; where the next row starts
        dec c
        jr z,nextrow
line:   in a,(wait)             ; the picture's lines all start here,
        nop
        ld a,0x5e
        ld r,a                  ; 34 opcodes before the interrupt:
        ei                      ; this,
        jp (hl)                 ; this, and 32 characters
nextrow: ld c,8
        ex de,hl
        djnz line
        jp shown

; An NMI comes with each scan line while there is no picture. The other A
; counts them down.
        org 0x66
        ex af,af'
        dec a
        jr z,turn
        ex af,af'
        ret

turn:   push hl
        push de
        push bc
        xor a
        out (control),a
        ld hl,phase
        ld a,(hl)
        xor 1
        ld (hl),a
        jr z,sync
        ld hl,dfile+0x8000
        ld bc,24*256+8
        jp line
shown:  in a,(wait)
        ld a,bottom
        ex af,af'
        push af
        ld a,1
        out (control),a
        pop af
        pop bc
        pop de
        pop hl
        ret

; The vertical sync: three lines, in which the keyboard is read.
sync:   ld a,2
        out (control),a
        ld hl,keys
        ld de,krows
        ld b,8
scan:   ld a,(de)
        in a,(keyport)
        cpl
        and 31
        ld (hl),a
        inc hl
        inc de
        djnz scan
        ld hl,(frames)
        inc hl
        ld (frames),hl
        in a,(wait)
        ld a,top
        ex af,af'
        push af
        ld a,1
        out (control),a
        call decode
        pop af
        pop bc
        pop de
        pop hl
        ret

krows:  db 0x0e,0x0d,0x0b,0x07,0x1e,0x1d,0x1b,0x17

; ---- Keyboard ---------------------------------------------------------------

shkey   EQU 15          ; SHIFT's place in the tables

plain:  db "12345QWERTASDFG",0,"ZXCV"
        db "67890YUIOPHJKL",13,"BNM",8,32
shifted: db "!",34,"#$%^_[]",92,"@",0,0,0,0,0,0,0,0,0
        db "&'()=-+*/",34,":;<>",13,"?,.",8,3

; What the keys say. A key goes into the queue as it goes down, to wait there
; until the program wants it. BREAK does not wait: it sets BRK, and the keys
; before it are forgotten. A tap of SHIFT alone is for the next key, as the
; pointer can hold only one.
decode: ld hl,keys+3
        ld e,(hl)               ; bit 0 is SHIFT
        res 0,(hl)
        ld hl,keys
        ld bc,8*256+0
dgroup: ld a,(hl)
        or a
        jr nz,dkey
        inc hl
        ld a,c
        add a,5
        ld c,a
        djnz dgroup
        xor a
        ld (kheld),a
        ld hl,last
        bit 0,e
        jr nz,dshift
        ld (hl),255
        ret
dshift: ld a,shkey
        cp (hl)
        ret z
        ld (hl),a
        ld hl,stick
        ld a,(hl)
        xor 1
        ld (hl),a
        ret
dkey:   rrca
        jr c,dfound
        inc c
        jr dkey
dfound: ld hl,last
        ld a,(hl)
        cp c
        ret z                   ; the same key still
        ld (hl),c
        ld hl,stick
        ld a,(hl)
        or e
        ld (hl),0
        ld hl,plain
        rrca
        jr nc,dcode
        ld hl,shifted
dcode:  ld b,0
        add hl,bc
        ld a,(hl)
        ld (kheld),a
        ld c,a
        ld hl,kin
        cp 3
        jr z,dbreak
        ld a,(hl)
        inc a
        and 15
        ld b,a
        ld a,(kout)
        cp b
        ret z                   ; the queue is full
        ld a,kq&255
        add a,b
        ld l,a
        ld (hl),c
        ld a,b
        ld (kin),a
        ret
dbreak: ld (brk),a
        ld a,(hl)
        ld (kbrk),a
        ret

; ---- Start ------------------------------------------------------------------

start:  ld a,chars/256
        ld i,a
        im 1
        ld sp,0x4400
        ld hl,0x4000            ; 1K of memory is there again at 4400
        ld (hl),0
        ld a,1
        ld (0x4400),a
        ld a,(hl)
        or a
        ld de,0x4400
        jr nz,sized
        ld d,0x80
sized:  ld b,dfile-0x4000
clear:  ld (hl),0
        inc hl
        djnz clear
        ex de,hl
        dec hl
        ld (hl),255
        ld (ptop),hl
        ld (prog),hl
        ld sp,hl
        call cls
        ld a,255
        ld (last),a
        ld a,1
        ld (phase),a
        ld a,20
        ex af,af'
        ld a,1
        out (control),a
        ld hl,hello
        call puts
        call free
        call putn
        ld hl,bytes
        call puts
        jr ready

; ---- The command line -------------------------------------------------------

ready:  call freshl
        ld hl,rdymsg
        call puts
main:   ld hl,(prog)
        ld sp,hl
        ld hl,0
        push hl                 ; no FOR and no GOSUB
        ld (curl),hl
        ld (sink),hl
        ld (insp),hl
        ld hl,(demop)
        ld a,h
        or a
        jr nz,demol
        ld b,0
typed:  call getl
enter:  ld de,buf
        call spaces
        cp '0'
        jr c,direct
        cp '9'+1
        jr nc,direct
        call number
        push hl
        call crunch
        pop hl
        jr store
direct: call crunch
        ld de,buf
        ld a,(de)
        or a
        jr z,main
        jp stmt

; A line of the demonstration, as if it were typed.
demol:  ld de,buf
        ld a,(hl)
        or a
        jr nz,demo1
        ld (demop+1),a
        jr ready
demo1:  ld a,(hl)
        ld (de),a
        inc hl
        inc de
        or a
        jr nz,demo1
        ld (demop),hl
        jr enter

; Puts the line in BUF in the program as line HL, or takes line HL out if
; there is nothing in it. A line is its number, high byte first, the
; length of the rest, the rest, and a 0.
store:  ld a,h
        or l
        jp z,range
        ld de,10000
        or a
        sbc hl,de
        jp nc,range
        add hl,de
        call find
        jr nz,snew
        push hl                 ; out with the old one:
        call nextl
        pop de                  ; from DE to HL, and what is before it
        push hl                 ; moves up
        ld hl,(prog)
        ex de,hl
        or a
        sbc hl,de               ; that many bytes
        ld b,h
        ld c,l
        add hl,de
        pop de
        ld a,b
        or c
        jr z,sfirst
        dec hl
        dec de
        lddr
        inc de
sfirst: ld (prog),de
        ld hl,(num)
        call find
snew:   ld a,(buf)
        or a
        jp z,main
        push hl                 ; the new line goes before this one
        ld hl,buf
        ld bc,0
        xor a
        cpir                    ; A - BC is its length with the 0
        ld a,c
        neg
        ld (fvar),a
        add a,3
        ld c,a
        ld b,0
        pop de                  ; what is before it moves down
        ld hl,(prog)
        push hl
        or a
        sbc hl,bc
        push hl                 ; the program's new start
        push de
        ld de,(dend)
        or a
        sbc hl,de
        jp c,nomem
        ld de,100
        sbc hl,de
        jp c,nomem
        pop hl
        pop de
        pop bc                  ; the old start
        ld (prog),de
        ex de,hl
        ld sp,hl                ; the stack stays below it
        ex de,hl
        or a
        sbc hl,bc
        push bc
        ld b,h
        ld c,l
        pop hl
        ld a,b
        or c
        jr z,slast
        ldir
slast:  ld hl,(num)
        ex de,hl
        ld (hl),d
        inc hl
        ld (hl),e
        inc hl
        ld a,(fvar)
        ld (hl),a
        inc hl
        ex de,hl
        ld hl,buf
        ld c,a
        ld b,0
        ldir
        jp main

; The first line whose number is HL or more: its address in HL, Z if the
; number is HL.
find:   push de
        ld (num),hl
        ld hl,(prog)
find1:  ld a,(hl)
        cp 255
        jr z,fnone
        push hl
        inc hl
        ld l,(hl)
        ld h,a
        ld de,(num)
        or a
        sbc hl,de
        pop hl
        jr nc,fdone
        call nextl
        jr find1
fnone:  or a
fdone:  pop de
        ret

; The line after the one at HL.
nextl:  push de
        inc hl
        inc hl
        ld e,(hl)
        ld d,0
        add hl,de
        inc hl
        pop de
        ret

; Turns the text at DE into a line in BUF: a byte for each word, and no
; spaces but those in quotes and after REM.
crunch: ld hl,buf
cnext:  ld a,(de)
        or a
        jr z,cend
        cp ' '
        jr z,cskip
        cp 34
        jr z,cquote
        cp '?'
        jr nz,cword
        ld a,tprint
cput:   ld (hl),a
        inc hl
cskip:  inc de
        jr cnext
cquote: ld (hl),a
        inc hl
        inc de
        ld a,(de)
        or a
        jr z,cend
        cp 34
        jr nz,cquote
        jr cput
cword:  cp 'A'
        jr c,cput
        push hl
        ld hl,words
        ld c,0x80
ctry:   push de
cmatch: ld a,(de)
        ld b,(hl)
        res 7,b
        cp b
        jr nz,cmiss
        inc de
        bit 7,(hl)
        inc hl
        jr z,cmatch
        pop hl
        pop hl
        ld (hl),c
        inc hl
        ld a,c
        cp trem
        jr nz,cnext
        call spaces
crem:   ld a,(de)
        ld (hl),a
        or a
        ret z
        inc hl
        inc de
        jr crem
cmiss:  pop de
cmiss1: bit 7,(hl)
        inc hl
        jr z,cmiss1
        inc c
        ld a,(hl)
        or a
        jr nz,ctry
        pop hl
        ld a,(de)
        jr cput
cend:   ld (hl),0
        ret

; Passes over spaces: the character after them.
spaces: ld a,(de)
        cp ' '
        ret nz
        inc de
        jr spaces

; ---- The line editor --------------------------------------------------------

; Lets a line be typed after the B characters already in BUF.
getl:   ld a,b
        add a,buf&255
        ld e,a
        ld d,buf/256
gcur:   ld a,(stick)            ; the cursor, an S after SHIFT
        ld c,a
        or a
        ld a,' '+0x80
        jr z,gshow
        ld a,'S'+0x80
gshow:  call putc
gwait:  ld a,(stick)
        cp c
        jr nz,gmoved
        ld a,(brk)
        or a
        jr nz,gmoved
        ld a,(kin)
        ld hl,kout
        cp (hl)
        jr z,gwait
gmoved: call rubout
        ld a,(brk)
        or a
        jp nz,broken
        ld a,(kin)
        ld hl,kout
        cp (hl)
        jr z,gcur               ; only SHIFT has been tapped
        ld a,(hl)
        inc a
        and 15
        push af
        add a,kq&255
        ld l,a
        ld c,(hl)
        pop af
        ld (kout),a
        ld hl,(seed)            ; when keys are typed is chance
        ld a,(frames)
        add a,l
        ld l,a
        ld (seed),hl
        ld a,c
        cp 13
        jr z,gend
        cp 8
        jr z,gdel
        ld a,b
        cp linelen
        jr z,gcur
        ld a,c
        ld (de),a
        inc de
        inc b
        call putc
        jr gcur
gdel:   ld a,b
        or a
        jr z,gcur
        dec b
        dec de
        call rubout
        jr gcur
gend:   xor a
        ld (de),a
        jp crlf

; ---- Printing ---------------------------------------------------------------

cls:    ld hl,dfile
        ld (curp),hl
        ld b,25
cls1:   ld (hl),eor
        inc hl
        djnz cls1
        ld (dend),hl
        ld h,b
        ld l,b
        ld (row),hl
        ret

; Starts a new row, unless this one is empty.
freshl: ld a,(col)
        or a
        ret z
crlf:   ld a,13

; Prints A. Every register is kept.
putc:   push hl
        push de
        push bc
        push af
        ld (lastc),a
        ld e,a
        ld hl,(sink)
        ld a,h
        or a
        jr z,pscr
        ld a,l
        cp (buf+linelen)&255
        jr nc,pend
        ld (hl),e
        inc hl
        ld (sink),hl
        jr pend
pscr:   ld a,e
        cp 13
        jr nz,pchar
        call newrow
        jr pend
pchar:  ld a,(col)
        cp 32
        jr nz,pfits
        push de
        call newrow
        pop de
pfits:  ld hl,(curp)
        ld a,(hl)
        cp eor
        call z,insert
        ld a,e
        sub 32
        and 0xbf                ; never an instruction
        ld (hl),a
        inc hl
        ld (curp),hl
        ld hl,col
        inc (hl)
pend:   pop af
        pop bc
        pop de
        pop hl
        ret

; Makes room for a character at HL. BC is lost.
insert: push de
        push hl
        ld hl,(dend)
        ld de,80
        add hl,de
        sbc hl,sp
        jp nc,nomem
        pop de
        push de
        ld hl,(dend)
        push hl
        or a
        sbc hl,de
        ld b,h
        ld c,l
        pop hl
        ld d,h
        ld e,l
        dec hl
        lddr
        ld hl,(dend)
        inc hl
        ld (dend),hl
        pop hl
        pop de
        ret

; Goes to the next row, and rolls the picture up at the last.
newrow: ld hl,(curp)
        ld a,eor
newr1:  cp (hl)
        inc hl
        jr nz,newr1
        ld (curp),hl
        xor a
        ld (col),a
        ld a,(row)
        inc a
        cp 24
        jr z,scroll
        ld (row),a
        ret
scroll: ld hl,dfile
        ld a,eor
        ld bc,0
        cpir
        push hl
        ex de,hl
        ld hl,(dend)
        or a
        sbc hl,de
        ld b,h
        ld c,l
        pop hl
        ld de,dfile
        ldir
        ex de,hl
        ld (hl),eor
        inc hl
        ld (dend),hl
        dec hl
        dec hl
        ld (curp),hl
        ret

; Takes back the last character printed. BC and DE are kept.
rubout: push bc
        push de
        ld hl,(curp)
        ld a,(col)
        or a
        jr nz,rub1
        ld a,(row)
        dec a
        ld (row),a
        dec hl                  ; the end of the row before
        ld a,32
rub1:   dec a
        ld (col),a
        dec hl
        ld (curp),hl
        ld d,h
        ld e,l
        inc hl
        push hl
        push de
        ex de,hl
        ld hl,(dend)
        or a
        sbc hl,de
        ld b,h
        ld c,l
        pop de
        pop hl
        ldir
        ld (dend),de
        pop de
        pop bc
        ret

; Goes to row C, column L.
at:     ld a,c
        cp 24
        jp nc,range
        ld a,l
        cp 32
        jp nc,range
        push de
        ld e,l
        ld a,c
        ld (row),a
        xor a
        ld (col),a
        ld hl,dfile
        inc c
        ld a,eor
at1:    dec c
        jr z,at3
at2:    cp (hl)
        inc hl
        jr nz,at2
        jr at1
at3:    ld (curp),hl
        inc e
at4:    dec e
        jr z,at6
        ld hl,(curp)
        ld a,(hl)
        cp eor
        jr z,at5
        inc hl
        ld (curp),hl
        ld hl,col
        inc (hl)
        jr at4
at5:    ld a,' '
        call putc
        jr at4
at6:    pop de
        ret

; Prints the text at HL, up to a 0.
puts:   ld a,(hl)
        or a
        ret z
        call putc
        inc hl
        jr puts

; Prints the number in HL. DE is kept.
putn:   bit 7,h
        jr z,putu
        ld a,'-'
        call putc
        call negate
putu:   push de
        ld bc,0                 ; no digits yet
        ld de,10000
        call digit
        ld de,1000
        call digit
        ld de,100
        call digit
        ld de,10
        call digit
        ld a,l
        add a,'0'
        call putc
        pop de
        ret
digit:  ld a,'0'-1
digit1: inc a
        or a
        sbc hl,de
        jr nc,digit1
        add hl,de
        cp '0'
        jr nz,digit2
        inc b                   ; no zeros in front
        dec b
        ret z
digit2: inc b
        jp putc

; ---- Errors -----------------------------------------------------------------

syntax: ld a,0
        jr error
range:  ld a,1
        jr error
divzero: ld a,2
        jr error
noline: ld a,3
        jr error
nofor:  ld a,4
        jr error
nosub:  ld a,5
        jr error
broken: xor a
        ld (brk),a
        ld a,(kbrk)             ; the keys typed before it are forgotten
        ld (kout),a
        ld a,6
        jr error
badtape: ld a,8
        jr error
nomem:  ld a,7
error:  ld c,a
        ld hl,0
        ld (sink),hl
        ld (demop),hl
        cp 3
        jr nc,fatal
        ld hl,(insp)            ; an INPUT asks again
        ld a,h
        or a
        jr z,fatal
        ld sp,hl
        jp inagain
fatal:  ld sp,(prog)
        push bc
        ld a,c
        cp 7
        call z,cls
        call freshl
        pop bc
        ld hl,errors
        inc c
err1:   dec c
        jr z,err3
        xor a
err2:   cp (hl)
        inc hl
        jr nz,err2
        jr err1
err3:   call puts
        ld hl,(curl)
        ld a,h
        or a
        jp z,ready
        push hl
        ld hl,inmsg
        call puts
        pop hl
        ld a,(hl)
        inc hl
        ld l,(hl)
        ld h,a
        call putn
        jp ready

; ---- Running ----------------------------------------------------------------
;
; DE is always the place in the text. FOR and GOSUB leave what they need
; on the stack, a word with a 1 or a 2 in its high byte on top.

runl:   ld a,(hl)
        cp 255
        jp z,ready
        ld (curl),hl
        inc hl
        inc hl
        inc hl
        ex de,hl
stmt:   ld a,(brk)
        or a
        jr nz,broken
        ld a,(de)
        or a
        jr z,endl
        inc de
        cp ':'
        jr z,stmt
        cp 0x80
        jr c,slet1
        sub 0x80
        cp (stend-stmts)/2
        jp nc,syntax
        add a,a
        ld c,a
        ld b,0
        ld hl,stmts
        add hl,bc
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        jp (hl)
endl:   ld hl,(curl)
        ld a,h
        or a
        jp z,ready
        call nextl
        jr runl

stmts:  dw sprint,sinput,slet,sif,sgoto,sgosub,sreturn,sfor,snext,spoke
        dw endl,ready,scls,srun,slist,snew1,sedit,sdemo
        dw ssave,sload

; A statement is over: so must be its text.
stend:  ld a,(de)
        or a
        jr z,endl
        inc de
        cp ':'
        jr z,stmt
        jp syntax

; Z at the end of a statement.
ends:   ld a,(de)
        or a
        ret z
        cp ':'
        ret

; The next character must be the one after the call.
expect: ex (sp),hl
        ld a,(de)
        cp (hl)
        inc hl
        ex (sp),hl
        inc de
        ret z
        jp syntax

; The address of the variable named A.
var:    sub 'A'
        cp 26
        jp nc,syntax
        add a,a
        add a,avars&255
        ld l,a
        ld h,avars/256
        ret

slet1:  dec de
slet:   ld a,(de)
        inc de
        call var
        push hl
        call expect
        db '='
        call expr
keep:   ld b,h                  ; puts HL in the variable on the stack
        ld c,l
        pop hl
        ld (hl),c
        inc hl
        ld (hl),b
        jr stend

sprint: call ends
        jr z,prline
pritem: ld a,(de)
        cp 34
        jr z,prtext
        cp tchr
        jr z,prchr
        cp tat
        jr z,prat
        call expr
        push de
        call putn
        pop de
prnext: ld a,(de)
        cp ';'
        jr z,prgoes
        cp ','
        jr nz,prlast
prtab:  ld a,' '
        call putc
        ld a,(col)
        and 7
        jr nz,prtab
prgoes: inc de
        call ends
        jr nz,pritem
        jr stend
prlast: call ends
        jp nz,syntax
prline: call crlf
        jp stend
prtext: inc de
        call quoted
        jr prnext
prchr:  inc de
        call parens
        ld a,l
        cp 32                   ; not the codes that do things
        jp c,range
        call putc
        jr prnext
prat:   inc de
        call expr
        ld a,h
        or a
        jp nz,range
        push hl
        call expect
        db ','
        call expr
        ld a,h
        or a
        jp nz,range
        pop bc
        call at
        jr prnext

; Prints up to a double quote.
quoted: ld a,(de)
        or a
        ret z
        inc de
        cp 34
        ret z
        call putc
        jr quoted

sinput: ld hl,(curl)            ; the line typed is where it reads
        ld a,h
        or a
        jp z,syntax
        ld a,(de)
        cp 34
        jr nz,input1
        inc de
        call quoted
        call expect
        db ';'
input1: ld a,(de)
        inc de
        call var
        push hl
        push de
        ld hl,0
        add hl,sp
        ld (insp),hl
inagain: ld a,'?'
        call putc
        ld a,' '
        call putc
        ld b,0
        call getl
        ld de,buf
        call crunch
        ld de,buf
        call expr
        ld a,(de)
        or a
        jp nz,syntax
        ld (insp+1),a
        pop de
        jp keep

sif:    call expr
        ld a,h
        or l
        jp z,endl
        ld a,(de)
        cp tthen
        jr nz,sif1
        inc de
sif1:   ld a,(de)
        sub '0'
        cp 10
        jp nc,stmt

sgoto:  call expr
goto:   call find
        jp nz,noline
        jp runl

sgosub: call expr
        call room
        push de
        ld bc,(curl)
        push bc
        ld bc,0x0200
        push bc
        jr goto

sreturn: pop hl
        ld a,h
        cp 2
        jr z,return1
        cp 1
        jp nz,nosub
        pop hl                  ; a FOR left behind
        pop hl
        pop hl
        pop hl
        jr sreturn
return1: pop hl
        ld (curl),hl
        pop de
        jp stend

; Leaves, from the top: the variable and a 1, STEP, TO, the line, and the
; place in it.
sfor:   ld a,(de)
        inc de
        call var
        ld (fvar),hl
        call expect
        db '='
        call expr
        ld b,h
        ld c,l
        ld hl,(fvar)
        ld (hl),c
        inc hl
        ld (hl),b
        call expect
        db tto
        call expr
        ld (flim),hl
        ld hl,1
        ld a,(de)
        cp tstep
        jr nz,for1
        inc de
        call expr
for1:   ld (fstep),hl
        ld ix,0                 ; the same FOR again takes the place of
        add ix,sp               ; the old one and those in it
for2:   ld a,(ix+1)
        cp 1
        jr nz,for3
        ld a,(fvar)
        cp (ix+0)
        ld bc,10
        add ix,bc
        jr nz,for2
        ld sp,ix
for3:   call room
        push de
        ld hl,(curl)
        push hl
        ld hl,(flim)
        push hl
        ld hl,(fstep)
        push hl
        ld hl,(fvar)
        ld h,1
        push hl
        jp stend

snext:  ld c,0
        call ends
        jr z,next1
        inc de
        call var
        ld c,l
next1:  ld ix,0
        add ix,sp
        ld a,(ix+1)
        cp 1
        jp nz,nofor
        ld a,c
        or a
        jr z,next2
        cp (ix+0)
        jr z,next2
        ld hl,10                ; not this one: it is over
        add hl,sp
        ld sp,hl
        jr next1
next2:  ld l,(ix+0)
        ld h,avars/256
        ld c,(hl)
        inc hl
        ld b,(hl)
        push hl
        ld l,(ix+2)
        ld h,(ix+3)
        or a
        adc hl,bc
        ld b,h
        ld c,l
        pop hl
        jp pe,next4             ; past the end of the numbers
        ld (hl),b
        dec hl
        ld (hl),c
        push de
        ld h,b
        ld l,c
        ld e,(ix+4)
        ld d,(ix+5)
        bit 7,(ix+3)
        jr nz,next3
        ex de,hl
next3:  call compare
        pop de
        jr c,next4
        ld l,(ix+6)
        ld h,(ix+7)
        ld (curl),hl
        ld e,(ix+8)
        ld d,(ix+9)
        jp stend
next4:  ld hl,10
        add hl,sp
        ld sp,hl
        jp stend

spoke:  call expr
        push hl
        call expect
        db ','
        call expr
        ld a,l
        pop hl
        ld (hl),a
        jp stend

scls:   call cls
        jp stend

srun:   ld hl,0
        call ends
        call nz,expr
        ld sp,(prog)
        ld de,0
        push de
        call forget
        call find
        jp runl

snew1:  ld hl,(ptop)
        ld (prog),hl
        call forget
        jp ready

; Clears the variables. HL is kept.
forget: push hl
        ld hl,avars
        ld b,52
forget1: ld (hl),0
        inc hl
        djnz forget1
        pop hl
        ret

slist:  ld hl,0
        call ends
        call nz,expr
        call find
list1:  ld a,(hl)
        cp 255
        jp z,stend
        ld a,(brk)
        or a
        jp nz,broken
        call lines
        call crlf
        call nextl
        jr list1

sedit:  call expr
        call find
        jp nz,noline
        ld de,buf
        ld (sink),de
        call lines
        ld hl,(sink)
        ld (hl),0
        ld de,buf
        or a
        sbc hl,de
        ld b,l
        ld hl,0
        ld (sink),hl
        ld hl,(prog)
        ld sp,hl
        ld hl,0
        push hl
        ld (curl),hl
        ld hl,buf
        call puts
        jp typed

; Prints the line at HL as it was typed, more or less. HL and DE are kept.
lines:  push hl
        push de
        ld d,(hl)
        inc hl
        ld e,(hl)
        inc hl
        inc hl
        ex de,hl
        call putn
        ex de,hl
        ld a,' '
        call putc
lines1: ld a,(hl)
        inc hl
        or a
        jr z,lines9
        cp 0x80
        jr nc,lines2
        call putc
        jr lines1
lines2: push hl
        ld c,a
        ld hl,words
        sub 0x80
        ld b,a
        jr z,lines4
lines3: bit 7,(hl)
        inc hl
        jr z,lines3
        djnz lines3
lines4: ld a,c
        cp tnot                 ; functions have no spaces round them
        jr nc,lines5
        ld a,(lastc)
        cp ' '
        ld a,' '
        call nz,putc
lines5: ld a,(hl)
        and 0x7f
        call putc
        bit 7,(hl)
        inc hl
        jr z,lines5
        ld a,c
        cp tnot+1
        ld a,' '
        call c,putc
        pop hl
        jr lines1
lines9: pop de
        pop hl
        ret

; Types in demonstration N.
sdemo:  ld hl,1
        call ends
        call nz,expr
        ld a,h
        or a
        jp nz,range
        ld a,l
        dec a
        cp 3
        jp nc,range
        add a,a
        ld c,a
        ld b,0
        ld hl,demos
        add hl,bc
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        ld (demop),hl
        ld hl,(ptop)
        ld (prog),hl
        jp main

; ---- The tape ---------------------------------------------------------------
;
; A bit is one cycle of sound: 250 us for a 0, 500 us for a 1. A program is
;
;   1000 ones, a zero, the byte E8, its name, and a 0
;   200 ones, a zero, its length, its lines, and the sum of all those bytes
;
; The second row of ones gives LOAD the time to print the name. There is no
; picture meanwhile: the processor has its hands full. Without NMIs the
; count of the picture's lines stands still, and goes on from there.

space   EQU 0x17                ; the row of keys with SPACE, in bit 4
magic   EQU 0xe8

ssave:  call named
        push de
        push hl
        call tapeon
        ld hl,1000
        call ones
        ld a,magic
        call wbyte
        pop hl
        ld a,h
        or a
        jr z,save2
save1:  ld a,(hl)
        cp 34
        jr z,save2
        inc hl
        call wbyte
        jr save1
save2:  xor a
        call wbyte
        ld hl,200
        call ones
        ld hl,(ptop)            ; how long the program is
        ld bc,(prog)
        or a
        sbc hl,bc
        ld a,l
        push hl
        call wbyte
        pop hl
        ld a,h
        call wbyte
        ld a,l
        add a,h
        ld d,a                  ; the sum
        ld hl,(prog)
save3:  ld a,(ptop)
        cp l
        jr nz,save4
        ld a,(ptop+1)
        cp h
        jr z,save5
save4:  ld a,(hl)
        inc hl
        push af
        add a,d
        ld d,a
        pop af
        call wbyte
        ld a,space
        in a,(keyport)
        bit 4,a
        jp z,tbreak
        jr save3
save5:  ld a,d
        call wbyte
        or a                    ; an end to the last cycle
        call wcyc
        call tapeoff
        pop de
        jp stend

sload:  call named
        push hl
        call tapeon
load1:  call sync1              ; the next program's name
        call rbyte
        ld a,c
        cp magic
        jr nz,load1
        ld hl,tname
load2:  call rbyte
        ld (hl),c
        inc hl
        ld a,c
        or a
        jr z,load3
        ld a,l
        cp (tname+12)&255
        jr nz,load2
        jr load1
load3:  ld hl,tname
        call puts
        call crlf
        pop hl                  ; is it the one?
        push hl
        ld a,h
        or a
        jr z,load5
        ld de,tname
load4:  ld a,(de)
        inc de
        ld b,(hl)
        inc hl
        cp b
        jr z,load4
        or a                    ; its end, and that of the one asked for
        jr nz,load1
        ld a,b
        cp 34
        jr nz,load1
load5:  call sync1
        call rbyte
        ld e,c
        call rbyte
        ld d,c
        ld hl,(ptop)            ; where it is to start
        or a
        sbc hl,de
        jr c,load9
        push de
        push hl
        ld bc,(dend)
        or a
        sbc hl,bc
        jr c,load9
        ld bc,150
        sbc hl,bc
        jr c,load9
        ld hl,(ptop)            ; from here on, the old one is gone
        ld (prog),hl
        ld hl,0
        ld (curl),hl
        pop hl
        pop de
        ld sp,hl
        push hl
        ld a,e
        add a,d
        ld d,a
load6:  ld a,(ptop)
        cp l
        jr nz,load7
        ld a,(ptop+1)
        cp h
        jr z,load8
load7:  call rbyte
        ld (hl),c
        inc hl
        ld a,c
        add a,d
        ld d,a
        jr load6
load8:  call rbyte
        call tapeoff
        ld a,c
        cp d
        jp nz,badtape
        pop hl
        ld (prog),hl
        jp ready
load9:  call tapeoff
        jp nomem

; The name after SAVE or LOAD: HL is where it is, or 0 without one.
named:  ld hl,0
        call ends
        ret z
        call expect
        db 34
        ld h,d
        ld l,e
        ld b,12
named1: ld a,(de)
        inc de
        cp 34
        jr z,named2
        or a
        jp z,syntax
        djnz named1
        jp syntax               ; longer than 11
named2: call ends
        ret z
        jp syntax

tapeon: ld a,8
        out (control),a
        ret
tapeoff: ld a,1
        out (control),a
        ret

; SPACE stops it, once it is let go.
tbreak: ld a,space
        in a,(keyport)
        bit 4,a
        jr z,tbreak
        call tapeoff
        ld a,6
        jp error

; Writes HL ones, then a zero.
ones:   scf
        call wcyc
        dec hl
        ld a,h
        or l
        jr nz,ones
        jr wcyc                 ; carry is clear

; Writes byte A. D and HL are kept.
wbyte:  ld e,a
        scf                     ; comes out last, and ends it
        rl e
wbyte1: call wcyc
        sla e
        jr nz,wbyte1
        ret

; Writes a cycle, a long one if carry is set.
wcyc:   ld a,34
        jr nc,wcyc1
        ld a,73
wcyc1:  ld b,a
        ld c,a
        ld a,12
        out (control),a
wcyc2:  djnz wcyc2
        ld b,c
        ld a,8
        out (control),a
wcyc3:  djnz wcyc3
        ret

; Waits for 64 ones and the zero after them.
sync1:  ld c,64
sync2:  call rcyc
        jr nc,sync1
        dec c
        jr nz,sync2
sync3:  call rcyc
        jr c,sync3
        inc b                   ; silence is no zero
        dec b
        jr z,sync1
        ret

; Reads a byte to C. DE and HL are kept.
rbyte:  ld c,1                  ; comes out when it is full
rbyte1: call rcyc
        inc b                   ; 0 if there was silence; carry is kept
        dec b
        jr z,rbad
        rl c
        jr nc,rbyte1
        ret
rbad:   call tapeoff
        jp badtape

; Reads a cycle, from one rise of the sound to the next: carry is set if it
; is a long one. B is how long, in 15 us, or 0 for silence. C, DE and HL
; are kept.
rcyc:   ld b,0
rcyc1:  ld a,space
        in a,(keyport)
        inc b
        ret z
        bit 4,a
        jr z,tbreak
        rla
        jr c,rcyc1
rcyc2:  ld a,space
        in a,(keyport)
        inc b
        ret z
        bit 4,a
        jr z,tbreak
        rla
        jr nc,rcyc2
        ld a,22
        cp b
        ret

; ---- Expressions ------------------------------------------------------------

; An error unless there is room for a little more on the stack.
room:   push hl
        push bc
        ld hl,(dend)
        ld bc,80
        add hl,bc
        sbc hl,sp
        pop bc
        pop hl
        ret c
        jp nomem

; The value of the expression at DE, in HL.
expr:   ld b,0
; The same, up to an operator that binds no tighter than B.
expr0:  call room
        push bc
        call operand
        pop bc
expr1:  ld (optr),de
        call operator
        or a
        jr z,expr2
        cp b
        jr z,expr2
        jr nc,expr3
expr2:  ld de,(optr)
        ret
expr3:  push hl
        push bc
        ld b,a
        call expr0
        pop bc
        ex (sp),hl
        ex de,hl
        ex (sp),hl              ; the text on the stack, DE the first,
        ex de,hl                ; and now HL the first and DE the second
        push bc
        call apply
        pop bc
        pop de
        jr expr1

; The operator at DE: its number in C and how tightly it binds in A, or 0.
operator: ld a,(de)
        inc de
        ld c,0
        cp tor
        jr z,binds1
        inc c
        cp tand
        jr z,binds2
        inc c
        cp '='
        jr z,binds3
        inc c
        cp '<'
        jr z,less
        inc c
        cp '>'
        jr z,more
        ld c,8
        cp '+'
        jr z,binds4
        inc c
        cp '-'
        jr z,binds4
        inc c
        cp '*'
        jr z,binds5
        inc c
        cp '/'
        jr z,binds5
        inc c
        cp '%'
        jr z,binds5
        xor a
        ret
less:   ld a,(de)
        cp '>'
        jr nz,more
        ld c,7
        inc de
        jr binds3
more:   ld a,(de)
        cp '='
        jr nz,binds3
        inc c
        inc c
        inc de
binds3: ld a,3
        ret
binds1: ld a,1
        ret
binds2: ld a,2
        ret
binds4: ld a,4
        ret
binds5: ld a,5
        ret

; Does operator C to HL and DE.
apply:  ld b,0
        push hl
        ld hl,opers
        add hl,bc
        add hl,bc
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        ex (sp),hl
        ret

opers:  dw oor,oand,oeq,olt,ogt,ole,oge,one,oadd,osub,omul,odiv,omod

oor:    ld a,h
        or d
        ld h,a
        ld a,l
        or e
        ld l,a
        ret
oand:   ld a,h
        and d
        ld h,a
        ld a,l
        and e
        ld l,a
        ret
oeq:    call compare
        jr z,true
        jr false
one:    call compare
        jr z,false
        jr true
olt:    call compare
        jr c,true
        jr false
oge:    call compare
        jr c,false
        jr true
ogt:    ex de,hl
        jr olt
ole:    ex de,hl
        jr oge
true:   ld hl,-1
        ret
false:  ld hl,0
        ret

; Z if HL is DE, C if it is less.
compare: or a
        sbc hl,de
        ret z
        ld a,h
        jp po,compar1
        cpl
compar1: rla
        ret

oadd:   or a
        adc hl,de
        ret po
        jp range
osub:   or a
        sbc hl,de
        ret po
        jp range

; Makes HL and DE positive; A's bit 7 says if one of them was not.
signs:  ld a,h
        xor d
        ex de,hl
        call absol
        ex de,hl
absol:  bit 7,h
        ret z
negate: push af
        xor a
        sub l
        ld l,a
        sbc a,a
        sub h
        ld h,a
        pop af
        ret

omul:   call signs
        push af
        ld b,h
        ld c,l
        ld hl,0
        ld a,16
omul1:  add hl,hl               ; DE and HL are one number of 32 bits
        rl e
        rl d
        jr nc,omul2
        add hl,bc
        jr nc,omul2
        inc de
omul2:  dec a
        jr nz,omul1
        ld a,d
        or e
        jp nz,range
        bit 7,h
        jp nz,range
signed: pop af                  ; the sign to give HL
        rla
        ret nc
        jp negate

odiv:   call divide
        push af
        ld h,b
        ld l,c
        jr signed
; What is left over has the first number's sign.
omod:   ld a,h
        push af
        call divide
        jr signed

; HL / DE in BC, what is left over in HL, the sign in A.
divide: ld a,d
        or e
        jp z,divzero
        call signs
        push af
        ld b,h
        ld c,l
        ld hl,0
        ld a,16
divide1: sla c
        rl b
        adc hl,hl
        sbc hl,de
        jr nc,divide2
        add hl,de
        jr divide3
divide2: inc c
divide3: dec a
        jr nz,divide1
        pop af
        ret

; A number, a variable, a function, or an expression in parentheses.
operand: ld a,(de)
        inc de
        cp '-'
        jr z,ominus
        cp '+'
        jr z,operand
        cp '('
        jr z,oparen
        cp 34
        jr z,ochar
        cp tnot
        jr z,onot
        cp trnd
        jp z,frnd
        cp tabs
        jr z,fabs
        cp tpeek
        jr z,fpeek
        cp tkey
        jr z,fkey
        cp tmem
        jr z,free
        cp 'A'
        jr nc,ovar
        dec de
        sub '0'
        cp 10
        jp nc,syntax

; The number at DE.
number: ld hl,0
number1: ld a,(de)
        sub '0'
        cp 10
        ret nc
        inc de
        push af
        ld a,h
        cp 13
        jp nc,range
        ld b,h
        ld c,l
        add hl,hl
        add hl,hl
        add hl,bc
        add hl,hl
        pop af
        ld c,a
        ld b,0
        add hl,bc
        bit 7,h
        jr z,number1
        jp range

ovar:   call var
        ld a,(hl)
        inc hl
        ld h,(hl)
        ld l,a
        ret
ominus: call operand
        jp negate
onot:   ld b,2                  ; it takes in a comparison
        call expr0
        ld a,h
        cpl
        ld h,a
        ld a,l
        cpl
        ld l,a
        ret
ochar:  ld a,(de)
        ld l,a
        ld h,0
        or a
        jp z,syntax
        inc de
        call expect
        db 34
        ret
parens: call expect
        db '('
oparen: call expr
        call expect
        db ')'
        ret

fabs:   call parens
        jp absol
fpeek:  call parens
        ld l,(hl)
        ld h,0
        ret
fkey:   ld a,(kheld)
        ld l,a
        ld h,0
        ret
free:   ld hl,0
        add hl,sp
        ld bc,(dend)
        or a
        sbc hl,bc
        ret

; 1 to N, by chance: the next of 65536 numbers, each once, its halves
; swapped as the low one changes least.
frnd:   call parens
        ld a,h
        or l
        jp z,range
        bit 7,h
        jp nz,range
        push de
        push hl
        ld hl,(seed)
        ld d,h
        ld e,l
        add hl,hl
        add hl,hl
        add hl,de
        ld a,h
        add a,e
        ld h,a
        ld de,12345
        add hl,de
        ld (seed),hl
        ld a,h
        ld h,l
        ld l,a
        res 7,h
        pop de
        call divide
        inc hl
        pop de
        ret

; ---- Words ------------------------------------------------------------------

; Each word's last letter has bit 7 up. Their bytes in a program count
; from 0x80, statements first.
words:  db "PRIN",'T'+128,"INPU",'T'+128,"LE",'T'+128,"I",'F'+128
        db "GOT",'O'+128,"GOSU",'B'+128,"RETUR",'N'+128,"FO",'R'+128
        db "NEX",'T'+128,"POK",'E'+128,"RE",'M'+128,"STO",'P'+128
        db "CL",'S'+128,"RU",'N'+128,"LIS",'T'+128,"NE",'W'+128
        db "EDI",'T'+128,"DEM",'O'+128
        db "SAV",'E'+128,"LOA",'D'+128
        db "THE",'N'+128,"T",'O'+128,"STE",'P'+128,"A",'T'+128
        db "AN",'D'+128,"O",'R'+128
        db "NO",'T'+128,"RN",'D'+128,"AB",'S'+128,"PEE",'K'+128
        db "KE",'Y'+128,"ME",'M'+128,"CH",'R'+128,0

tprint  EQU 0x80
trem    EQU 0x8a
tthen   EQU 0x94
tto     EQU 0x95
tstep   EQU 0x96
tat     EQU 0x97
tand    EQU 0x98
tor     EQU 0x99
tnot    EQU 0x9a
trnd    EQU 0x9b
tabs    EQU 0x9c
tpeek   EQU 0x9d
tkey    EQU 0x9e
tmem    EQU 0x9f
tchr    EQU 0xa0

hello:  db "EGL80 BASIC",13,0
bytes:  db " BYTES FREE",13,0
rdymsg: db "READY",13,0
inmsg:  db " IN ",0
errors: db "SYNTAX ERROR",0
        db "NUMBER TOO BIG",0
        db "DIVISION BY 0",0
        db "NO SUCH LINE",0
        db "NEXT WITHOUT FOR",0
        db "RETURN WITHOUT GOSUB",0
        db "BREAK",0
        db "OUT OF MEMORY",0
        db "TAPE ERROR",0

; ---- Demonstrations ---------------------------------------------------------

demos:  dw primes,guess,ball

primes: db "10 REM PRIME NUMBERS",0
        db "20 FOR N=2 TO 199",0
        db "30 LET D=2",0
        db "40 IF D*D>N THEN 80",0
        db "50 IF N%D=0 THEN 90",0
        db "60 LET D=D+1",0
        db "70 GOTO 40",0
        db "80 PRINT N;",34," ",34,";",0
        db "90 NEXT N",0
        db "100 PRINT",0,0

guess:  db "10 REM GUESS THE NUMBER",0
        db "20 LET N=RND(100)",0
        db "30 LET T=0",0
        db "40 PRINT ",34,"I HAVE A NUMBER FROM 1 TO 100.",34,0
        db "50 INPUT ",34,"YOUR GUESS",34,";G",0
        db "60 LET T=T+1",0
        db "70 IF G<N THEN PRINT ",34,"MORE.",34,0
        db "80 IF G>N THEN PRINT ",34,"LESS.",34,0
        db "90 IF G<>N THEN 50",0
        db "100 PRINT ",34,"YES! TRIES: ",34,";T",0,0

ball:   db "10 REM A BALL. BREAK STOPS IT.",0
        db "20 CLS",0
        db "30 LET X=RND(30)",0
        db "40 LET Y=RND(20)",0
        db "50 LET A=1",0
        db "60 LET B=1",0
        db "70 PRINT AT Y,X;",34,"O",34,";",0
        db "80 LET C=X:LET D=Y",0
        db "90 IF X+A<0 OR X+A>31 THEN A=-A",0
        db "100 IF Y+B<0 OR Y+B>22 THEN B=-B",0
        db "110 LET X=X+A:LET Y=Y+B",0
        db "120 PRINT AT D,C;",34,".",34,";",0
        db "130 GOTO 70",0,0
