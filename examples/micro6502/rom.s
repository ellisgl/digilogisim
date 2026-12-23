; ROM for the micro6502 example: a tiny terminal with a 60 FPS animation.
;
; Assemble with cc65's ca65 and ld65 (see build.sh). The ROM is 8 KiB at
; $E000-$FFFF.
;
; Memory map (decoded by the gates in micro6502.ron):
;   $0000-$7FFF  RAM
;   $8000-$83FF  text screen, 40 x 25, write only (bit 7: inverse video)
;   $D010        keyboard: bit 7 set when a key waits, bits 0-6 its code;
;                reading takes the key
;   $D020        speaker: any access flips it
;   $D030        bit 7 set during vertical blank (60 times a second)
;   $E000-$FFFF  this ROM

SCREEN  = $8000
KBD     = $D010
SPK     = $D020
VBL     = $D030
COLS    = 40
TOP     = 3             ; first line of the text area
BOTTOM  = 22            ; last line of the text area
STATUS  = 24            ; the animation line

ptr     = $00           ; 2 bytes: scratch pointer
src     = $02           ; 2 bytes: scratch pointer
row     = $04           ; cursor
col     = $05
frame   = $06           ; 2 bytes: frames since reset
ballx   = $08
balldx  = $09
tmp     = $0a

.segment "CODE"

reset:
        sei
        cld
        ldx #$ff
        txs
        lda #0
        sta frame
        sta frame+1
        sta col
        lda #1
        sta balldx
        lda #0
        sta ballx
        lda #TOP
        sta row
        jsr clear
        ldx #0                  ; title, centered on line 0
        ldy #0
        jsr print_at
        ldx #1
        ldy #(title2 - title)
        jsr print_at
        jsr show_cursor

main:
@wait_end:                      ; let the current blanking pass
        bit VBL
        bmi @wait_end
@wait_start:                    ; then serve the keyboard until the next one
        lda KBD
        bpl @no_key
        and #$7f
        jsr key
@no_key:
        bit VBL
        bpl @wait_start
        inc frame               ; a new frame
        bne :+
        inc frame+1
:       jsr animate
        jmp main

; ---- Keys -----------------------------------------------------------------

key:
        cmp #$0d
        beq newline
        cmp #$08
        beq backspace
        cmp #$20
        bcc @done               ; other control codes: ignore
        pha
        jsr hide_cursor
        pla
        jsr cell_ptr
        ldy #0
        sta (ptr),y
        jsr click
        inc col
        lda col
        cmp #COLS
        bcc @show
        lda #0
        sta col
        jsr next_line
@show:  jsr show_cursor
@done:  rts

newline:
        jsr hide_cursor
        lda #0
        sta col
        jsr next_line
        jsr beep
        jmp show_cursor

backspace:
        lda col
        beq @done
        jsr hide_cursor
        dec col
        jsr cell_ptr
        lda #' '
        ldy #0
        sta (ptr),y
        jsr show_cursor
@done:  rts

; Moves the cursor down a line, scrolling the text area at the bottom.
next_line:
        lda row
        cmp #BOTTOM
        bcs scroll
        inc row
        rts
scroll:
        ldx #TOP
@line:  lda row_lo,x            ; ptr = line x, src = line x + 1
        sta ptr
        lda row_hi,x
        sta ptr+1
        lda row_lo+1,x
        sta src
        lda row_hi+1,x
        sta src+1
        ldy #COLS-1
@copy:  lda (src),y
        sta (ptr),y
        dey
        bpl @copy
        inx
        cpx #BOTTOM
        bcc @line
        lda #' '                ; clear the bottom line
        ldy #COLS-1
@clear: sta (src),y
        dey
        bpl @clear
        rts

; ptr = address of the cursor's cell.
cell_ptr:
        pha
        ldx row
        lda row_lo,x
        clc
        adc col
        sta ptr
        lda row_hi,x
        adc #0
        sta ptr+1
        pla
        rts

show_cursor:
        jsr cell_ptr
        ldy #0
        lda #$a0                ; inverse space
        sta (ptr),y
        rts

hide_cursor:
        jsr cell_ptr
        ldy #0
        lda #' '
        sta (ptr),y
        rts

; ---- Sound ----------------------------------------------------------------

; A short click.
click:
        pha
        lda SPK
        ldx #60
:       dex
        bne :-
        lda SPK
        pla
        rts

; A 1 kHz beep for 40 ms.
beep:
        ldy #80
@half:  lda SPK                 ; flip the speaker every 500 cycles
        ldx #98
:       dex
        bne :-
        dey
        bne @half
        rts

; ---- Screen ---------------------------------------------------------------

clear:
        lda #<SCREEN
        sta ptr
        lda #>SCREEN
        sta ptr+1
        lda #' '
        ldx #4                  ; 4 x 256 bytes covers the 1000 cells
        ldy #0
:       sta (ptr),y
        iny
        bne :-
        inc ptr+1
        dex
        bne :-
        rts

; Prints the zero-terminated string at text+Y on line X, from column 0.
print_at:
        lda row_lo,x
        sta ptr
        lda row_hi,x
        sta ptr+1
        sty tmp
        ldy #0
@next:  ldx tmp
        lda title,x
        beq @done
        sta (ptr),y
        inc tmp
        iny
        bne @next
@done:  rts

; Once a frame: move the ball along the status line and show the frame
; count in hex.
animate:
        ldx #STATUS
        lda row_lo,x
        sta ptr
        lda row_hi,x
        sta ptr+1
        ldy ballx               ; erase the ball
        lda #' '
        sta (ptr),y
        lda ballx               ; move, bouncing off columns 0 and 29
        clc
        adc balldx
        sta ballx
        beq @turn
        cmp #29
        bne @draw
@turn:  lda #0
        sec
        sbc balldx
        sta balldx
@draw:  ldy ballx
        lda #'O'
        sta (ptr),y
        ldy #30                 ; "FRAME xxxx" in columns 30 to 39
        ldx #0
:       lda frame_label,x
        sta (ptr),y
        iny
        inx
        cpx #6
        bne :-
        lda frame+1
        jsr hex
        lda frame
        ; fall through

; Writes A as two hex digits at (ptr),y and advances y.
hex:
        pha
        lsr
        lsr
        lsr
        lsr
        tax
        lda digits,x
        sta (ptr),y
        iny
        pla
        and #$0f
        tax
        lda digits,x
        sta (ptr),y
        iny
        rts

.segment "RODATA"

title:  .byte "      DIGILOGISIM 6502 MICROCOMPUTER", 0
title2: .byte "TYPE AWAY. ENTER BEEPS.", 0
frame_label: .byte "FRAME "
digits: .byte "0123456789ABCDEF"

row_lo:
.repeat 25, i
        .byte <(SCREEN + i * COLS)
.endrep
row_hi:
.repeat 25, i
        .byte >(SCREEN + i * COLS)
.endrep

.segment "VECTORS"
        .word reset             ; NMI
        .word reset             ; reset
        .word reset             ; IRQ / BRK
