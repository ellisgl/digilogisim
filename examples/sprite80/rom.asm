; The Sprite-80's ROM: a game, Rockfall. Rocks fall, and the ship shoots them
; or gets out of their way.
;
; build.py assembles it, and puts the characters, the sprites and the tune
; after it: FONT, SHAPES, PERIODS, MELODY and BASS.

; Ports
VDATA   EQU 0x00        ; the TMS9918A: video memory
VCTRL   EQU 0x01        ; its registers, addresses and status
AYREG   EQU 0x10        ; the AY-3-8910: a register's number; or read it
AYDATA  EQU 0x11        ; write it

; Video memory
CHARS   EQU 0x0000      ; the characters' patterns
SCREEN  EQU 0x1800      ; 24 rows of 32
SPRITES EQU 0x1b00
COLORS  EQU 0x2000      ; a pair for each eight characters
SHAPE   EQU 0x3800      ; the sprites' patterns

STAR    EQU 128         ; stars of three colors: 128, 136 and 144
GROUND  EQU 152

; The sprites' shapes: numbers of eight bytes
SHIP    EQU 0
ROCK    EQU 4           ; and 8
SHOT    EQU 12
BOOM    EQU 16          ; and 20

SHIP_Y  EQU 166
ROCKS   EQU 6
NOWHERE EQU 192         ; a sprite there is below the picture

; RAM
STACK   EQU 0x8800
LIST    EQU 0x8000      ; the sprites, for the next picture: Y, X, shape, color
SHOT_S  EQU LIST
SHIP_S  EQU LIST+4
ROCK_S  EQU LIST+8
LIST_N  EQU 4*8+1       ; with the byte that ends it
ROCK_T  EQU 0x8040      ; the rocks: Y, X, speed, what is left of its end
TOUCH   EQU 0x8060      ; sprites have touched
STICK   EQU 0x8061      ; bit 0 left, 1 right, 2 fire
SHIP_X  EQU 0x8062
SHOT_X  EQU 0x8063
SHOT_Y  EQU 0x8064      ; 0: there is none
SAFE    EQU 0x8065      ; how long the ship cannot be hit
LIVES   EQU 0x8066
SCORE   EQU 0x8067      ; two bytes in decimal, the lower one first
BEST    EQU 0x8069
SEED    EQU 0x806b
COUNT   EQU 0x806d      ; pictures so far
NEWS    EQU 0x806e      ; the top row is to be written
; The sound
TEMPO   EQU 0x8070      ; 256ths of a note for each picture
PART    EQU 0x8071
STEP    EQU 0x8072
LOUD_A  EQU 0x8073
LOUD_B  EQU 0x8074
NOISE   EQU 0x8075      ; what is left of an explosion
BEEP    EQU 0x8076      ; and of a shot's sound

        di
        ld sp, STACK
        im 1
        jr start

        org 0x38
        jp picture

start:
        ld hl, 0x8000
        ld de, 0x8001
        ld bc, 0x07ff
        ld (hl), 0
        ldir
        ld hl, 0x1d2b
        ld (SEED), hl
        call video
        call sound
        ei

; ---- The title ---------------------------------------------------------------

title:
        ld a, 24
        ld (TEMPO), a
        call hide
        call new_rocks
        di
        call sky
        ld hl, t_name
        ld de, SCREEN+5*32+8
        call print
        ld hl, t_keys
        ld de, SCREEN+10*32+5
        call print
        ld hl, t_fire
        ld de, SCREEN+16*32+10
        call print
        ei
title_1:
        call frame
        ld a, (STICK)
        and 4
        jr nz, title_1          ; let go of it first
title_2:
        call frame
        call move_rocks
        ld a, (STICK)
        and 4
        jr z, title_2

; ---- The game ----------------------------------------------------------------

