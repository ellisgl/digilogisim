#!/usr/bin/env python3
"""Writes clock.hex, the ROM of clock.ron: what happens on its wires, step by
step, to bring the time from a DS1307 to a MAX7219.

Each 6-bit word is one step:

    bit 0   DIN
    bit 1   DIN comes from SDA instead
    bit 2   CLK
    bit 3   LOAD
    bit 4   SDA let go of (0 pulls it low)
    bit 5   SCL

    python3 examples/displays/clock.py
"""

import pathlib

HERE = pathlib.Path(__file__).resolve().parent
NAMES = ["din", "from_sda", "clk", "load", "sda", "scl"]

CLOCK = 0x68  # the DS1307's address
DASH = 10     # as the MAX7219 decodes it

level = dict.fromkeys(NAMES, 0) | {"scl": 1, "sda": 1}
words = []


def step(**changes):
    level.update(changes)
    words.append(sum(level[name] << bit for bit, name in enumerate(NAMES)))


# ---- The I2C bus ------------------------------------------------------------

def start():
    step(sda=1)
    step(scl=1)
    step(sda=0)
    step(scl=0)


def stop():
    step(sda=0)
    step(scl=1)
    step(sda=1)


def send(byte):
    for bit in range(7, -1, -1):
        step(sda=byte >> bit & 1)
        step(scl=1)
        step(scl=0)
    # The DS1307 acknowledges it.
    step(sda=1)
    step(scl=1)
    step(scl=0)


def acknowledge(more):
    step(sda=0 if more else 1)
    step(scl=1)
    step(scl=0)
    step(sda=1)


# ---- The MAX7219 ------------------------------------------------------------

def shift(value, bits):
    for bit in range(bits - 1, -1, -1):
        step(din=value >> bit & 1, clk=0)
        step(clk=1)
    step(clk=0)


def load():
    step(load=1)
    step(load=0)


def write(register, byte):
    shift(register << 8 | byte, 16)
    load()


def show_nibble(register):
    """Half a byte goes from the DS1307 straight to a digit. It holds the
    bus meanwhile: nothing moves there while SCL is low."""
    shift(register << 4, 12)
    step(from_sda=1)
    for _ in range(4):
        step(scl=1)
        step(clk=1)
        step(scl=0, clk=0)
    step(from_sda=0)
    load()


write(9, 0xFF)   # decode every digit
write(10, 7)     # half as bright as it can be
write(11, 7)     # eight digits
write(15, 0)     # no test
write(12, 1)     # on
write(3, DASH)
write(6, DASH)

start()
send(CLOCK << 1)
send(0)          # from the seconds on
start()
send(CLOCK << 1 | 1)
for tens, ones in ((7, 8), (4, 5), (1, 2)):  # seconds, minutes, hours
    show_nibble(tens)
    show_nibble(ones)
    acknowledge(more=tens != 1)
stop()

assert len(words) <= 1024
words += [words[-1]] * (1024 - len(words))
with open(HERE / "clock.hex", "w") as f:
    f.write("# The steps of clock.ron, written by clock.py.\n")
    for i in range(0, 1024, 32):
        f.write(" ".join(f"{w:02X}" for w in words[i:i + 32]) + "\n")
