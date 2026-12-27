; The first 128 bytes of the system on the disk. The boot ROM reads it all
; to address 0 and goes there; this moves the rest to its place.
;
; From build.py: CCP, BIOS, and LENGTH, that of all of it.

        ORG 0
        JMP MOVE
        DB 'DL'         ; the BIOS knows a disk with this system by it
MOVE:   LXI H,80H
        LXI D,CCP
        LXI B,LENGTH-80H
LOOP:   MOV A,M
        STAX D
        INX H
        INX D
        DCX B
        MOV A,B
        ORA C
        JNZ LOOP
        JMP BIOS
