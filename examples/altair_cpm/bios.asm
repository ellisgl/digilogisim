; The BIOS: what CP/M 2.2 needs to know about this Altair. It works the
; terminal and up to four floppy disk drives, and starts CP/M again after
; each program.
;
; Its disks are laid out as those of other CP/M 2.2 systems for the
; Altair's 8-inch drives are, and either reads the other's. A sector is
; 137 bytes, of which 128 are CP/M's:
;
;   Tracks 0 to 5             Tracks 6 to 76
;     0       track + 80H       0       track + 80H
;     1, 2    see boot.asm      1       sector * 17, modulo 32
;     3-130   data              4       sum of the data and 2, 3, 5 and 6
;     131     0FFH              7-134   data
;     132     sum of the data   135     0FFH
;
; build.py assembles this with the CCP at 0E000H, and puts it all on
; tracks 0 and 1 of the disk.
;
; From build.py: CCP, BIOS, and LENGTH, that of all that starts with it.

BDOS    EQU CCP+806H
NSYS    EQU 44          ; sectors of the CCP and BDOS

CDISK   EQU 4           ; the current drive, and user number
BUFF    EQU 80H

DSTAT   EQU 08H         ; status, and which drive
DCTRL   EQU 09H         ; the sector, and what the drive is to do
DDATA   EQU 0AH
SIOCTL  EQU 10H         ; the terminal
SIODAT  EQU 11H

DRIVES  EQU 4
TRIES   EQU 8           ; for each sector

        ORG BIOS
        JMP BOOT
WBOOTE: JMP WBOOT
        JMP CONST
        JMP CONIN
        JMP CONOUT
        JMP LIST
        JMP PUNCH
        JMP READER
        JMP HOME
        JMP SELDSK
        JMP SETTRK
        JMP SETSEC
        JMP SETDMA
        JMP READ
        JMP WRITE
        JMP LISTST
        JMP SECTRAN

; A table for each drive, as the BDOS wants them.

DPH:    DW XLT,0,0,0,DIRBUF,DPB,CHK0,ALL0
        DW XLT,0,0,0,DIRBUF,DPB,CHK0+16,ALL0+19
        DW XLT,0,0,0,DIRBUF,DPB,CHK0+32,ALL0+38
        DW XLT,0,0,0,DIRBUF,DPB,CHK0+48,ALL0+57
DPB:    DW 32           ; sectors on a track
        DB 4,15,0       ; blocks of 2K
        DW 149          ; the last block
        DW 63           ; and the last directory entry
        DB 0C0H,0       ; the directory is in blocks 0 and 1
        DW 16
        DW 2            ; the tracks CP/M is on
XLT:    DB 0,8,16,24,2,10,18,26,4,12,20,28,6,14,22,30
        DB 1,9,17,25,3,11,19,27,5,13,21,29,7,15,23,31

; ---- Starting --------------------------------------------------------

BOOT:   LXI SP,BUFF
        XRA A
        STA CDISK       ; drive A, user 0
        STA IOBYTE
        LXI H,VARS
        MVI C,VAREND-VARS
FORGET: MVI M,0FFH      ; no drive is enabled, and the heads anywhere
        INX H
        DCR C
        JNZ FORGET
        LXI H,HELLO
        CALL PRINT
        JMP GOCPM

; After a program, the CCP and BDOS may be gone: they are read again.

WBOOT:  LXI SP,BUFF
        XRA A
        STA DRIVE
        LXI H,CCP-128
        SHLD DMA        ; the sector before them says if this is CP/M
        XRA A
WLOAD:  STA COUNT       ; which of the sectors
        LXI H,TRACK
        MVI M,0
        CPI 32
        JC WODD
        INR M
WODD:   ANI 31
        RLC             ; the even ones, then the odd
        CPI 32
        JC WSET
        SUI 31
WSET:   STA PSECT
        CALL GET
        JNZ WASK
        LDA COUNT
        ORA A
        JNZ WNEXT
        LDA CCP-128+SIGN
        CPI 'D'
        JNZ WASK
        LDA CCP-127+SIGN
        CPI 'L'
        JNZ WASK
WNEXT:  LHLD DMA
        LXI D,128
        DAD D
        SHLD DMA
        LDA COUNT
        INR A
        CPI NSYS+1
        JC WLOAD

GOCPM:  LXI H,BUFF
        SHLD DMA
        MVI A,0C3H
        STA 0
        STA 5
        LXI H,WBOOTE
        SHLD 1
        LXI H,BDOS
        SHLD 6
        LDA CDISK
        MOV C,A
        JMP CCP

WASK:   LXI H,NOSYS     ; another disk is in drive A
        CALL PRINT
        CALL CONIN
        JMP WBOOT

SIGN    EQU 3           ; where build.py's start of the system says `DL`

HELLO:  DB 13,10,'63K CP/M 2.2 for the Altair 8800',13,10,0
NOSYS:  DB 13,10,'Put the CP/M disk in drive A, and press a key',0

PRINT:  MOV A,M
        ORA A
        RZ
        MOV C,A
        CALL CONOUT
        INX H
        JMP PRINT

