; LOAD and SAVE for the BASIC of Ben Eater's 6502 computer, to an SD card
; on port A of its 6522.
;
;   SAVE "NAME"     writes the program in memory to NAME.PRG
;   LOAD "NAME"     reads it back; VERIFY "NAME" compares
;   LOAD "NAME",8,1 loads where the file says instead of as a program
;   LOAD "$"        lists what is on the card, and leaves memory alone
;
; The card is one that a PC reads too: FAT16, with or without a partition
; table. Files are in its root directory, and in the Commodore 64's
; format: two bytes of address, then the program.
;
; build.py assembles this into the blank 8 KB at the start of the ROM, and
; points the ROM's jump table here.

        .setcpu "65C02"
        .macpack longbranch

; The 6522, and what is on its port A

PORTA   = $6001
DDRA    = $6003

SCLK    = $01                   ; to the card
MOSI    = $02
CS_N    = $04
WP      = $20                   ; high: the card is write-protected
CD_N    = $40                   ; low: there is a card
MISO    = $80                   ; from the card

; BASIC's

INDEX   = $22                   ; the error message to print
MEMSIZ  = $37                   ; the top of memory
STATUS  = $90
MSGFLG  = $9D                   ; bit 7: print messages
FNLEN   = $B7
LA      = $B8
SA      = $B9
FA      = $BA
FNADR   = $BB
COLUMN  = $D3                   ; the cursor's
ROW     = $D6
ERROR   = $A447                 ; prints the message at INDEX, and READY
LINPRT  = $BDCD                 ; prints the number in A (high) and X
CHROUT  = $FFD2

; Its error numbers

FILE_NOT_FOUND = 4
MISSING_NAME   = 8

; What this uses of page zero: the tape's and serial bus's of a C64, which
; nothing in this ROM uses

ptr     = $A3                   ; into the buffer
mem     = $A5                   ; into the program
shift   = $A7
tries   = $A8
count   = $A9
end     = $AE                   ; where the program ends
lba     = $B0                   ; the block to read or write, 4 bytes

; What this keeps in the RAM that build.py takes from BASIC

        .segment "VARS"
cmdarg: .res 4                  ; a command's argument, high byte first
hicap:  .res 1                  ; not 0: the card is addressed by block
fatlba: .res 4                  ; where the first FAT starts
rootlba: .res 4                 ; the root directory
datalba: .res 4                 ; and cluster 2
fatsize: .res 2                 ; blocks in a FAT
nfats:  .res 1
rootlen: .res 1                 ; blocks in the root directory
spc:    .res 1                  ; blocks in a cluster
last:   .res 2                  ; the last cluster
cluster: .res 2
next:   .res 2
want:   .res 1                  ; clusters still to find
dirty:  .res 1
name:   .res 11
found:  .res 1                  ; bit 7: a file's entry, bit 6: a free one
slot:   .res 2                  ; the entry, in its block
slotlba: .res 4
old:    .res 2                  ; the first cluster of a replaced file
size:   .res 4
verify: .res 1
sectors: .res 1
start:  .res 2                  ; where the program starts
first:  .res 1

        .segment "BUFFER"
buf:    .res 512

        .code

; ---------------------------------------------------------------- entries

; The jump table's calls, in the order build.py expects them.
        jmp readst
        jmp setlfs
        jmp setnam
        jmp load
        jmp save
        jmp plot

readst: lda STATUS
        rts

setlfs: sta LA
        stx FA
        sty SA
        rts

setnam: sta FNLEN
        stx FNADR
        sty FNADR+1
        rts