game:
        ld hl, 0
        ld (SCORE), hl
        ld a, 3
        ld (LIVES), a
        ld a, 120
        ld (SHIP_X), a
        ld a, 60
        ld (SAFE), a
        ld a, 32
        ld (TEMPO), a
        call hide
        call new_rocks
        di
        call sky
        ei
        ld a, 1
        ld (NEWS), a
game_1:
        call frame
        call move_ship
        call move_shot
        call move_rocks
        call hits
        ld a, (LIVES)
        or a
        jr nz, game_1

        ; It is over.
        call new_best
        ld a, NOWHERE
        ld (SHIP_S), a
        di
        ld hl, t_over
        ld de, SCREEN+10*32+11
        call print
        ei
        ld b, 150
over_1: push bc
        call frame
        call move_rocks
        pop bc
        djnz over_1
        jp title

new_best:
        ld hl, (BEST)
        ld de, (SCORE)
        or a
        sbc hl, de
        ret nc
        ld (BEST), de
        ret

; Waits for the next picture, and does what is done for each.
frame:
        halt
        di
        ld a, 14                ; the joystick is on the AY's port A
        out (AYREG), a
        in a, (AYREG)
        ld (STICK), a
        ld a, (NEWS)
        or a
        call nz, status
        ld a, (COUNT)
        and 15
        call z, twinkle
        ei
        ret

move_ship:
        ld a, (STICK)
        ld b, a
        ld a, (SHIP_X)
        bit 0, b
        jr z, ship_1
        cp 2
        jr c, ship_1
        sub 2
ship_1: bit 1, b
        jr z, ship_2
        cp 239
        jr nc, ship_2
        add a, 2
ship_2: ld (SHIP_X), a
        ld (SHIP_S+1), a
        ; It blinks while it cannot be hit.
        ld hl, SAFE
        ld a, (hl)
        or a
        jr z, ship_3
        dec (hl)
        and 4
        ld a, NOWHERE
        jr nz, ship_4
ship_3: ld a, SHIP_Y
ship_4: ld (SHIP_S), a
        ld hl, 0x0f00 + SHIP
        ld (SHIP_S+2), hl
        ret

move_shot:
        ld a, (SHOT_Y)
        or a
        jr nz, shot_1
        ; None: is there to be one?
        ld a, (STICK)
        and 4
        ret z
        ld a, (SHIP_X)
        ld (SHOT_X), a
        ld a, 12
        ld (BEEP), a
        ld a, SHIP_Y+4
shot_1: sub 5
        cp 8
        jr nc, shot_2
        xor a
        ld (SHOT_Y), a
        ld a, NOWHERE
        ld (SHOT_S), a
        ret
shot_2: ld (SHOT_Y), a
        ld (SHOT_S), a
        ld a, (SHOT_X)
        ld (SHOT_S+1), a
        ld hl, 0x0b00 + SHOT
        ld (SHOT_S+2), hl
        ret

; ---- The rocks ---------------------------------------------------------------

; All at different heights.
new_rocks:
        ld ix, ROCK_T
        ld b, ROCKS
rocks_1:
        push bc
        call new_rock
        pop bc
        ld a, b                 ; 96, 80, 64, ... down the picture
        rlca
        rlca
        rlca
        rlca
        ld (ix+0), a
        ld de, 4
        add ix, de
        djnz rocks_1
        ret

; The rock at IX starts from above.
new_rock:
        ld (ix+0), 240
        call random
        cp 240
        jr c, rock_1
        sub 128
rock_1: ld (ix+1), a
        call random
        and 1
        inc a
        ld (ix+2), a
        ; Later in the game some are faster.
        ld a, (SCORE)
        cp 0x25
        jr c, rock_2
        call random
        and 1
        add a, (ix+2)
        ld (ix+2), a
rock_2: ld (ix+3), 0
        ret

move_rocks:
        ld ix, ROCK_T
        ld iy, ROCK_S
        ld b, ROCKS
