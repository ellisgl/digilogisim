;	Says hello. To make a program of it:
;	ASM HELLO, then LOAD HELLO, and type HELLO to run it.
;
bdos	equ	5
print	equ	9
;
	org	100h
	lxi	d,text
	mvi	c,print
	call	bdos
	ret
;
text:	db	'Hello from the Altair$'
	end
