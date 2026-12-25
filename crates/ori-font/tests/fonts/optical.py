"""Makes optical.ttf: python3 optical.py optical.ttf

Two weights of room in one small font. Its letters are boxes that fill their room from side
to side, so the edge of what is drawn shows how wide the font was when it drew. Both the
room and the box grow with the axes `opsz` and `wght`.
"""

import struct
import sys

EM, WIDE, TALL = 1000, 600, 700
# How much wider a letter is at the end of each axis: the tag, its least, usual and most, and that.
AXES = [(b"opsz", 8, 8, 28, -300), (b"wght", 400, 400, 900, 200)]
LETTERS = "0abc"


def words(*numbers):
    return b"".join(struct.pack(">h" if n < 0 else ">H", n) for n in numbers)


def fixed(number):
    return struct.pack(">i", number << 16)


def box():
    points = [(0, 0), (0, TALL), (WIDE, TALL), (WIDE, 0)]
    across = [b - a for a, b in zip([0] + [p[0] for p in points], [p[0] for p in points])]
    up = [b - a for a, b in zip([0] + [p[1] for p in points], [p[1] for p in points])]
    data = words(1, 0, 0, WIDE, TALL, 3, 0) + bytes([1] * 4) + words(*across, *up)
    return data + bytes(-len(data) % 4)


def variations(count):
    """For each letter and axis, how far its points move, with the four that stand for its room."""
    shifts = [0, 0, 1, 1, 0, 1, 0, 0]
    tuples, deltas = b"", b""
    for n, (_, _, _, _, more) in enumerate(AXES):
        # Words for the way across, and a run of zeros for the way up. No list of points means all.
        moved = bytes([0]) + bytes([0x40 | 7]) + words(*(s * more for s in shifts)) + bytes([0x80 | 7])
        peak = [0x4000 if n == axis else 0 for axis in range(len(AXES))]
        tuples += words(len(moved), 0x8000 | 0x2000) + words(*peak)
        deltas += moved
    letter = words(len(AXES), 4 + len(tuples)) + tuples + deltas
    letter += bytes(len(letter) % 2)
    places = [n * len(letter) // 2 for n in range(count + 1)]
    start = 20 + 2 * len(places)
    head = words(1, 0, len(AXES), 0) + struct.pack(">I", start) + words(count, 0) + struct.pack(">I", start)
    return head + words(*places) + letter * count


def rooms(count):
    """The same for the room alone, which is what shaping goes by."""
    regions = b"".join(words(*(v for axis in range(len(AXES)) for v in ((0, 0x4000, 0x4000) if axis == n else (0, 0, 0)))) for n in range(len(AXES)))
    regions = words(len(AXES), len(AXES)) + regions
    data = words(count, len(AXES), len(AXES), *range(len(AXES))) + words(*(a[4] for a in AXES)) * count
    store = words(1) + struct.pack(">I", 12) + words(1) + struct.pack(">I", 12 + len(regions)) + regions + data
    return words(1, 0) + struct.pack(">IIII", 20, 0, 0, 0) + store


def name():
    texts = {1: "Optical Stand-in", 2: "Regular", 4: "Optical Stand-in", 6: "OpticalStandin", 256: "Optical size", 257: "Weight"}
    records, data = b"", b""
    for number, text in texts.items():
        text = text.encode("utf-16-be")
        records += words(3, 1, 0x409, number, len(text), len(data))
        data += text
    return words(0, len(texts), 6 + len(records)) + records + data


def cmap():
    # A table of ranges, each of one letter, and the one that ends it.
    codes = [ord(c) for c in LETTERS] + [0xFFFF]
    many = len(codes)
    shift = [(n + 1 - c) % 65536 for n, c in enumerate(codes[:-1])] + [1]
    table = words(*codes, 0, *codes, *shift, *([0] * many))
    table = words(4, 14 + len(table), 0, 2 * many, 0, 0, 0) + table
    return words(0, 1, 3, 1) + struct.pack(">I", 12) + table


def font():
    count = len(LETTERS) + 1
    glyph = box()
    axes = b"".join(tag + fixed(low) + fixed(usual) + fixed(high) + words(0, 256 + n) for n, (tag, low, usual, high, _) in enumerate(AXES))
    tables = {
        b"HVAR": rooms(count),
        b"OS/2": words(4, WIDE, 400, 5, *[0] * 11, 0) + bytes(10 + 16) + b"NONE" + words(0x40, 0x30, 0x68, 800, -200, 0, 800, 200) + bytes(8) + words(500, TALL, 0, 32, 1),
        b"cmap": cmap(),
        b"fvar": words(1, 0, 16, 2, len(AXES), 20, 0, 4 + 4 * len(AXES)) + axes,
        b"glyf": glyph * count,
        b"gvar": variations(count),
        b"head": words(1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 3, EM) + bytes(16) + words(0, 0, WIDE, TALL, 0, 8, 2, 0, 0),
        b"hhea": words(1, 0, 800, -200, 0, WIDE, 0, 0, WIDE, 1, 0, 0, 0, 0, 0, 0, 0, 1),
        b"hmtx": words(WIDE, 0) + words(0) * (count - 1),
        b"loca": words(*(n * len(glyph) // 2 for n in range(count + 1))),
        b"maxp": words(1, 0, count, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0),
        b"name": name(),
        b"post": words(3, 0, 0, 0, -100, 50) + bytes(20),
    }
    many = len(tables)
    power = 2 ** (many.bit_length() - 1)
    head = struct.pack(">I", 0x10000) + words(many, power * 16, many.bit_length() - 1, (many - power) * 16)
    at, entries, data = 12 + 16 * many, b"", b""
    for tag, table in tables.items():
        padded = table + bytes(-len(table) % 4)
        total = sum(struct.unpack(f">{len(padded) // 4}I", padded)) % 2**32
        entries += tag + struct.pack(">III", total, at + len(data), len(table))
        data += padded
    return head + entries + data


if __name__ == "__main__":
    with open(sys.argv[1], "wb") as out:
        out.write(font())
