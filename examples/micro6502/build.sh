#!/bin/sh
# Rebuilds rom.bin from rom.s with cc65's assembler and linker.
set -e
cd "$(dirname "$0")"
ca65 -o rom.o rom.s
ld65 -C rom.cfg -o rom.bin rom.o
rm rom.o