move_1: push bc
        ld a, (ix+3)
        or a
        jr z, move_2
        ; It breaks up.
        dec (ix+3)
        jr z, move_4
        cp 9
        ld hl, 0x0800 + BOOM
        jr nc, move_5
        ld hl, 0x0a00 + BOOM + 4
        jr move_5
move_2: ld a, (ix+0)
        add a, (ix+2)
        ld (ix+0), a
        cp 176                  ; the ground
        jr c, move_3
        cp 240
        jr c, move_4
move_3: ld a, b                 ; two shapes, of two colors
        and 1
        ld hl, 0x0e00 + ROCK
        jr z, move_5
        ld hl, 0x0900 + ROCK + 4
        jr move_5
move_4: call new_rock
        ld hl, 0
move_5: ld a, (ix+0)
        dec a                   ; a sprite is a line lower than it says
        ld (iy+0), a
        ld a, (ix+1)
        ld (iy+1), a
        ld (iy+2), l
        ld (iy+3), h
        ld de, 4
        add ix, de
        add iy, de
        pop bc
        djnz move_1
        ret

; What has hit what. Two sprites that touch are told by the TMS9918A; which
; ones they are must be found out.
hits:
        ld hl, TOUCH
        ld a, (hl)
        ld (hl), 0
        and 0x20
        ret z
        ld ix, ROCK_T
        ld b, ROCKS
hits_1: ld a, (ix+3)
        or a
        jr nz, hits_3
        ; The shot?
        ld a, (SHOT_Y)
        or a
        jr z, hits_2
        sub (ix+0)
        call near
        jr nc, hits_2
        ld a, (SHOT_X)
        sub (ix+1)
        call near
        jr nc, hits_2
        xor a
        ld (SHOT_Y), a
        ld a, NOWHERE
        ld (SHOT_S), a
        call break_up
        call one_more
        jr hits_3
        ; The ship?
hits_2: ld a, (SAFE)
        or a
        jr nz, hits_3
        ld a, SHIP_Y
        sub (ix+0)
        call near
        jr nc, hits_3
        ld a, (SHIP_X)
        sub (ix+1)
        call near
        jr nc, hits_3
        call break_up
        ld a, 100
        ld (SAFE), a
        ld hl, LIVES
        dec (hl)
        ld a, 1
        ld (NEWS), a
hits_3: ld de, 4
        add ix, de
        djnz hits_1
        ret

; Carry if A is from -13 to 13.
near:
        add a, 13
        cp 27
        ret

break_up:
        ld (ix+3), 18
        ld a, 30
        ld (NOISE), a
        ret

; A point, and the tune goes faster.
one_more:
        ld hl, SCORE
        ld a, (hl)
        add a, 1
        daa
        ld (hl), a
        inc hl
        ld a, (hl)
        adc a, 0
        daa
        ld (hl), a
        ld a, 1
        ld (NEWS), a
        ld hl, TEMPO
        ld a, (hl)
        cp 72
        ret nc
        inc (hl)
        ret

; A number, in A and L.
random:
        push bc
        ld hl, (SEED)
        ld b, 7
random_1:
        add hl, hl
        jr nc, random_2
        ld a, l
        xor 0x2d
        ld l, a
random_2:
        djnz random_1
        ld (SEED), hl
        ld a, l
        pop bc
        ret

; ---- The picture -------------------------------------------------------------

; For each picture: the sprites go to the video memory while it is not being
; read, and the tune goes on.
picture:
        push af
        push bc
        push de
        push hl
        in a, (VCTRL)           ; this ends the interrupt
        ld hl, TOUCH
        or (hl)
        ld (hl), a
        ld hl, LIST
        ld de, SPRITES
        ld bc, LIST_N
        call copy
        call music
        call effects
        ld hl, COUNT
        inc (hl)
        pop hl
        pop de
        pop bc
        pop af
        ei
        reti