; PLOT: where the cursor is, for TAB(, POS( and the comma in PRINT.
plot:   ldx ROW
        ldy COLUMN
        rts

; LOAD: A is 0, or 1 to VERIFY; X and Y are where to load to. Returns the
; end in X and Y.
load:   sta verify
        stx start
        sty start+1
        stz STATUS
        lda FNLEN
        bne :+
        lda #MISSING_NAME
        sec
        rts
:       cmp #1
        bne :+
        lda (FNADR)
        cmp #'$'
        bne :+
        jmp directory
:       jsr parse_name
        jsr mount
        jsr find
        bit found
        bmi :+
        lda #FILE_NOT_FOUND
        sec
        rts
:       lda verify
        bne :+
        ldx #<loading
        ldy #>loading
        jsr message
:       ; Its size, less the address at its start.
        lda size+2
        ora size+3
        bne @big
        sec
        lda size
        sbc #2
        sta count
        lda size+1
        sbc #0
        sta count+1
        bcs :+
        ldx #<e_format          ; shorter than the address
        ldy #>e_format
        jmp fail
@big:   ldx #<e_memory
        ldy #>e_memory
        jmp fail
:       jsr cluster_lba
        jsr read_block
        lda SA
        beq :+
        lda buf
        sta start
        lda buf+1
        sta start+1
:       clc                     ; the end, which has to fit
        lda start
        sta mem
        adc count
        sta end
        lda start+1
        sta mem+1
        adc count+1
        sta end+1
        bcs @big
        lda MEMSIZ
        cmp end
        lda MEMSIZ+1
        sbc end+1
        bcc @big
        lda #<(buf+2)
        sta ptr
        lda #>(buf+2)
        sta ptr+1
        lda spc
        sta sectors
        bra @check
@byte:  lda (ptr)
        ldx verify
        bne @compare
        sta (mem)
        bra @step
@compare:
        cmp (mem)
        beq @step
        lda #$10
        sta STATUS
@step:  inc mem
        bne :+
        inc mem+1
:       inc ptr
        bne @check
        inc ptr+1
@check: lda mem
        cmp end
        bne :+
        lda mem+1
        cmp end+1
        beq @done
:       lda ptr+1               ; at the buffer's end?
        cmp #>(buf+512)
        bne @byte
        jsr next_block
        lda #<buf
        sta ptr
        lda #>buf
        sta ptr+1
        bra @byte
@done:  ldx end
        ldy end+1
        clc
        rts

; Reads the block of the file after the one at `lba`.
next_block:
        dec sectors
        beq :+
        jsr inc_lba
        jmp read_block
:       jsr next_cluster
        jsr cluster_lba
        lda spc
        sta sectors
        jmp read_block

; SAVE: A is where in page zero the start is, X and Y are the end.
save:   stx end
        sty end+1
        tax
        lda 0,x
        sta start
        sta mem
        lda 1,x
        sta start+1
        sta mem+1
        stz STATUS
        lda FNLEN
        bne :+
        lda #MISSING_NAME
        sec
        rts
:       jsr parse_name
        jsr mount
        lda PORTA
        and #WP
        beq :+
        ldx #<e_protect
        ldy #>e_protect
        jmp fail
:       jsr find
        lda found
        bne :+
        ldx #<e_full            ; no room in the directory
        ldy #>e_full
        jmp fail
:       ldx #<saving
        ldy #>saving
        jsr message
        ; The file's size, with the address at its start.
        sec
        lda end
        sbc start
        sta size
        lda end+1
        sbc start+1
        sta size+1
        clc
        lda size
        adc #2
        sta size
        bcc :+
        inc size+1
:       stz size+2
        stz size+3
        ; The clusters it needs: blocks, rounded up, then clusters.
        clc
        lda size
        adc #$FF
        lda size+1
        adc #1
        lsr a
        ldx spc
@half:  cpx #1
        beq :+
        inc a                   ; round up
        lsr a
        pha
        txa
        lsr a
        tax
        pla
        bra @half
:       sta want
        jsr allocate
        lda next                ; the first of them
        sta cluster
        pha
        lda next+1
        sta cluster+1
        pha
        ; The program goes to the card,
        jsr cluster_lba
        lda spc
        sta sectors
        lda #1
        sta first
@block: jsr fill
        jsr write_block
        lda mem
        cmp end
        bne :+
        lda mem+1
        cmp end+1
        beq @written
:       dec sectors
        beq :+
        jsr inc_lba
        bra @block
:       jsr next_cluster
        jsr cluster_lba
        lda spc
        sta sectors
        bra @block
@written:                       ; then the file's entry changes
        ldx #3
:       lda slotlba,x
        sta lba,x
        dex
        bpl :-
        jsr read_block
        lda slot
        sta ptr
        lda slot+1
        sta ptr+1
        ldy #31
        lda #0
:       sta (ptr),y
        dey
        cpy #10
        bne :-
:       lda name,y
        sta (ptr),y
        dey
        bpl :-
        ldy #11
        lda #$20                ; to be archived
        sta (ptr),y
        ldy #16
        lda #$21                ; 1 January 1980: there is no clock
        sta (ptr),y
        ldy #18
        sta (ptr),y
        ldy #24
        sta (ptr),y
        ldy #27
        pla
        sta (ptr),y
        dey
        pla
        sta (ptr),y
        ldy #28
        lda size
        sta (ptr),y
        iny
        lda size+1
        sta (ptr),y
        jsr write_block
        ; and last, the old file's clusters are let go. Cut short before
        ; this, the card still has a whole file: the old one or the new.
        bit found
        bpl :+
        lda old
        sta cluster
        lda old+1
        sta cluster+1
        jsr free_chain
:       clc
        rts

; Fills the buffer with the next of the program, and then zeros.
fill:   lda #<buf
        sta ptr
        lda #>buf
        sta ptr+1
        lda first
        beq @next
        stz first
        lda start
        sta buf
        lda start+1
        sta buf+1
        lda #<(buf+2)
        sta ptr
@next:  lda mem
        cmp end
        bne :+
        lda mem+1
        cmp end+1
        beq @zero
:       lda (mem)
        inc mem
        bne @put
        inc mem+1
        bra @put
@zero:  lda #0
@put:   sta (ptr)
        inc ptr
        bne @next
        inc ptr+1
        lda ptr+1
        cmp #>(buf+512)
        bne @next
        rts

; LOAD "$": lists the files, and goes on with the next statement instead of
; returning to LOAD, which would take what is in memory for a new program.
directory:
        jsr mount
        jsr root
@block: jsr read_block
        jsr buffer_start
@entry: lda (ptr)
        beq @done
        cmp #$E5                ; deleted
        beq @next
        ldy #11
        lda (ptr),y
        and #$0A                ; the card's name, part of a long one, hidden
        bne @next
        jsr list
@next:  jsr next_entry
        bcc @entry
        dec want
        beq @done
        jsr inc_lba
        bra @block
@done:  pla
        pla
        clc
        rts

; Lists the entry at `ptr`.
list:   ldy #0
        stz count               ; the column
@name:  lda (ptr),y
        cmp #' '
        beq :+
        jsr put
:       iny
        cpy #8
        bne @next
        lda (ptr),y
        cmp #' '
        beq @pad                ; no extension
        lda #'.'
        jsr put
@next:  cpy #11
        bne @name
@pad:   lda #' '
        jsr put
        lda count
        cmp #13
        bcc @pad
        ldy #11
        lda (ptr),y
        and #$10
        beq :+
        ldx #<folder
        ldy #>folder
        jmp print
:       ldy #30                 ; its size, in K if it is 64 K or more
        lda (ptr),y
        iny
        ora (ptr),y
        bne @big
        ldy #28
        lda (ptr),y
        tax
        iny
        lda (ptr),y
        jsr number
        bra @end
@big:   ldy #29
        lda (ptr),y
        sta count
        iny
        lda (ptr),y
        lsr a
        ror count
        lsr a
        ror count
        ldx count
        jsr number
        lda #'K'
        jsr CHROUT
@end:   lda #13
        jmp CHROUT
put:    inc count
        phy
        jsr CHROUT
        ply
        rts
; Prints A (high) and X. BASIC's routine leaves none of this file's page
; zero changed.
number: jmp LINPRT

; Prints the text at X and Y if BASIC wants messages: not in a program.
message:
        bit MSGFLG
        bmi print
        rts
print:  stx INDEX
        sty INDEX+1
        ldy #0
:       lda (INDEX),y
        beq :+
        phy
        jsr CHROUT
        ply
        iny
        bne :-
:       rts

; Stops with the error message at X and Y, the way BASIC does.
fail:   stx INDEX
        sty INDEX+1
        jsr deselect
        jmp ERROR

; ------------------------------------------------------------- the files

; Makes `name` of the name given to LOAD or SAVE: eight letters, then
; three, PRG if it has none.
parse_name:
        ldx #10
        lda #' '
:       sta name,x
        dex
        bpl :-
        ldy #0
        ldx #0
        stz want                ; not 0: after the dot
@char:  lda (FNADR),y
        cmp #'.'
        beq @dot
        cmp #'a'
        bcc :+
        cmp #'z'+1
        bcs :+
        and #$DF
:       jsr allowed
        bcs @bad
        ldy want                ; full?
        beq :+
        cpx #11
        bcs @bad
        bra @put
:       cpx #8
        bcs @bad
@put:   sta name,x
        inx
        ldy count
        bra @more
@dot:   lda want
        bne @bad
        cpx #0
        beq @bad
        inc want
        ldx #8
@more:  iny
        cpy FNLEN
        bne @char
        lda want
        bne :+
        ldx #2
@prg:   lda prg,x
        sta name+8,x
        dex
        bpl @prg
:       rts
@bad:   ldx #<e_name
        ldy #>e_name
        jmp fail

; Clear carry if a file's name can have A in it. Keeps Y in `count`.
allowed:
        sty count
        cmp #'!'
        bcc @no
        cmp #$7F
        bcs @no
        ldy #illegal_end-illegal-1
:       cmp illegal,y
        beq @no
        dey
        bpl :-
        clc
        rts
@no:    sec
        rts

; Starts at the root directory: `want` counts its blocks.
root:   ldx #3
:       lda rootlba,x
        sta lba,x
        dex
        bpl :-
        lda rootlen
        sta want
        rts

buffer_start:
        lda #<buf
        sta ptr
        lda #>buf
        sta ptr+1
        rts

; Goes to the next entry; carry set at the end of the block.
next_entry:
        clc
        lda ptr
        adc #32
        sta ptr
        bcc :+
        inc ptr+1
        lda ptr+1
        cmp #>(buf+512)         ; sets carry if it is
:       rts

; Looks for `name`. If it is there, bit 7 of `found` is set, and `cluster`,
; `old` and `size` are the file's; if not, bit 6 is if there is room for
; it. `slot` and `slotlba` say where.
find:   stz found
        jsr root
@block: jsr read_block
        jsr buffer_start
@entry: lda (ptr)
        beq @free
        cmp #$E5
        beq @free
        ldy #11
        lda (ptr),y
        and #$08                ; the card's name, or part of a long one
        bne @next
        dey
:       lda (ptr),y
        cmp name,y
        bne @next
        dey
        bpl :-
        ldy #11
        lda (ptr),y
        and #$10                ; a folder
        beq :+
        ldx #<e_name
        ldy #>e_name
        jmp fail
:       lda #$80
        sta found
        jsr here
        ldy #26
        lda (ptr),y
        sta cluster
        sta old
        iny
        lda (ptr),y
        sta cluster+1
        sta old+1
        iny
        ldx #0
:       lda (ptr),y
        sta size,x
        iny
        inx
        cpx #4
        bne :-
        rts
@free:  bit found
        bvs :+
        lda #$40
        sta found
        jsr here
:       lda (ptr)
        beq @done               ; none after this
@next:  jsr next_entry
        bcc @entry
        dec want
        beq @done
        jsr inc_lba
        bra @block
@done:  rts

; Notes where the entry at `ptr` is.
here:   lda ptr
        sta slot
        lda ptr+1
        sta slot+1
        ldx #3
:       lda lba,x
        sta slotlba,x
        dex
        bpl :-
        rts

; ------------------------------------------------------------ the FAT16

; Starts the card, and finds what is where on it.
mount:  jsr start_card
        stz lba
        stz lba+1
        stz lba+2
        stz lba+3
        jsr read_block
        jsr is_volume
        bcc @volume
        lda buf+510             ; a partition table: take the first
        cmp #$55
        bne @bad
        ldx #3
:       lda buf+$1C6,x
        sta lba,x
        dex
        bpl :-
        jsr read_block
        jsr is_volume
        bcc @volume
@bad:   ldx #<e_format
        ldy #>e_format
        jmp fail
@volume:
        lda buf+$0D
        jeq @bad
        sta spc
        lda buf+$10
        jeq @bad
        sta nfats
        lda buf+$16
        sta fatsize
        lda buf+$17
        sta fatsize+1
        ora fatsize
        jeq @bad               ; FAT32
        ; The FATs are after the reserved blocks.
        clc
        lda lba
        adc buf+$0E
        sta fatlba
        lda lba+1
        adc buf+$0F
        sta fatlba+1
        lda lba+2
        adc #0
        sta fatlba+2
        lda lba+3
        adc #0
        sta fatlba+3
        ; The root directory is after the FATs.
        ldx #3
:       lda fatlba,x
        sta rootlba,x
        dex
        bpl :-
        ldy nfats
@fat:   clc
        lda rootlba
        adc fatsize
        sta rootlba
        lda rootlba+1
        adc fatsize+1
        sta rootlba+1
        bcc :+
        inc rootlba+2
        bne :+
        inc rootlba+3
:       dey
        bne @fat
        ; Its length: 16 entries to a block.
        lda buf+$12
        cmp #$10
        jcs @bad
        sta shift
        lda buf+$11
        ldx #4
:       lsr shift
        ror a
        dex
        bne :-
        sta rootlen
        ; The files' clusters are after that.
        clc
        adc rootlba
        sta datalba
        ldx #1
:       lda rootlba,x
        adc #0
        sta datalba,x
        inx
        txa
        eor #4                  ; leaves carry alone
        bne :-
        ; How many: the blocks left, by the blocks in a cluster.
        lda buf+$13
        ldx buf+$14
        stz count
        stz count+1
        bne :+
        cmp #0
        bne :+
        lda buf+$22
        sta count
        lda buf+$23
        sta count+1
        ldx buf+$21
        lda buf+$20
:       sta last
        stx last+1
        clc                     ; add the volume's start,
        ldx #0
        ldy #4
        lda last
        adc lba
        sta last
        lda last+1
        adc lba+1
        sta last+1
        lda count
        adc lba+2
        sta count
        lda count+1
        adc lba+3
        sta count+1
        sec                     ; and take away the clusters'
        lda last
        sbc datalba
        sta last
        lda last+1
        sbc datalba+1
        sta last+1
        lda count
        sbc datalba+2
        sta count
        lda count+1
        sbc datalba+3
        sta count+1
        lda spc
:       lsr a
        beq :+                  ; spc was 1, or is now
        lsr count+1
        ror count
        ror last+1
        ror last
        bra :-
:       lda last                ; fewer than 4085 make a FAT12
        cmp #<4085
        lda last+1
        sbc #>4085
        jcc @bad
        inc last                ; the first is number 2
        bne :+
        inc last+1
:       rts

; Carry clear if the buffer has the first block of a FAT volume.
is_volume:
        lda buf
        cmp #$EB
        beq :+
        cmp #$E9
        bne @no
:       lda buf+$0B             ; of blocks of 512
        bne @no
        lda buf+$0C
        cmp #2
        bne @no
        clc
        rts
@no:    sec
        rts

; Sets `lba` to the first block of `cluster`.
cluster_lba:
        sec
        lda cluster
        sbc #2
        sta lba
        lda cluster+1
        sbc #0
        sta lba+1
        bcc @bad
        lda last
        cmp cluster
        lda last+1
        sbc cluster+1
        bcs :+
@bad:   ldx #<e_format          ; the FAT leads nowhere
        ldy #>e_format
        jmp fail
:       stz lba+2
        stz lba+3
        lda spc
:       lsr a
        beq :+
        asl lba
        rol lba+1
        rol lba+2
        bra :-
:       clc
        lda lba
        adc datalba
        sta lba
        lda lba+1
        adc datalba+1
        sta lba+1
        lda lba+2
        adc datalba+2
        sta lba+2
        lda lba+3
        adc datalba+3
        sta lba+3
        rts

; Sets `cluster` to the one after it.
next_cluster:
        jsr read_fat
        jsr fat_entry
        lda (ptr)
        sta cluster
        ldy #1
        lda (ptr),y
        sta cluster+1
        rts

; Reads the block of the FAT that `cluster` is in.
read_fat:
        jsr fat_block
        jmp read_block

fat_block:
        clc
        lda fatlba
        adc cluster+1
        sta lba
        ldx #1
:       lda fatlba,x
        adc #0
        sta lba,x
        inx
        txa
        eor #4
        bne :-
        rts

; Sets `ptr` to the entry of `cluster` in the buffer.
fat_entry:
        lda cluster
        asl a
        sta ptr                 ; the buffer is at the start of a page
        lda #>buf
        adc #0
        sta ptr+1
        rts

; Writes the FAT's block in the buffer to each FAT, if it was changed.
; `lba` is where it was read from.
write_fat:
        lda dirty
        beq @done
        stz dirty
        lda nfats
        sta count
@fat:   jsr write_block
        clc
        lda lba
        adc fatsize
        sta lba
        lda lba+1
        adc fatsize+1
        sta lba+1
        bcc :+
        inc lba+2
        bne :+
        inc lba+3
:       dec count
        bne @fat
@done:  rts

; Makes a chain of `want` free clusters, `next` its first. It is made from
; its end, going down from the card's last cluster: the entry of each is
; known when it is found.
allocate:
        lda #$FF                ; the end of the chain
        sta next
        sta next+1
        stz dirty
        lda last
        sta cluster
        lda last+1
        sta cluster+1
@block: jsr read_fat
@entry: jsr fat_entry
        ldy #1
        lda (ptr)
        ora (ptr),y
        bne @down
        lda next
        sta (ptr)
        lda next+1
        sta (ptr),y
        sty dirty
        lda cluster
        sta next
        lda cluster+1
        sta next+1
        dec want
        beq write_fat
@down:  lda cluster
        bne :+
        dec cluster+1
:       dec cluster
        jsr in_range
        bcs @full
        lda cluster
        cmp #$FF                ; into the block before?
        bne @entry
        jsr write_fat
        bra @block
@full:  jsr write_fat
        lda next                ; give back what there was
        sta cluster
        lda next+1
        sta cluster+1
        jsr free_chain
        ldx #<e_full
        ldy #>e_full
        jmp fail

; Frees `cluster` and those after it.
free_chain:
        stz dirty
@block: jsr in_range
        jcs write_fat
        jsr read_fat
@entry: jsr fat_entry
        lda cluster+1
        sta next                ; the block of the FAT
        lda (ptr)
        sta cluster
        ldy #1
        lda (ptr),y
        sta cluster+1
        lda #0
        sta (ptr)
        sta (ptr),y
        sty dirty
        jsr in_range
        bcs @done
        lda cluster+1
        cmp next
        beq @entry
        jsr write_fat
        bra @block
@done:  jmp write_fat

; Carry clear if `cluster` is one of the card's.
in_range:
        lda cluster+1
        bne :+
        lda cluster
        cmp #2
        bcc @no
:       lda last
        cmp cluster
        lda last+1
        sbc cluster+1
        bcc @no
        clc
        rts
@no:    sec
        rts

inc_lba:
        inc lba
        bne :+
        inc lba+1
        bne :+
        inc lba+2
        bne :+
        inc lba+3
:       rts

; -------------------------------------------------------------- the card

; Starts the card in its SPI mode.
start_card:
        lda #MOSI|CS_N
        sta PORTA
        lda #SCLK|MOSI|CS_N
        sta DDRA
        lda PORTA
        and #CD_N
        bne @none
        ldx #10                 ; 80 clocks with the card not selected
:       jsr idle
        dex
        bne :-
        jsr no_arg
        lda #0                  ; to the SPI mode
        ldx #$95
        jsr command
        cmp #1
        bne @none
        lda #1                  ; 3.3 V, and a pattern to send back
        sta cmdarg+2
        lda #$AA
        sta cmdarg+3
        lda #8
        ldx #$87
        jsr command
        ldx #0
        cmp #1
        bne :+                  ; a card from before SDHC
        ldx #4
@echo:  phx
        jsr receive
        plx
        dex
        bne @echo
        ldx #$40                ; say that SDHC is fine
:       stx hicap
        stz count
        stz count+1
@wait:  jsr no_arg
        lda #55                 ; the next is one of the SD card's own
        jsr command_
        lda hicap
        sta cmdarg
        lda #41                 ; start
        jsr command_
        cmp #0
        beq @ready
        inc count
        bne @wait
        inc count+1
        lda count+1
        cmp #4                  ; a few seconds
        bne @wait
@none:  ldx #<e_card
        ldy #>e_card
        jmp fail
@ready: jsr no_arg
        lda hicap
        beq :+
        lda #58                 ; an SDHC card?
        jsr command_
        jsr receive
        and #$40
        sta hicap
        jsr receive
        jsr receive
        jsr receive
:       lda #2                  ; blocks of 512
        sta cmdarg+2
        lda #16
        jsr command_
        jmp deselect

no_arg: stz cmdarg
        stz cmdarg+1
        stz cmdarg+2
        stz cmdarg+3
        rts

; Sends command A, with X its checksum and its last bit. Returns the
; answer, over $7F if there was none, the card still selected.
command_:
        ldx #$FF
command:
        phx
        pha
        jsr deselect
        jsr receive             ; selects it
        pla
        ora #$40
        jsr send
        lda cmdarg
        jsr send
        lda cmdarg+1
        jsr send
        lda cmdarg+2
        jsr send
        lda cmdarg+3
        jsr send
        pla
        jsr send
        lda #10
        sta tries
@wait:  jsr receive
        cmp #$80
        bcc @done
        dec tries
        bne @wait
@done:  rts

; Sends command A for the block at `lba`.
block_command:
        pha
        lda hicap
        beq @bytes
        ldx #3
        ldy #0
:       lda lba,x
        sta cmdarg,y
        iny
        dex
        bpl :-
        bra @send
@bytes: lda lba                 ; times 512
        asl a
        sta cmdarg+2
        lda lba+1
        rol a
        sta cmdarg+1
        lda lba+2
        rol a
        sta cmdarg
        stz cmdarg+3
@send:  pla
        jmp command_

; Reads the block at `lba` into the buffer.
read_block:
        lda #17
        jsr block_command
        cmp #0
        bne @bad
        ldy #16                 ; the card has 100 ms to find it
        ldx #0
@wait:  phx
        phy
        jsr receive
        ply
        plx
        cmp #$FE
        beq @data
        cmp #$FF
        bne @bad
        dex
        bne @wait
        dey
        bne @wait
@bad:   ldx #<e_read
        ldy #>e_read
        jmp fail
@data:  jsr buffer_start
@byte:  jsr receive
        sta (ptr)
        inc ptr
        bne @byte
        inc ptr+1
        lda ptr+1
        cmp #>(buf+512)
        bne @byte
        jsr receive             ; the checksum
        jsr receive
        jmp deselect

; Writes the buffer to the block at `lba`.
write_block:
        lda #24
        jsr block_command
        cmp #0
        bne @bad
        lda #$FF
        jsr send
        lda #$FE
        jsr send
        jsr buffer_start
@byte:  lda (ptr)
        jsr send
        inc ptr
        bne @byte
        inc ptr+1
        lda ptr+1
        cmp #>(buf+512)
        bne @byte
        jsr receive             ; no checksum: the card does not look
        jsr receive
        jsr receive
        and #$1F
        cmp #5
        bne @bad
        ldy #16                 ; it is busy for up to 250 ms
        ldx #0
@wait:  phx
        phy
        jsr receive
        ply
        plx
        cmp #0
        jne deselect
        dex
        bne @wait
        dey
        bne @wait
@bad:   ldx #<e_write
        ldy #>e_write
        jmp fail

; Lets go of the card, which needs clocks to let go of its output. Keeps X
; and Y.
deselect:
        lda #MOSI|CS_N
        sta PORTA
idle:   phx
        ldx #8
:       inc PORTA
        dec PORTA
        dex
        bne :-
        plx
        rts

; Sends A to the selected card, highest bit first. SCLK is bit 0: INC
; raises it, and the next bit's store lowers it.
send:   sta shift
        ldx #8
@bit:   lda #0
        asl shift
        bcc :+
        lda #MOSI
:       sta PORTA
        inc PORTA
        dex
        bne @bit
        lda #MOSI
        sta PORTA
        rts

; Receives a byte from the card, selecting it. Unrolled, as this is where
; the time goes: about 20 clocks to a bit.
receive:
        ldx #MOSI
        ldy #MOSI|SCLK
        stx PORTA
        .repeat 8
        sty PORTA
        lda PORTA               ; MISO is bit 7
        asl a
        rol shift
        stx PORTA
        .endrepeat
        lda shift
        rts

        .rodata
prg:    .byte "PRG"
illegal:
        .byte $22, "*+,/:;<=>?[\]|"
illegal_end:
loading: .byte "LOADING", 13, 0
saving: .byte "SAVING", 13, 0
folder: .byte " FOLDER", 13, 0

; BASIC puts "?" before these and " ERROR" after. The last letter has its
; high bit set.
        .macro text string
        .repeat .strlen(string) - 1, i
        .byte .strat(string, i)
        .endrepeat
        .byte .strat(string, .strlen(string) - 1) | $80
        .endmacro
e_card:    text "NO CARD"
e_format:  text "CARD FORMAT"
e_read:    text "CARD READ"
e_write:   text "CARD WRITE"
e_protect: text "WRITE PROTECT"
e_full:    text "CARD FULL"
e_name:    text "FILE NAME"
e_memory:  text "OUT OF MEMORY"
