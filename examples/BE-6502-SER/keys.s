; The keyboard of the BASIC in basic.bin: build.py assembles this into
; blank space in the ROM, and leads the routines it replaces here.
;
; The ones before kept a single key typed while a program ran, which only
; GET looked for, and GET then failed as they came back with the carry set,
; BASIC's sign of an error. INPUT did not look for Control-C.

        .setcpu "65C02"
        .org $F3B5

INDEV   = $13                   ; BASIC's input device
RCOL    = $01                   ; where the terminal's cursor is
FLAG    = $91                   ; 7F once Control-C or Escape is typed
NDX     = $C6                   ; how many keys wait in KEYD
CRSW    = $D0
KEYD    = $0277
QUEUE   = 10
DATA    = $5000                 ; the 6551
STATUS  = $5001
RESETSP = $A67A                 ; empties the stack; no CONT after it
INMSG   = $A469                 ; prints a message, the line, and READY
BREAKM  = $A381                 ; "BREAK"
STOPPED = $F064                 ; the end of STOP if it is to stop
POLL    = $F07A                 ; a key in A if one was typed, or 0
CLRSCR  = $F276

; Where build.py leads the old routines.
        jmp init                ; at F374, for jsr CLRSCR
        jmp stop                ; at F04E, for FFE1
        jmp getin               ; at F070, for FFE4
        jmp read                ; at F398, for the line editor

init:   stz NDX
        jmp CLRSCR

; Z if the program is to stop. Another key typed waits in the queue. X and
; Y are kept.
stop:   lda FLAG
        cmp #$7f
        beq @stop
        jsr POLL
        beq @on
        pha
        lda FLAG
        cmp #$7f
        beq @pull
        pla
        phx
        ldx NDX
        cpx #QUEUE
        bcs @full
        sta KEYD,x
        inc NDX
@full:  plx
@on:    lda #$ff
        rts
@pull:  pla
@stop:  jmp STOPPED

; GET: a key in A, or 0. Carry is clear, as nothing went wrong.
getin:  lda NDX
        bne take
        jsr POLL
        pha
        lda FLAG
        cmp #$7f
        beq @break
        pla
        clc
        rts
@break: pla                     ; the program stops at its next statement
        lda #0
        clc
        rts

; Takes the first key from the queue.
take:   phx
        lda KEYD
        pha
        ldx #0
@move:  lda KEYD+1,x
        sta KEYD,x
        inx
        cpx #QUEUE-1
        bne @move
        dec NDX
        pla
        plx
        ora #0
        clc
        rts

; Waits for a key, for the line editor. Control-C ends the program, or
; drops the line typed if there is none.
read:   lda NDX
        bne take
        lda #$08
@wait:  bit STATUS
        beq @wait
        lda DATA
        cmp #$03
        beq @break
        rts
@break: sty RCOL
        stz CRSW
        stz INDEV
        jsr RESETSP
        lda #<BREAKM
        ldy #>BREAKM
        jmp INMSG