; ---- The terminal ----------------------------------------------------

CONST:  IN SIOCTL
        ANI 1
        RZ
        MVI A,0FFH
        RET

CONIN:  LXI H,0         ; how long nothing was typed
CWAIT:  IN SIOCTL
        RRC
        JC CREAD
        DCX H
        MOV A,H
        ORA L
        JNZ CWAIT
        MVI A,80H       ; after a second, let go of the drive: that
        OUT DSTAT       ; lifts its head off the disk
        MVI A,0FFH
        STA ENABLED
        JMP CWAIT
CREAD:  IN SIODAT
        ANI 7FH
        RET

CONOUT: IN SIOCTL
        ANI 2
        JZ CONOUT
        MOV A,C
        OUT SIODAT
        RET

; There is no printer, punch or reader.

LISTST: XRA A
LIST:
PUNCH:  RET
READER: MVI A,1AH
        RET

; ---- Drives and sectors ----------------------------------------------

SELDSK: LXI H,0
        MOV A,C
        CPI DRIVES
        JNC NODISK
        STA DRIVE
        MOV A,E
        RRC
        JC SELOK        ; the BDOS knows this one
        PUSH B
        CALL ENABLE
        POP B
        LXI H,0
        JC NODISK
SELOK:  MOV L,C
        MVI H,0
        DAD H
        DAD H
        DAD H
        DAD H
        LXI D,DPH
        DAD D
        RET
NODISK: XRA A           ; so that CP/M does not start on it again
        STA CDISK
        RET

HOME:   LXI B,0
SETTRK: MOV A,C
        STA TRACK
        RET

SETSEC: MOV A,C
        STA PSECT
        RET

SETDMA: MOV H,B
        MOV L,C
        SHLD DMA
        RET

SECTRAN:LXI H,XLT
        DAD B
        MOV L,M
        MVI H,0
        RET

READ:   CALL PLACE
        CALL GET
        RZ
        MVI A,1
        RET

; The controller cannot tell that a disk is write-protected. So what is
; written to the directory (C is 1) is read back, and it cannot go
; unnoticed that a file was not written.

WRITE:  MOV A,C
        STA CHECK
        CALL PLACE
        CALL ENABLE
        JC BAD
        CALL SEEK
        CALL MAKE
        CALL PUT
        JC BAD
        LDA CHECK
        DCR A
        JNZ GOOD
        CALL FETCH
        JNZ BAD
        CALL WHERE      ; compare them
        XCHG
        LHLD DMA
        MVI C,128
SAME:   LDAX D
        CMP M
        JNZ BAD
        INX H
        INX D
        DCR C
        JNZ SAME
GOOD:   XRA A
        RET
BAD:    MVI A,1
        ORA A
        RET

; From CP/M's sector to the one on the disk: from track 6 on they are in
; another order, that of the sector times 17.

PLACE:  LDA TRACK
        CPI 6
        RC
        LDA PSECT
        CALL TIMES17
        STA PSECT
        RET

TIMES17:RRC
        JC ODD
        RLC
        RET
ODD:    RLC
        XRI 16
        RET

; Reads a sector to DMA. NZ if it cannot be read.

GET:    MVI A,TRIES
GETTRY: STA TRY
        CALL ENABLE
        JC BAD
        CALL SEEK
        CALL FETCH
        JZ DELIVER
        LDA TRY
        CPI TRIES/2
        JNZ GNEXT
        CALL LOST       ; find the track again, from track 0
GNEXT:  DCR A
        JNZ GETTRY
        JMP BAD
DELIVER:CALL WHERE
        XCHG
        LHLD DMA
        MVI C,128
DLOOP:  LDAX D
        MOV M,A
        INX H
        INX D
        DCR C
        JNZ DLOOP
        XRA A
        RET

; Reads the sector to BUFFER, once. NZ if it is not right.

FETCH:  CALL FIND
        JC BAD
        LXI H,BUFFER
        LXI B,0C889H    ; B: time for the first byte. C: 137 bytes
FIRST:  IN DSTAT
        ORA A
        JP TAKE
        DCR B
        JNZ FIRST
        JMP BAD         ; there is nothing: it is not formatted
FBYTE:  IN DSTAT        ; 61 cycles for each byte, which takes 64
        ORA A
        JM FBYTE
TAKE:   IN DDATA
        MOV M,A
        INX H
        DCR C
        JNZ FBYTE
        LDA TRACK
        ORI 80H
        LXI H,BUFFER
        CMP M
        RNZ             ; another track
        CALL SUM
        CMP M
        RET

; The sector in BUFFER, around the 128 bytes at DMA. In one go, to be in
; time for the next sector but one.

MAKE:   LXI H,BUFFER
        LDA TRACK
        MOV B,A
        ORI 80H
        MOV M,A
        INX H
        MOV A,B
        CPI 6
        JC MSYS
        LDA PSECT
        CALL TIMES17
        MOV M,A
        INX H
        CALL ZEROS      ; bytes 2 to 6
        JMP MDATA
MSYS:   MVI M,LENGTH AND 0FFH
        INX H
        MVI M,LENGTH/256
        INX H
