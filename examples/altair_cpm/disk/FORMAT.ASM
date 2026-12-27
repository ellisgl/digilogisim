;	FORMAT B	makes the disk in drive B ready for CP/M:
;	it is emptied, and gets the system from the disk in drive A,
;	so that it can be started from.
;
;	To change this program:  ED FORMAT.ASM, ASM FORMAT, LOAD FORMAT
;
bdos	equ	5
fcb	equ	5ch		;the drive that was typed
image	equ	1000h		;the system: tracks 0 and 1
;
	org	100h
	lxi	sp,stack
	lda	fcb+1		;"FORMAT B" is a name to CP/M,
	cpi	' '
	jnz	letter
	lda	fcb		;and "FORMAT B:" a drive
	adi	'A'-1
letter:	sta	drive
	cpi	'B'
	jc	usage
	cpi	'E'
	jnc	usage
	sta	which
	lxi	d,ask
	call	print
	mvi	c,1
	call	bdos
	ani	5fh		;a capital
	cpi	'Y'
	jnz	done
;
;	get the system
	mvi	c,0
	mvi	e,1		;known to the BDOS already
	call	seldsk
	xra	a
	sta	track
	lxi	h,image
	shld	where
get:	call	settrk
	xra	a
getsec:	sta	sector
	call	setsec
	call	setdma
	mvi	a,27h		;READ in the BIOS
	call	bios
	ora	a
	jnz	nosys
	call	next
	jnz	getsec
	lda	track
	inr	a
	sta	track
	cpi	2
	jnz	get
;
;	write all the disk
	lda	drive
	sui	'A'
	mov	c,a
	mvi	e,0
	call	seldsk
	mov	a,h
	ora	l
	jz	nodisk
	lxi	h,image
	shld	where
	xra	a
	sta	track
put:	call	settrk
	lda	track
	cpi	2
	jc	putsys
	lxi	h,blank		;from track 2 on it is empty
	shld	where
	mvi	c,128
fill:	mvi	m,0e5h
	inx	h
	dcr	c
	jnz	fill
putsys:	xra	a
putsec:	sta	sector
	call	setsec
	call	setdma
	mvi	c,0
	lda	sector		;read the first ones of tracks 0 to 2 back,
	ora	a		;to notice a disk that is write-protected
	jnz	check
	lda	track
	cpi	3
	jnc	check
	inr	c
check:	mvi	a,2ah		;WRITE
	call	bios
	ora	a
	jnz	failed
	lda	track
	cpi	2
	jc	system
	lhld	where		;the same sector again
	lxi	d,-128
	dad	d
	shld	where
system:	call	next
	jnz	putsec
	mvi	e,'.'
	mvi	c,2
	call	bdos
	lda	track
	inr	a
	sta	track
	cpi	77
	jnz	put
	lxi	d,ready
	jmp	finish
;
usage:	lxi	d,how
	jmp	finish
nosys:	lxi	d,badsys
	jmp	finish
nodisk:	lxi	d,none
	jmp	finish
failed:	lxi	d,bad
finish:	call	print
done:	mvi	c,13		;forget what was on the disks
	call	bdos
	jmp	0
;
;	the next sector's place, and its number: the even ones first,
;	so that there is time between them. Z after the last.
next:	lhld	where
	lxi	d,128
	dad	d
	shld	where
	lda	sector
	adi	2
	cpi	33
	rz
	cpi	32
	rnz
	mvi	a,1
	ora	a
	ret
;
seldsk:	mvi	a,1bh
	jmp	bios
settrk:	lda	track
	mov	c,a
	mvi	b,0
	mvi	a,1eh
	jmp	bios
setsec:	lda	sector
	mov	c,a
	mvi	b,0
	mvi	a,21h
	jmp	bios
setdma:	lhld	where
	mov	b,h
	mov	c,l
	mvi	a,24h
bios:	lhld	1		;the jump at A in the BIOS
	mov	l,a
	pchl
;
print:	mvi	c,9
	jmp	bdos
;
how:	db	'Type FORMAT B to format the disk in drive B$'
ask:	db	'This erases all that is on the disk in drive '
which:	db	'B. Go on (Y/N)? $'
badsys:	db	13,10,'The disk in drive A cannot be read$'
none:	db	13,10,'There is no disk in the drive$'
bad:	db	13,10,'The disk cannot be written: is it write-protected?$'
ready:	db	13,10,'The disk is ready$'
;
drive:	ds	1
track:	ds	1
sector:	ds	1
where:	ds	2
blank:	ds	128
	ds	64
stack:	ds	0
	end