; Registers 0 to 7: graphics 1 with sprites of 16 by 16 dots, still dark.
modes:  db 0x00, 0x82, SCREEN/1024, COLORS/64, CHARS/2048, SPRITES/128, SHAPE/2048, 0x01

video:
        ld hl, modes
        ld bc, 0x0880
video_1:
        ld a, (hl)
        out (VCTRL), a
        ld a, c
        out (VCTRL), a
        inc hl
        inc c
        djnz video_1
        ld de, SCREEN
        ld bc, 24*32
        ld a, 32
        call fill
        ld de, SPRITES          ; no sprites yet
        ld bc, 1
        ld a, 208
        call fill
        ld hl, FONT
        ld de, CHARS+32*8
        ld bc, 512
        call copy
        ld hl, stars
        ld de, CHARS+STAR*8
        ld bc, 25*8
        call copy
        ld hl, SHAPES
        ld de, SHAPE
        ld bc, 6*32
        call copy
        ld de, COLORS
        ld bc, 32
        ld a, 0xf0              ; white
        call fill
        ld de, COLORS+48/8      ; the digits yellow
        ld bc, 2
        ld a, 0xb0
        call fill
        ld de, COLORS+GROUND/8
        ld bc, 1
        ld a, 0xc2
        call fill
        call hide
        ; The picture on, and its interrupts.
        ld a, 0xe2
        out (VCTRL), a
        ld a, 0x81
        out (VCTRL), a
        ret

; No sprites but for the rocks.
hide:
        ld a, NOWHERE
        ld (SHOT_S), a
        ld (SHIP_S), a
        ld a, 208               ; the end of the list
        ld (LIST+LIST_N-1), a
        xor a
        ld (SHOT_Y), a
        ret

; An empty sky with stars, and the ground.
sky:
        ld de, SCREEN
        ld bc, 23*32
        ld a, 32
        call fill
        ld de, SCREEN+23*32
        ld bc, 32
        ld a, GROUND
        call fill
        ld b, 40
sky_1:  call random             ; a place in the rows 1 to 16
        ld e, l
        ld a, h
        and 1
        ld d, a
        ld hl, SCREEN+32
        add hl, de
        call place
        ld a, b                 ; one of three
        and 3
        jr z, sky_2
        dec a
sky_2:  rlca
        rlca
        rlca
        add a, STAR
        out (VDATA), a
        djnz sky_1
        ret

; The stars change their colors in turn.
twinkle:
        ld hl, COLORS+STAR/8
        call place
        ld a, (COUNT)
        rrca
        rrca
        rrca
        rrca
        ld b, 3
twinkle_1:
        push af
        and 3
        ld hl, shades
        add a, l
        ld l, a
        ld a, (hl)
        out (VDATA), a
        pop af
        inc a
        djnz twinkle_1
        ret

; The top row.
status:
        xor a
        ld (NEWS), a
        ld hl, t_status
        ld de, SCREEN
        call print
        ld hl, SCREEN+7
        call place
        ld hl, SCORE+1
        call digits
        ld hl, SCREEN+18
        call place
        ld hl, BEST+1
        call digits
        ld hl, SCREEN+30
        call place
        ld a, (LIVES)
        add a, '0'
        out (VDATA), a
        ret

; Two bytes in decimal, the upper one at HL.
digits:
        call digits_1
        dec hl
digits_1:
        ld a, (hl)
        rrca
        rrca
        rrca
        rrca
        call digit
        ld a, (hl)
digit:  and 15
        add a, '0'
        out (VDATA), a
        ret

; To write to the video memory from HL on.
place:
        ld a, l
        out (VCTRL), a
        ld a, h
        or 0x40
        out (VCTRL), a
        ret

; BC bytes from HL to the video memory at DE.
copy:
        ex de, hl
        call place
        ex de, hl
copy_1: ld a, (hl)
        out (VDATA), a
        inc hl
        dec bc
        ld a, b
        or c
        jr nz, copy_1
        ret

