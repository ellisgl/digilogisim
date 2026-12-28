; The stopwatch's ROM. Everything happens in three interrupt routines; the
; main program only sleeps.

CTC     EQU 0x00        ; one address for each channel
PIO_A   EQU 0x04        ; data
PIO_B   EQU 0x05
PIO_AC  EQU 0x06        ; control
PIO_BC  EQU 0x07
TIMER   EQU 0x08        ; one address for each counter, then control
TIMERC  EQU 0x0b
PORT_A  EQU 0x0c        ; the 8255's ports, then control
PORT_B  EQU 0x0d
PORT_C  EQU 0x0e
PORTS   EQU 0x0f

STACK   EQU 0x8100      ; the end of the RAM

; Variables. The time is in decimal: two digits to a byte.
RUNNING EQU 0x8000
HUNDS   EQU 0x8001
SECS    EQU 0x8002
WAIT    EQU 0x8003      ; hundredths until the light moves
LIGHT   EQU 0x8004

        di
        ld sp, STACK
        jr start

; Where the interrupts go. Each chip puts the lower half of an address in
; this table on the bus, and the I register is the upper half.
        org 0x10
vectors:
        dw tick         ; CTC channel 0
        dw quiet        ; channel 1
        dw ignore
        dw ignore
keys:   dw buttons

start:
        ; The time to 0, and the first light on.
        xor a
        ld (RUNNING), a
        ld (HUNDS), a
        ld (SECS), a
        ld a, 10
        ld (WAIT), a
        ld a, 1
        ld (LIGHT), a

        ; 8255: all ports are outputs, which makes them 0.
        ld a, 0x80
        out (PORTS), a

        ; 8254: counter 0 makes 1 kHz of the 2 MHz clock, counter 1 makes
        ; 2 Hz of that for the lamp, and counter 2 the beep, 2 kHz.
        ld a, 0x36      ; counter 0, two bytes, mode 3: a square wave
        out (TIMERC), a
        ld a, 2000 & 255
        out (TIMER), a
        ld a, 2000 / 256
        out (TIMER), a
        ld a, 0x76      ; counter 1, the same
        out (TIMERC), a
        ld a, 500 & 255
        out (TIMER+1), a
        ld a, 500 / 256
        out (TIMER+1), a
        ld a, 0xb6      ; counter 2, the same
        out (TIMERC), a
        ld a, 1000 & 255
        out (TIMER+2), a
        ld a, 1000 / 256
        out (TIMER+2), a

        ; PIO: port B is an output, for the lights.
        ld a, 0x0f      ; mode 0
        out (PIO_BC), a
        ld a, 1
        out (PIO_B), a
        ; Port A has the buttons, and interrupts when one goes high.
        ld a, keys
        out (PIO_AC), a
        ld a, 0xcf      ; mode 3
        out (PIO_AC), a
        ld a, 0xff      ; all inputs
        out (PIO_AC), a
        ld a, 0xb7      ; interrupt if any is high of those in the mask
        out (PIO_AC), a
        ld a, 0xfc      ; bits 0 and 1
        out (PIO_AC), a

        ; CTC: channel 0 counts ten of the 1 kHz: a hundredth of a second.
        ld a, vectors
        out (CTC), a
        ld a, 0xd7      ; interrupt, count rising edges, constant follows
        out (CTC), a
        ld a, 10
        out (CTC), a

        xor a
        ld i, a
        im 2
        ei
sleep:  halt
        jr sleep

; A hundredth of a second has gone by.
tick:
        push af
        push hl
        ld a, (RUNNING)
        or a
        jr z, tick_done
        ld a, (HUNDS)
        add a, 1
        daa
        ld (HUNDS), a
        jr nc, tick_light
        ld a, (SECS)
        adc a, 0
        daa
        ld (SECS), a
tick_light:
        ; The light goes round once in 0.8 s.
        ld hl, WAIT
        dec (hl)
        jr nz, tick_show
        ld (hl), 10
        ld a, (LIGHT)
        rlca
        ld (LIGHT), a
        out (PIO_B), a
tick_show:
        call show
tick_done:
        pop hl
        pop af
        ei
        reti

show:
        ld a, (HUNDS)
        out (PORT_A), a
        ld a, (SECS)
        out (PORT_B), a
        ret

; A button went down: bit 0 starts and stops, bit 1 clears.
buttons:
        ei              ; the CTC comes first in the chain, and may go between
        push af
        in a, (PIO_A)
        rrca
        jr nc, not_start
        ld a, (RUNNING)
        xor 1
        ld (RUNNING), a
        jr beep
not_start:
        rrca
        jr nc, no_beep
        ld a, (RUNNING)
        or a
        jr nz, no_beep  ; only while it is stopped
        ld (HUNDS), a
        ld (SECS), a
        call show
beep:
        ld a, 0x01      ; 8255: set bit 0 of port C, the beep's gate
        out (PORTS), a
        ld a, 0xd7      ; CTC channel 1 counts 50 ms for it
        out (CTC+1), a
        ld a, 50
        out (CTC+1), a
no_beep:
        pop af
        reti

; The beep is over.
quiet:
        push af
        ld a, 0x00      ; reset bit 0 of port C
        out (PORTS), a
        ld a, 0x03      ; stop channel 1
        out (CTC+1), a
        pop af
ignore:
        ei
        reti
