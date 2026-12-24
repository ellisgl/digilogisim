; The programs in the Altair's memory when it is switched on.
;
;   0000  LIGHTS   a light runs along the address lamps
;   0100  MONITOR  looks at and changes memory from the terminal
;
; build.py assembles this into memory.bin.

SENSE   EQU 0FFH        ; the sense switches, A15 to A8
SIOCTL  EQU 10H         ; the 88-2SIO's 6850: control and status,
SIODAT  EQU 11H         ; and data
STACK   EQU 2000H       ; the top of the memory

; ---- Lights ----------------------------------------------------------
;
; D is the pattern. Reading memory at D,E puts it on the address lamps
; A15 to A8, and most of the loop is spent doing that, so the pattern
; shows. Raise any sense switches to run their pattern instead.

        ORG 0
LIGHTS: LXI H,0         ; the time so far
        LXI B,16        ; added to it each time: more is faster
        MVI D,80H       ; one light, at A15
SHOW:   LDAX D
        LDAX D
        LDAX D
        LDAX D
        DAD B
        JNC SHOW        ; until the time runs over
        MOV A,D
        RRC             ; one lamp to the right
        MOV D,A
        IN SENSE
        ORA A
        JZ SHOW
        MOV D,A         ; the switches' own pattern
        JMP SHOW

; ---- Monitor ---------------------------------------------------------
;
; Its commands, with numbers in hexadecimal:
;   D 0100          shows memory from 0100
;   S 1000 3E 2A    stores bytes from 1000
;   G 1000          goes to a program at 1000

        ORG 100H
        LXI SP,STACK
        MVI A,3
        OUT SIOCTL      ; reset the 6850, then
        MVI A,15H
        OUT SIOCTL      ; 8 bits, no parity, 1 stop bit, clock / 16
        LXI H,HELLO
PRINT:  MOV A,M
        ORA A
        JZ READY
        CALL PUTC
        INX H
        JMP PRINT

HUH:    MVI A,'?'
        CALL PUTC
READY:  CALL CRLF
        MVI A,'.'
        CALL PUTC
        CALL GETC
        CPI 'D'
        JZ DUMP
        CPI 'S'
        JZ STORE
        CPI 'G'
        JNZ HUH
        CALL HEXIN
        PCHL

DUMP:   CALL HEXIN
        MVI D,8         ; lines
LINE:   CALL CRLF
        MOV A,H
        CALL PUTHEX
        MOV A,L
        CALL PUTHEX
        MVI E,16        ; bytes on each
BYTE:   MVI A,' '
        CALL PUTC
        MOV A,M
        CALL PUTHEX
        INX H
        DCR E
        JNZ BYTE
        DCR D
        JNZ LINE
        JMP READY

STORE:  CALL HEXIN
        XCHG            ; D,E is where
NEXT:   MOV A,B
        CPI ' '         ; a space after a number: another follows
        JNZ READY
        CALL HEXIN
        MOV A,L
        STAX D
        INX D
        JMP NEXT

; A number into H,L, and the character after it into B.
HEXIN:  LXI H,0
SKIP:   CALL GETC
        CPI ' '
        JZ SKIP
DIGIT:  CALL NIBBLE
        RC
        DAD H
        DAD H
        DAD H
        DAD H
        ORA L
        MOV L,A
        CALL GETC
        JMP DIGIT

; The value of the hexadecimal digit in A, or a carry if it is not one.
; The character goes to B.
NIBBLE: MOV B,A
        SUI '0'
        RC
        CPI 10
        CMC
        RNC
        SUI 7
        CPI 10
        RC
        CPI 16
        CMC
        RET

PUTHEX: PUSH PSW
        RRC
        RRC
        RRC
        RRC
        CALL PUTNIB
        POP PSW
PUTNIB: ANI 0FH
        ADI 90H
        DAA
        ACI 40H
        DAA
        JMP PUTC

CRLF:   MVI A,0DH
        CALL PUTC
        MVI A,0AH
        JMP PUTC

; A character from the terminal, in capitals, and shown there.
GETC:   IN SIOCTL
        ANI 1
        JZ GETC
        IN SIODAT
        ANI 7FH
        CPI 'a'
        JC PUTC
        SUI 20H
PUTC:   PUSH PSW
WAIT:   IN SIOCTL
        ANI 2
        JZ WAIT
        POP PSW
        OUT SIODAT
        RET

HELLO:  DB 0DH,0AH,"ALTAIR 8800 MONITOR",0
