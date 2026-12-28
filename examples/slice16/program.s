; What SLICE-16's memory starts with. build.py assembles it into memory.hex.
;
;   0000  prints the prime numbers below 1000 on the terminal, and counts
;         them on the display lamps
;   0100  multiplies the two halves of the switches, over and over, and
;         shows the product on the display lamps
;   0200  tests the processor: 600D on the display lamps is good

serial  = 0x8000                ; the 6850's control and status
data    = 0x8001                ; and its data
stack   = 0x8000                ; it grows down from here

; ---- The prime numbers -----------------------------------------------------

; A number is prime if no prime up to its square root divides it. The primes
; found are kept from `primes` on. R4 is the number, R5 where the next
; prime goes, R6 how many there are.

        MOV  SP, #stack
        MOVQ R0, #3             ; reset the serial chip,
        ST   R0, [serial]
        MOV  R0, #0x15          ; then 8 bits, no parity, a 16th of its clock
        ST   R0, [serial]
        MOV  R1, #heading
        CALL print
        MOVQ R4, #2
        MOV  R5, #primes
        CLR  R6

number: MOV  R7, #primes
try:    CMP  R7, R5             ; tried them all?
        BEQ  prime
        LD   R8, [R7]
        INC  R7
        MOV  R0, R4
        CLR  HI
        DIV  R0, R8             ; R0 = R4 / R8, HI = what is left
        TST  HI
        BEQ  next
        CMP  R0, R8             ; R8 is past the root?
        BHI  try

prime:  ST   R4, [R5]
        INC  R5
        INC  R6
        OUT  R6
        MOV  R0, R4
        CALL decimal
next:   INC  R4
        CMP  R4, #1000
        BNE  number
        MOV  R1, #ending
        CALL print
        HLT
        JMP  0                  ; RUN once more starts again

heading: .text "SLICE-16\r\nPrimes below 1000:\r\n"
ending: .text "\r\nDone.\r\n"

; Prints the words from R1 on, up to a 0.
print:  LD   R0, [R1]
        TST  R0
        BEQ  printed
        INC  R1
        CALL send
        BR   print
printed: RET

; Sends the character in R0. Changes R2.
send:   LD   R2, [serial]
        AND  R2, #2             ; ready for one?
        BEQ  send
        ST   R0, [data]
        RET

; Prints R0 in decimal, in six columns. Changes R0 to R3.
decimal: MOVQ R3, #6
        MOV  R1, #10
digit:  CLR  HI
        DIV  R0, R1
        ADD  HI, #'0'           ; the last digit first, on the stack
        PUSH HI
        DEC  R3
        TST  R0
        BNE  digit
        MOVQ R1, #6
        SUB  R1, R3             ; how many digits
        MOV  R0, #' '
pad:    CALL send
        DEC  R3
        BNE  pad
digits: POP  R0
        CALL send
        DEC  R1
        BNE  digits
        RET

; ---- Multiply the switches -------------------------------------------------

        .org 0x100
multiply: RSW R0
        MOV  R1, R0
        AND  R0, #0xff          ; the low half
        MOVQ R2, #8
high:   SHR  R1                 ; and the high one
        DEC  R2
        BNE  high
        MUL  R0, R1
        OUT  R0
        BR   multiply

; ---- Test the processor ----------------------------------------------------

; Each check that fails leaves its number on the lamps, and stops. R12 is
; the number.

        .org 0x200
test:   MOV  SP, #stack
        CLR  R12

; 1: loading, storing and the ways to give an address
        INC  R12
        MOV  R1, #0x1234
        MOV  R2, #scratch
        ST   R1, [R2]
        LD   R3, [scratch]
        CMP  R3, R1
        BNE  bad1
        ST   R2, [R2+3]
        LD   R3, [scratch+3]
        CMP  R3, #scratch
        BNE  bad1
        MOV  R3, #2
        ST   R3, [scratch+1]
        LD   R4, [R3+scratch-1]
        CMPQ R4, #2
        BNE  bad1

; 2: adding and taking away, with carries over 32 bits
        INC  R12
        MOV  R1, #0xffff
        MOV  R2, #0x0001
        ADD  R1, #2             ; 0001ffff + 2 = 00020001
        BCC  bad1
        ADC  R2, #0
        BCS  bad1
        CMPQ R1, #1
        BNE  bad1
        CMPQ R2, #2
        BNE  bad1
        SUBQ R1, #2             ; and - 2
        BCS  bad1
        SBC  R2, #0
        BCC  bad1
        CMP  R1, #0xffff
        BNE  bad1
        CMPQ R2, #1
        BNE  bad1
        MOVQ R3, #5
        NEG  R3, R3
        CMP  R3, #-5
        BNE  bad1
        ADD  R3, R1, #6         ; ffff + 6
        CMPQ R3, #5
        BEQ  logic
bad1:   JMP  bad