; BC times A to the video memory at DE.
fill:
        push af
        ex de, hl
        call place
        pop af
        ld e, a
fill_1: ld a, e
        out (VDATA), a
        dec bc
        ld a, b
        or c
        jr nz, fill_1
        ret

; The text at HL, up to a 0, to the video memory at DE.
print:
        ex de, hl
        call place
print_1:
        ld a, (de)
        or a
        ret z
        out (VDATA), a
        inc de
        jr print_1

; ---- The sound ---------------------------------------------------------------

; Register A of the AY becomes E.
ay:
        out (AYREG), a
        ld a, e
        out (AYDATA), a
        ret

sound:
        ld bc, 0x0e00
sound_1:
        ld a, c
        ld e, 0
        call ay
        inc c
        djnz sound_1
        ret

; The tune: the melody on channel A, the bass on B.
music:
        ld hl, PART
        ld a, (TEMPO)
        add a, (hl)
        ld (hl), a
        jr nc, music_3
        ld a, (STEP)
        ld c, a
        ld b, 0
        inc a
        cp STEPS
        jr c, music_1
        xor a
music_1:
        ld (STEP), a
        ld hl, MELODY
        add hl, bc
        ld a, (hl)
        or a
        jr z, music_2
        ld d, 0
        call note
        ld a, 13
        ld (LOUD_A), a
music_2:
        ld hl, BASS
        add hl, bc
        ld a, (hl)
        or a
        jr z, music_3
        ld d, 2
        call note
        ld a, 12
        ld (LOUD_B), a
music_3:
        ; The notes ring out.
        ld a, (COUNT)
        and 3
        jr nz, music_4
        ld hl, LOUD_A
        call softer
        inc hl
        call softer
music_4:
        ld a, (LOUD_A)
        ld e, a
        ld a, 8
        call ay
        ld a, (LOUD_B)
        ld e, a
        ld a, 9
        jp ay

softer: ld a, (hl)
        or a
        ret z
        dec (hl)
        ret

; Note A, from 1, on the channel whose first register is D.
note:
        push bc
        ld hl, PERIODS-2
        ld c, a
        ld b, 0
        add hl, bc
        add hl, bc
        ld e, (hl)
        inc hl
        ld a, d
        call ay
        ld e, (hl)
        ld a, d
        inc a
        call ay
        pop bc
        ret

; Channel C: noise for an explosion, or a tone that falls for a shot.
effects:
        ld hl, NOISE
        ld a, (hl)
        or a
        jr z, effects_1
        dec (hl)
        srl a
        ld e, a
        ld a, 10
        call ay
        ld e, 24
        ld a, 6
        call ay
        ld e, 0x1c              ; tones on A and B, noise on C
        ld a, 7
        jp ay
effects_1:
        ld hl, BEEP
        ld a, (hl)
        or a
        jr z, effects_2
        dec (hl)
        ld b, a
        ld e, a
        ld a, 10
        call ay
        ld a, 13
        sub b
        rlca
        rlca
        rlca
        add a, 30
        ld e, a
        ld a, 4
        call ay
effects_2:
        ld e, (hl)
        ld a, 10
        call ay
        ld e, 0x38              ; three tones
        ld a, 7
        jp ay

; ---- Texts and patterns ------------------------------------------------------

t_name:   db "R O C K F A L L", 0
t_keys:   db "LEFT AND RIGHT TO MOVE", 0
t_fire:   db "FIRE TO PLAY", 0
t_over:   db "GAME OVER", 0
t_status: db " SCORE 0000  BEST 0000  SHIPS 0", 0

stars:  db 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00
        ds 7*8
        db 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00
        ds 7*8
        db 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
        ds 7*8
        db 0xff, 0xff, 0x77, 0xdd, 0x22, 0x88, 0x00, 0x00

        org 0x700
shades: db 0xf0, 0xe0, 0x50, 0x70