MDATA:  XCHG
        LHLD DMA
        XCHG
        LXI B,80H       ; B: the sum. C: 128 bytes
MCOPY:  LDAX D
        MOV M,A
        ADD B
        MOV B,A
        INX H
        INX D
        DCR C
        JNZ MCOPY
        MVI M,0FFH
        INX H
        LDA TRACK
        CPI 6
        MOV A,B
        JC MSUM
        STA BUFFER+4
        JMP ZEROS
MSUM:   MOV M,A
        INX H
ZEROS:  XRA A
        MVI C,5
ZLOOP:  MOV M,A
        INX H
        DCR C
        JNZ ZLOOP
        RET

; HL is where the 128 bytes are in BUFFER.

WHERE:  LXI H,BUFFER+3
        LDA TRACK
        CPI 6
        RC
        LXI H,BUFFER+7
        RET

; A is the sum of the sector in BUFFER, and HL where it belongs.

SUM:    CALL WHERE
        LXI B,80H       ; B: the sum. C: 128 bytes
SLOOP:  MOV A,M
        ADD B
        MOV B,A
        INX H
        DCR C
        JNZ SLOOP
        INX H
        LDA TRACK
        CPI 6
        MOV A,B
        RC
        LXI H,BUFFER+2
        ADD M
        INX H
        ADD M
        INX H
        INX H
        ADD M
        INX H
        ADD M
        DCX H
        DCX H
        RET

; Writes BUFFER to the sector. CY if it never comes.

PUT:    LDA TRACK
        CPI 43
        MVI A,80H
        JC PCUR
        MVI A,0C0H      ; less current for the head on the inner tracks
PCUR:   STA PCMD
        CALL FIND
        RC
        LDA PCMD
        OUT DCTRL
        LXI H,BUFFER
        MVI C,138
PBYTE:  IN DSTAT        ; 61 cycles for each byte, which takes 64
        RRC
        JC PBYTE
        MOV A,M
        OUT DDATA
        INX H
        DCR C
        JNZ PBYTE

; Waits until the head may move, which is also when the last sector is
; written to its end. CY if the disk was taken out.

MOVES:  IN DSTAT
        CPI 0FFH
        STC
        RZ
        ANI 2
        JNZ MOVES
        RET

; Waits for the start of the sector. CY if it never comes.

FIND:   LDA PSECT
        RLC
        ORI 0C0H
        MOV C,A
        LXI H,0
FLOOP:  IN DCTRL        ; often enough: it is there for 30 us
        CMP C
        RZ
        DCX H
        MOV A,H
        ORA L
        JNZ FLOOP
        STC
        RET

; Enables the drive, with its head on the disk. CY if there is no disk.

ENABLE: LDA DRIVE
        MOV C,A
        LDA ENABLED
        CMP C
        JNZ ENEW
        IN DSTAT
        INR A
        JNZ ELOAD
        CALL LOST       ; the disk was changed
ENEW:   MVI A,80H
        OUT DSTAT
        MOV A,C
        OUT DSTAT
        STA ENABLED
        XTHL
        XTHL            ; it takes a moment
        IN DSTAT
        INR A
        JNZ ELOAD
        MVI A,0FFH
        STA ENABLED
        STC
        RET
ELOAD:  IN DSTAT
        ANI 4
        RZ              ; it is on the disk, or
        MVI A,4
        OUT DCTRL
        ORA A
        RET

; HL is where the track of the drive's head is kept, 0FFH if not known.

HEAD:   LDA DRIVE
        MOV E,A
        MVI D,0
        LXI H,HEADS
        DAD D
        RET

; It is not known. Leaves A as it is.

LOST:   PUSH PSW
        CALL HEAD
        MVI M,0FFH
        POP PSW
        RET

; Moves the head to TRACK.

SEEK:   CALL HEAD
        MOV A,M
        INR A
        JNZ SLOOK
SHOME:  CALL MOVES
        RC
        IN DSTAT
        ANI 40H
        JZ SZERO        ; it is on track 0
        MVI A,2
        OUT DCTRL
        JMP SHOME
SZERO:  MVI M,0
SLOOK:  LDA TRACK
        CMP M
        RZ
        MVI B,1         ; in
        JNC SWAIT
        MVI B,2         ; or out
SWAIT:  CALL MOVES
        RC
        MOV A,B
        OUT DCTRL
        RRC
        JC SIN
        DCR M
        JMP SLOOK
SIN:    INR M
        JMP SLOOK

; ---- What it keeps, after what is on the disk ------------------------

IOBYTE  EQU 3

VARS:   DS 0
ENABLED:DS 1            ; the drive that is enabled, or 0FFH
HEADS:  DS DRIVES
VAREND: DS 0
DRIVE:  DS 1
TRACK:  DS 1
PSECT:  DS 1
DMA:    DS 2
COUNT:  DS 1
TRY:    DS 1
CHECK:  DS 1
PCMD:   DS 1
BUFFER: DS 141
DIRBUF: DS 128
CHK0:   DS 16*DRIVES
ALL0:   DS 19*DRIVES
ENDING: DS 0
