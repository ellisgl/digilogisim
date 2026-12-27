; The boot ROM, at FF00: starts what is on the disk in drive A.
;
; It does what the MITS disk boot loader (DBL) does, so it starts any disk
; made for the Altair's 8-inch drives. The first tracks hold a program for
; address 0, 128 bytes in each sector: first those with even numbers, then
; the others. Bytes 1 and 2 of a sector say how long the program is.
;
; build.py assembles this into boot.bin.

DSTAT   EQU 08H         ; status, and which drive
DCTRL   EQU 09H         ; the sector, and what the drive is to do
DDATA   EQU 0AH
SIOCTL  EQU 10H         ; the terminal
SIODAT  EQU 11H

BUFFER  EQU 0FD00H      ; a sector: 137 bytes
STACK   EQU 0FF00H

        ORG 0FF00H
        LXI SP,STACK
        MVI A,3
        OUT SIOCTL      ; reset the terminal's 6850, then
        MVI A,15H
        OUT SIOCTL      ; 8 bits, no parity, 1 stop bit, clock / 16
WAIT:   MVI A,80H
        OUT DSTAT       ; let go of any drive,
        XRA A
        OUT DSTAT       ; and enable drive A
        XTHL
        XTHL            ; it takes a moment
        IN DSTAT
        INR A
        JZ WAIT         ; there is no disk in it

HOME:   IN DSTAT
        ANI 2
        JNZ HOME        ; the head may not move yet
        IN DSTAT
        ANI 40H
        JZ LOADED       ; it is on track 0
        MVI A,2
        OUT DCTRL       ; one track out
        JMP HOME

LOADED: MVI A,4
        OUT DCTRL       ; the head on the disk
        LXI D,0         ; where the next sector goes
        MVI B,0         ; and its number

SECTOR: MVI C,16        ; times to try
TRY:    DCR C
        JZ FAILED
        PUSH B
        LXI H,0         ; do not wait for it for ever
FIND:   DCX H
        MOV A,H
        ORA L
        JZ MISSED
        IN DCTRL
        RAR
        JC FIND         ; it is not the start of a sector
        ANI 1FH
        CMP B
        JNZ FIND
        LXI H,BUFFER
        LXI B,0C889H    ; B: time for the first byte. C: 137 bytes
FIRST:  IN DSTAT
        ORA A
        JP TAKE
        DCR B
        JNZ FIRST
MISSED: POP B
        JMP TRY
READ:   IN DSTAT        ; 61 cycles for each byte, which takes 64
        ORA A
        JM READ
TAKE:   IN DDATA
        MOV M,A
        INX H
        DCR C
        JNZ READ

        LXI H,BUFFER+3  ; copy it to its place, and add it up
        LXI B,8000H
        PUSH D
COPY:   MOV A,M
        STAX D
        ADD C
        MOV C,A
        INX H
        INX D
        DCR B
        JNZ COPY
        INX H
        MOV A,M         ; the sum it should have
        CMP C
        POP H           ; where it was to go
        POP B
        JZ GOOD
        XCHG
        JMP TRY

GOOD:   LHLD BUFFER+1   ; how long the program is
        DCX H
        MOV A,H
        CMP D
        JC 0            ; that was all of it
        INR B
        INR B
        MOV A,B
        CPI 32
        JC SECTOR       ; the next even or odd sector
        MVI B,1
        JZ SECTOR       ; the odd ones
        MVI B,0
MOVE:   IN DSTAT
        ANI 2
        JNZ MOVE
        MVI A,1
        OUT DCTRL       ; the next track
        JMP SECTOR

FAILED: LXI H,TEXT
PRINT:  IN SIOCTL
        ANI 2
        JZ PRINT
        MOV A,M
        ORA A
        JZ HALT
        OUT SIODAT
        INX H
        JMP PRINT
HALT:   MVI A,80H
        OUT DSTAT
        HLT
TEXT:   DB 13,10,"NO SYSTEM ON A",13,10,0