; 3: logic
logic:  INC  R12
        MOV  R1, #0x0ff0
        MOV  R2, #0x3c3c
        MOV  R3, R1
        AND  R3, R2
        CMP  R3, #0x0c30
        BNE  bad1
        MOV  R3, R1
        OR   R3, R2
        CMP  R3, #0x3ffc
        BNE  bad1
        MOV  R3, R1
        XOR  R3, R2
        CMP  R3, #0x33cc
        BNE  bad1
        MOV  R3, R1
        BIC  R3, R2
        CMP  R3, #0x03c0
        BNE  bad1
        NOT  R3, R1
        BPL  bad1
        CMP  R3, #0xf00f
        BNE  bad1
        XOR  R3, #0xffff
        CMP  R3, R1
        BNE  bad1
        BIC  R3, #0x00ff
        OR   R3, #0x0001
        CMP  R3, #0x0f01
        BNE  bad1

; 4: shifts
        INC  R12
        MOV  R1, #0x8005
        SHR  R1                 ; 4002 and C
        BCC  bad2
        CMP  R1, #0x4002
        BNE  bad2
        MOV  R1, #0x8004
        ASR  R1                 ; c002
        BCS  bad2
        BPL  bad2
        CMP  R1, #0xc002
        BNE  bad2
        SHL  R1                 ; 8004 and C
        BCC  bad2
        RCR  R1                 ; c002
        BCS  bad2
        CMP  R1, #0xc002
        BNE  bad2
        SHL  R1
        RCL  R1                 ; 0009
        CMP  R1, #0x0009
        BNE  bad2

; 5: branches, with signs and without
        INC  R12
        MOV  R1, #0x8000
        CMPQ R1, #1             ; -32768 and 1, or 32768 and 1
        BGE  bad2
        BGT  bad2
        BVC  bad2
        BLS  bad2
        BLT  less
bad2:   JMP  bad
less:   BLE  notmore
        BR   bad2
notmore: BHI above
        BR   bad2
above:  CMP  R1, R1
        BLT  bad2
        BGT  bad2
        BHI  bad2
        BMI  bad2
        BVS  bad2
        BLE  same
        BR   bad2
same:   BGE  same2
        BR   bad2
same2:  BLS  times
        BR   bad2

; 6: multiplying and dividing
times:  INC  R12
        MOV  R1, #0xfedc
        MOV  R2, #0xba98
        MUL  R1, R2             ; b9c32aa0, and back
        CMP  HI, #0xb9c3
        BNE  bad2
        CMP  R1, #0x2aa0
        BNE  bad2
        ADDQ R1, #7
        DIV  R1, R2
        CMP  R1, #0xfedc
        BNE  bad2
        CMPQ HI, #7
        BNE  bad2
        MOV  R1, #1000
        CLR  HI
        MOVQ R2, #7
        DIV  R1, R2             ; 142 and 6
        CMP  R1, #142
        BNE  bad2
        CMPQ HI, #6
        BNE  bad2

; 7: subroutines and the stack
        INC  R12
        MOVQ R1, #1
        CALL twice
        MOV  R3, #twice
        CALL R3
        CMPQ R1, #4
        BNE  bad
        CMP  SP, #stack
        BNE  bad
        PUSH R1
        PUSH R12
        POP  R4
        POP  R5
        CMP  R4, R12
        BNE  bad
        CMP  R5, R1
        BNE  bad

; 8: the rest of the arithmetic, and the flags after other work
        INC  R12
        MOV  R1, #0x8000
        MOVQ R2, #1
        MOV  R3, #0xffff
        MOVQ R4, #3
        ADD  R1, R3             ; 00018000 + 0003ffff = 00057fff
        ADC  R2, R4
        CMP  R1, #0x7fff
        BNE  bad
        CMPQ R2, #5
        BNE  bad
        SUB  R1, R3             ; and back
        SBC  R2, R4
        CMP  R1, #0x8000
        BNE  bad
        CMPQ R2, #1
        BNE  bad
        CMP  R2, R4             ; 1 and 3
        BCS  bad
        BHI  bad
        CMP  R4, R2
        BCS  more
        BR   bad
more:   SUB  R3, R4, #5         ; -2
        BPL  bad
        SUB  R3, #0xfffe
        BNE  bad
        BPL  shifted
        BR   bad
shifted: MOVQ R1, #1
        SHR  R1                 ; 0 and C
        BNE  bad
        BCC  bad
        MOVQ R1, #1
        XOR  R1, #1
        BNE  bad
        XOR  R1, R4
        BEQ  bad
        MOVQ R1, #0
        MUL  R1, R4
        BNE  bad
        MOV  R1, #0x7fff
        INC  R1                 ; too much for a sign
        BVS  signs
        BR   bad
signs:  AND  R1, R1
        BMI  minus
        BR   bad
minus:  CMP  R1, R1
        BVC  fine
        BR   bad
fine:   NOP
        MOV  R12, #0x600d
bad:    OUT  R12
        HLT
        JMP  test

twice:  ADD  R1, R1
        RET

        .org 0x400
scratch: .word 0, 0, 0, 0
primes:
