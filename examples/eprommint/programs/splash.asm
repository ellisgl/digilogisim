; EPROMINT writes its name on the OLED that stands in for its VFD.
;
; The display hangs off a latch at 0x8020 whose bits are the SSD1306's
; four SPI pins: bit 0 CS, bit 1 DC, bit 2 SCK, bit 3 MOSI. CS stays low
; throughout. DC low marks a command and DC high a byte of the picture.
;
; What to send is a list at the end of the program: the DC bit, the byte,
; and how many times to send it (0 means 256, which is how the picture is
; blanked without a table of 1024 zeros). The loop reads the list and
; shifts each byte out, most significant bit first, by writing the latch
; twice a bit: once with the clock low and the bit on MOSI, once with the
; clock high for the display to take it.
;
; There is no CALL here and no stack, and the counting is done with ADD
; rather than INC: see "What does not work yet" in README.md.

    ld dp, stream

item:
    ld a, (dp)              ; the DC bit, or 0xFF at the end of the list
    cp a, 0xFF
    jp z, done
    ld d, a
    inc dp
    ld a, (dp)
    ld (0x8100), a          ; the byte to send
    inc dp
    ld a, (dp)
    ld c, a                 ; how many times; 0 counts 256 times round
    inc dp

    ld a, 0
    ld (0x8102), a          ; how many times it has gone round

again:
    ld a, (0x8100)
    ld (0x8101), a          ; the bits left to send
.times 8
    ld a, (0x8101)
    mul a, 2                ; the byte moves up; the bit that leaves is in B
    ld (0x8101), a
    ld a, b
    mul a, 8                ; 8 if that bit was one, which is MOSI
    or a, d                 ; and the command or picture bit
    out a, 0x20             ; the clock is low: the bit is set up
    or a, 4
    out a, 0x20             ; the clock rises: the display takes it
.end
    ld a, (0x8102)
    add a, 1                ; INC A would do, but see README.md
    ld (0x8102), a
    cp a, c
    jp z, item              ; sent as many times as the list asked
    jp again                ; too far for a relative jump

done:
    jr done

; The list: DC bit, byte, how many times.
stream:

    ; The display's own start-up sequence.
    .byte 0, 0xAE, 1            ; display off while it is set up
    .byte 0, 0xD5, 1            ; clock, as the modules run it
    .byte 0, 0x80, 1
    .byte 0, 0xA8, 1            ; 64 rows
    .byte 0, 0x3F, 1
    .byte 0, 0xD3, 1            ; no display offset
    .byte 0, 0x00, 1
    .byte 0, 0x40, 1            ; start at line 0
    .byte 0, 0x8D, 1            ; charge pump on, or the panel stays dark
    .byte 0, 0x14, 1
    .byte 0, 0x20, 1            ; horizontal addressing
    .byte 0, 0x00, 1
    .byte 0, 0xA1, 1            ; segments the way the module is mounted
    .byte 0, 0xC8, 1            ; and rows the same
    .byte 0, 0xDA, 1            ; alternate COM pins
    .byte 0, 0x12, 1
    .byte 0, 0x81, 1            ; middling contrast
    .byte 0, 0x7F, 1
    .byte 0, 0xD9, 1            ; precharge
    .byte 0, 0xF1, 1
    .byte 0, 0xDB, 1            ; VCOMH
    .byte 0, 0x40, 1
    .byte 0, 0xA4, 1            ; the picture, not all pixels on
    .byte 0, 0xA6, 1            ; and not inverted
    .byte 0, 0x21, 1            ; every column
    .byte 0, 0x00, 1
    .byte 0, 0x7F, 1
    .byte 0, 0x22, 1            ; and every page
    .byte 0, 0x00, 1
    .byte 0, 0x07, 1
    .byte 0, 0xAF, 1            ; display on

    ; Nothing anywhere: 1024 bytes over the whole screen.
    .byte 2, 0x00, 0
    .byte 2, 0x00, 0
    .byte 2, 0x00, 0
    .byte 2, 0x00, 0

    ; A window around the eight letters: columns 40 to 87 of page 3.
    .byte 0, 0x21, 1
    .byte 0, 0x28, 1
    .byte 0, 0x57, 1
    .byte 0, 0x22, 1
    .byte 0, 0x03, 1
    .byte 0, 0x03, 1

    ; The letters themselves: five columns each and a blank one
    ; between, with the top row in bit 0.
    .byte 2, 0x7F, 1            ; E
    .byte 2, 0x49, 1
    .byte 2, 0x49, 1
    .byte 2, 0x49, 1
    .byte 2, 0x41, 1
    .byte 2, 0x00, 1
    .byte 2, 0x7F, 1            ; P
    .byte 2, 0x09, 1
    .byte 2, 0x09, 1
    .byte 2, 0x09, 1
    .byte 2, 0x06, 1
    .byte 2, 0x00, 1
    .byte 2, 0x7F, 1            ; R
    .byte 2, 0x09, 1
    .byte 2, 0x19, 1
    .byte 2, 0x29, 1
    .byte 2, 0x46, 1
    .byte 2, 0x00, 1
    .byte 2, 0x3E, 1            ; O
    .byte 2, 0x41, 1
    .byte 2, 0x41, 1
    .byte 2, 0x41, 1
    .byte 2, 0x3E, 1
    .byte 2, 0x00, 1
    .byte 2, 0x7F, 1            ; M
    .byte 2, 0x02, 1
    .byte 2, 0x0C, 1
    .byte 2, 0x02, 1
    .byte 2, 0x7F, 1
    .byte 2, 0x00, 1
    .byte 2, 0x00, 1            ; I
    .byte 2, 0x41, 1
    .byte 2, 0x7F, 1
    .byte 2, 0x41, 1
    .byte 2, 0x00, 1
    .byte 2, 0x00, 1
    .byte 2, 0x7F, 1            ; N
    .byte 2, 0x04, 1
    .byte 2, 0x08, 1
    .byte 2, 0x10, 1
    .byte 2, 0x7F, 1
    .byte 2, 0x00, 1
    .byte 2, 0x01, 1            ; T
    .byte 2, 0x01, 1
    .byte 2, 0x7F, 1
    .byte 2, 0x01, 1
    .byte 2, 0x01, 1
    .byte 2, 0x00, 1

    .byte 0xFF              ; the end of the list
