#!/usr/bin/env python3
"""Writes the ROMs of the tunes in this folder: python3 examples/sound/tune.py

The tune is the start of the Minuet in G major from Anna Magdalena Bach's
notebook (Christian Petzold). A frame is a sixtieth of a second: four steps of
the SN76489's ROM, and eight of the AY-3-8910's.
"""

from pathlib import Path

HERE = Path(__file__).parent
CLOCK = 3_579_545
AY_CLOCK = 1_000_000
FRAMES = 10  # to an eighth note
NAMES = {"c": 0, "d": 2, "e": 4, "f": 5, "g": 7, "a": 9, "b": 11}

# Notes and their length in eighths: a # is a sharp, and - a rest.
MELODY = """
d5 2 g4 1 a4 1 b4 1 c5 1  d5 2 g4 2 g4 2  e5 2 c5 1 d5 1 e5 1 f#5 1  g5 2 g4 2 g4 2
c5 2 d5 1 c5 1 b4 1 a4 1  b4 2 c5 1 b4 1 a4 1 g4 1  f#4 2 g4 1 a4 1 b4 1 g4 1  a4 6
d5 2 g4 1 a4 1 b4 1 c5 1  d5 2 g4 2 g4 2  e5 2 c5 1 d5 1 e5 1 f#5 1  g5 2 g4 2 g4 2
c5 2 d5 1 c5 1 b4 1 a4 1  b4 2 c5 1 b4 1 a4 1 g4 1  a4 2 b4 1 a4 1 g4 1 f#4 1  g4 6
"""
BASS = """
g3 4 a3 2  b3 6  c4 6  b3 6
a3 6  g3 6  d4 2 b3 2 g3 2  d4 2 d3 1 c4 1 b3 1 a3 1
b3 4 a3 2  g3 2 b3 2 g3 2  c4 6  b3 2 c4 1 b3 1 a3 1 g3 1
a3 4 f#3 2  g3 4 b3 2  c4 2 d4 2 d3 2  g3 4 g3 2
"""


def frequency(note):
    """In Hz, or None for a rest."""
    if note == "-":
        return None
    semitone = NAMES[note[0]] + note.count("#") + 12 * (int(note[-1]) + 1)
    return 440 * 2 ** ((semitone - 69) / 12)


def frames(voice):
    """For each frame: the note, and how many frames ago it began."""
    words = voice.split()
    out = []
    for note, eighths in zip(words[::2], words[1::2]):
        out += [(frequency(note), age) for age in range(int(eighths) * FRAMES)]
    return out


def sn76489():
    """A byte for each step."""
    out = []
    voices = [frames(MELODY), frames(BASS)]
    assert len(voices[0]) == len(voices[1])
    for now in zip(*voices):
        writes = []
        for channel, (hz, age) in enumerate(now):
            # A note rings out: 2 dB less every few frames.
            fades = min(15, [1, 4][channel] + age // [4, 6][channel])
            if hz is not None and age == 0:
                period = round(CLOCK / 32 / hz)
                writes += [0x80 | channel << 5 | period & 15, period >> 4]
            if (age % [4, 6][channel] == 0) and len(writes) < 4:
                writes.append(0x90 | channel << 5 | (15 if hz is None else fades))
        # Two notes at once are six bytes: the second one's attenuation can wait.
        waiting = sn76489.waiting + writes
        frame, sn76489.waiting = waiting[:4], waiting[4:]
        # The third tone's attenuator takes up the rest: it stays silent.
        out += frame + [0xDF] * (4 - len(frame))
    return out


sn76489.waiting = []


def ay_3_8910():
    """Two words for each register written: its number, with bit 8 set, and its byte."""
    decay = round(AY_CLOCK / 256 * 0.8)  # seconds that a note of the melody rings
    # Tones on A and B, noise on C; A has the envelope.
    waiting = [(7, 0b011100), (6, 4), (8, 0x10), (11, decay & 255), (12, decay >> 8)]
    out = []
    for now in zip(frames(MELODY), frames(BASS)):
        for channel, (hz, age) in enumerate(now):
            if hz is not None and age == 0:
                period = round(AY_CLOCK / 16 / hz)
                waiting += [(2 * channel, period & 255), (2 * channel + 1, period >> 8)]
                if channel == 0:
                    waiting.append((13, 0))  # the envelope starts anew: down to silence
            if channel == 1 and age % 8 == 0:
                waiting.append((9, 0 if hz is None else max(0, 12 - age // 8)))
        # A tick on every beat, louder on the first of three.
        beat, age = divmod(len(out) // 8, 2 * FRAMES)
        if age < 4:
            waiting.append((10, [9, 6, 3, 0][age] + (2 if beat % 3 == 0 and age < 3 else 0)))
        frame, waiting = waiting[:4], waiting[4:]
        # Register 14 is a port, and may be written at any time.
        frame += [(14, 0)] * (4 - len(frame))
        out += [word for register, byte in frame for word in (0x100 | register, byte)]
    return out


def write(name, words, digits):
    size = 1 << (len(words) - 1).bit_length()
    words = words + [words[-1]] * (size - len(words))
    lines = [" ".join(f"{w:0{digits}x}" for w in words[i : i + 32]) for i in range(0, size, 32)]
    (HERE / name).write_text("\n".join(lines) + "\n")
    print(f"{name}: {size} words")


if __name__ == "__main__":
    write("sn76489.hex", sn76489(), 2)
    write("ay_3_8910.hex", ay_3_8910(), 3)
