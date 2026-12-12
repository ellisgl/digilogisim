; TTL-8 demo: a title, then the keys typed appear on the screen.
; Assembled by build.py. Instructions:
;   LDA LDX STA STX  (#imm, abs, abs,X; LDX and STX without ,X)
;   ADD SUB AND ORA XOR CMP  (#imm, abs)   CPX #imm
;   TAX TXA INX DEX NOP
;   JMP JZ JNZ JC JNC JSR RTS  (JSR one level deep)
; Loads and ALU results set Z; ALU results set C (CMP: C when A >= operand).
; abs,X adds X to the low byte only: it stays in the page.

SCREEN = $4000          ; 40 x 25, rows of 40 bytes
KBD    = $6000          ; bit 7: a key waits; reading takes it
cur    = $8000          ; cursor: offset within its page of the screen
page   = $8001          ; cursor: page (0-3)
col    = $8002          ; cursor column
ch     = $8003
tmp    = $8004

        .org 0
reset:  LDX #0
clear:  LDA #' '
        STA SCREEN,X
        STA SCREEN+$100,X
        STA SCREEN+$200,X
        STA SCREEN+$300,X
        INX
        JNZ clear

        LDX #0                  ; the title, centered on row 0
title:  LDA msg,X
        JZ rule
        STA SCREEN+4,X
        INX
        JMP title
rule:   LDX #0                  ; a line under it
rule1:  LDA #$2D                ; '-'
        STA SCREEN+40,X
        INX
        CPX #40
        JNZ rule1

start:  LDA #80                 ; cursor to row 2
        STA cur
        LDA #0
        STA page
        STA col
show:   LDA #'_'
        JSR put

main:   LDA KBD
        CMP #$80
        JNC main                ; no key
        AND #$7F
        STA ch
        CMP #13
        JZ newline
        LDA ch
        JSR put
        LDA col
        ADD #1
        STA col
        CMP #40
        JNZ next
        LDA #0                  ; past the last column: next row
        STA col
next:   LDA cur
        ADD #1
        STA cur
        JNC check
        LDA page
        ADD #1
        STA page

check:  LDA page                ; past row 24 (offset 1000)? back to row 2
        CMP #3
        JNZ show
        LDA cur
        CMP #232
        JNC show
        JMP start

newline: LDA #' '               ; erase the cursor
        JSR put
        LDA #40                 ; move to the start of the next row
        SUB col
        STA tmp
        LDA #0
        STA col
        LDA cur
        ADD tmp
        STA cur
        JNC check
        LDA page
        ADD #1
        STA page
        JMP check

; Puts A on the screen at the cursor.
put:    STA ch
        LDX cur
        LDA page
        JNZ put1
        LDA ch
        STA SCREEN,X
        RTS
put1:   CMP #1
        JNZ put2
        LDA ch
        STA SCREEN+$100,X
        RTS
put2:   CMP #2
        JNZ put3
        LDA ch
        STA SCREEN+$200,X
        RTS
put3:   LDA ch
        STA SCREEN+$300,X
        RTS

        .org $200               ; data read with abs,X: start of a page
msg:    .byte "TTL-8: A COMPUTER OF 7400 CHIPS", 0
