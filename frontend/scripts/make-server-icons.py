#!/usr/bin/env python3
"""Draws the preset server icons (original 16x16 pixel art, scaled 4x to 64x64).

Usage: python3 make-server-icons.py <output dir>
Needs Pillow. The icons are original work released with craftd (AGPL-3.0).
"""
import sys
from pathlib import Path

from PIL import Image

N = 16
SCALE = 4


def rgb(h):
    h = h.lstrip('#')
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 255)


def shade(c, f):
    return tuple(max(0, min(255, int(v * f))) for v in c[:3]) + (255,)


class Canvas:
    def __init__(self, bg):
        self.bg = rgb(bg)
        self.px = [[None] * N for _ in range(N)]

    def set(self, x, y, c):
        if 0 <= x < N and 0 <= y < N:
            self.px[y][x] = rgb(c) if isinstance(c, str) else c

    def rect(self, x0, y0, x1, y1, c):
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                self.set(x, y, c)

    def line(self, x0, y0, x1, y1, c):
        dx, dy = abs(x1 - x0), -abs(y1 - y0)
        sx, sy = (1 if x0 < x1 else -1), (1 if y0 < y1 else -1)
        err = dx + dy
        while True:
            self.set(x0, y0, c)
            if x0 == x1 and y0 == y1:
                break
            e2 = 2 * err
            if e2 >= dy:
                err += dy
                x0 += sx
            if e2 <= dx:
                err += dx
                y0 += sy

    def art(self, rows, palette, ox=0, oy=0):
        for y, row in enumerate(rows):
            for x, ch in enumerate(row):
                if ch != '.':
                    self.set(x + ox, y + oy, palette[ch])

    def image(self):
        img = Image.new('RGBA', (N, N))
        for y in range(N):
            for x in range(N):
                c = self.px[y][x] or self.bg
                # Soft frame and a light top edge, like an item slot.
                if x in (0, N - 1) or y in (0, N - 1):
                    c = shade(self.bg, 0.6)
                elif self.px[y][x] is None and (x in (1, N - 2) or y in (1, N - 2)):
                    c = shade(self.bg, 1.15 if (x == 1 or y == 1) else 0.85)
                img.putpixel((x, y), c)
        return img.resize((N * SCALE, N * SCALE), Image.NEAREST)


def sword():
    c = Canvas('#35507a')
    for i in range(8):
        c.set(13 - i, 2 + i, '#f2f7fb')
        c.set(12 - i, 2 + i, '#b9c9d8')
        c.set(14 - i, 2 + i, '#7f93a8')
    c.set(14, 2, '#7f93a8')
    c.line(3, 8, 7, 12, '#e8b53a')
    c.line(3, 9, 6, 12, '#b88a1c')
    c.line(4, 11, 2, 13, '#7a4a21')
    c.line(5, 11, 3, 13, '#5c3817')
    c.set(1, 14, '#e8b53a')
    c.set(2, 14, '#b88a1c')
    return c


def pickaxe():
    c = Canvas('#3e5c4b')
    c.line(3, 13, 11, 5, '#8a5a2b')
    c.line(4, 13, 12, 5, '#5f3c1a')
    head = '#c5ced6'
    dark = '#7b8791'
    for p in [(5, 4), (6, 3), (7, 3), (8, 2), (9, 2), (10, 2), (11, 3), (12, 3), (13, 4), (13, 5), (14, 6), (14, 7)]:
        c.set(*p, head)
    for p in [(6, 4), (7, 4), (8, 3), (9, 3), (10, 3), (11, 4), (12, 4), (12, 5), (13, 6), (13, 7)]:
        c.set(*p, dark)
    c.set(4, 5, head)
    c.set(5, 5, dark)
    return c


def tree():
    c = Canvas('#5b94c4')
    g1, g2, g3 = '#2f8f3c', '#3fae4c', '#1f6e2c'
    c.art(
        [
            '.....aaaa.....',
            '...aabbbbaa...',
            '..abbbbbbbba..',
            '..abbbbbbbbc..',
            '.abbbbbbbbbbc.',
            '.abbbbbbbbbbc.',
            '..abbbbbbbbc..',
            '..accbbbbccc..',
            '....cccccc....',
        ],
        {'a': g3, 'b': g1, 'c': g3},
        1,
        1,
    )
    # light dots in the crown
    for p in [(5, 3), (9, 4), (7, 6), (4, 6), (10, 7)]:
        c.set(*p, g2)
    c.rect(7, 10, 8, 13, '#7a4a21')
    c.rect(8, 10, 8, 13, '#5c3817')
    c.rect(2, 14, 13, 14, '#4b7d3a')
    return c


def house():
    c = Canvas('#79b0d8')
    c.rect(1, 14, 14, 14, '#4f8f3c')
    # roof
    roof, roof_d = '#b5483a', '#8a3328'
    for i in range(6):
        c.rect(7 - i - 1, 3 + i, 8 + i + 1, 3 + i, roof if i % 2 == 0 else roof_d)
    c.rect(2, 8, 13, 8, roof_d)
    # walls
    c.rect(3, 9, 12, 13, '#e9d9ae')
    c.rect(3, 9, 3, 13, '#cdbb8c')
    c.rect(12, 9, 12, 13, '#cdbb8c')
    # door and window
    c.rect(7, 10, 8, 13, '#7a4a21')
    c.set(8, 12, '#e8b53a')
    c.rect(4, 10, 5, 11, '#8fd3ee')
    c.rect(10, 10, 11, 11, '#8fd3ee')
    c.set(4, 10, '#d9f3fb')
    c.set(10, 10, '#d9f3fb')
    # chimney
    c.rect(10, 2, 11, 5, '#8a8a8a')
    return c


def monster():
    """A green block face: sleepy slit eyes and a zigzag mouth (not a creeper)."""
    c = Canvas('#2f4a34')
    g, gd, gl = '#6cc24a', '#4a9a35', '#8fdc6a'
    c.rect(2, 2, 13, 13, g)
    for x in range(2, 14):
        for y in range(2, 14):
            if (x * 7 + y * 13) % 5 == 0:
                c.set(x, y, gd)
            elif (x * 11 + y * 3) % 7 == 0:
                c.set(x, y, gl)
    # eyes: X shapes
    for ox in (4, 9):
        for d in range(3):
            c.set(ox + d, 4 + d, '#10200f')
            c.set(ox + 2 - d, 4 + d, '#10200f')
    # zigzag mouth
    for i, x in enumerate(range(4, 12)):
        c.set(x, 10 + (i % 2), '#10200f')
    c.rect(5, 12, 10, 12, '#10200f') if False else None
    return c


def gem():
    c = Canvas('#2a2f4f')
    c.art(
        [
            '..aabbbbcc..',
            '.aabbbbbbcc.',
            'aaabbbbbbccc',
            'dddddddddddd',
            '.deeeeffffg.',
            '..deeeffffg.',
            '...deeefffg.',
            '....deeeffg.',
            '.....deefg..',
            '......dfg...',
        ],
        {
            'a': '#c9fbff',
            'b': '#8ff0f5',
            'c': '#46c6d6',
            'd': '#2a9fb5',
            'e': '#5fe0ea',
            'f': '#37bccb',
            'g': '#1d7f95',
        },
        2,
        3,
    )
    c.set(5, 4, '#ffffff')
    c.set(4, 5, '#ffffff')
    return c


def castle():
    c = Canvas('#7fb6df')
    stone, stone_d, stone_l = '#9a9fa8', '#6f747d', '#bcc1c8'
    c.rect(1, 14, 14, 14, '#4f8f3c')
    # towers
    for x0 in (2, 11):
        c.rect(x0, 5, x0 + 2, 13, stone)
        c.rect(x0 + 2, 5, x0 + 2, 13, stone_d)
        for x in (x0, x0 + 2):
            c.rect(x, 3, x, 4, stone)
        c.set(x0 + 1, 4, stone_d)
        c.rect(x0 + 1, 8, x0 + 1, 9, '#2b2f3a')
    # keep
    c.rect(6, 7, 9, 13, stone_l)
    c.rect(9, 7, 9, 13, stone)
    for x in (6, 8):
        c.rect(x, 6, x, 6, stone_l)
    # gate
    c.rect(7, 10, 8, 13, '#4a2f17')
    c.set(7, 9, '#4a2f17')
    c.set(8, 9, '#4a2f17')
    # flag
    c.rect(7, 3, 7, 5, '#4a2f17')
    c.rect(8, 3, 10, 4, '#d94a3a')
    return c


def rocket():
    c = Canvas('#1d2142')
    for p in [(2, 3), (13, 2), (12, 12), (3, 11), (6, 2), (14, 8)]:
        c.set(*p, '#ffffff')
    body, body_d = '#eef1f5', '#b4bcc8'
    c.art(
        [
            '...aa...',
            '..abba..',
            '..abba..',
            '..abba..',
            '..acca..',
            '..acca..',
            '..abba..',
            '.dabbad.',
            'ddabbadd',
            'd.a..a.d',
        ],
        {'a': body_d, 'b': body, 'c': '#4aa8e8', 'd': '#d94a3a'},
        4,
        1,
    )
    c.rect(7, 11, 8, 12, '#ffb52e')
    c.rect(7, 11, 8, 11, '#ffe27a')
    c.set(7, 13, '#e8642a')
    c.set(8, 13, '#e8642a')
    return c


def heart():
    c = Canvas('#5a2b45')
    c.art(
        [
            '..aaa..aaa..',
            '.abbbaabbba.',
            'abwbbbbbbbba',
            'abwbbbbbbbba',
            'abbbbbbbbbba',
            '.abbbbbbbba.',
            '..abbbbbba..',
            '...abbbba...',
            '....abba....',
            '.....aa.....',
        ],
        {'a': '#a31f34', 'b': '#e5384f', 'w': '#ff9aa8'},
        2,
        3,
    )
    return c


def flame():
    c = Canvas('#3a2a3d')
    c.art(
        [
            '.......a....',
            '......aa....',
            '.....aba..a.',
            '.....abba.aa',
            '....aabbbaba',
            '...aabbcbbba',
            '..aabbccbbba',
            '..abbccddcba',
            '..abbcddddcb',
            '..abbcddddcb',
            '..aabccddcba',
            '...aabbccbaa',
            '....aaabbaa.',
        ],
        {'a': '#d9381e', 'b': '#f58a1f', 'c': '#ffc531', 'd': '#fff2a0'},
        2,
        1,
    )
    return c


def world_map():
    c = Canvas('#6b4f2e')
    paper, paper_d = '#ecd9a6', '#cdb77f'
    c.rect(2, 2, 13, 13, paper)
    c.rect(2, 13, 13, 13, paper_d)
    c.rect(13, 2, 13, 13, paper_d)
    for p in [(2, 2), (13, 2), (2, 13), (13, 13)]:
        c.set(*p, '#8a6a3c')
    c.art(
        [
            '..gg....',
            '.gggg.bb',
            'gggggbbb',
            'ggggbbbg',
            '.gggbbgg',
            '..gbbbgg',
            '...bbggg',
        ],
        {'g': '#5fa24a', 'b': '#5d9ad6'},
        4,
        4,
    )
    # dotted path and a red X
    for p in [(4, 4), (6, 5), (7, 7), (9, 8)]:
        c.set(*p, '#8a4a2b')
    for d in range(3):
        c.set(10 + d, 9 + d, '#d12a2a')
        c.set(12 - d, 9 + d, '#d12a2a')
    return c


def potion():
    c = Canvas('#3b2f5e')
    c.rect(6, 2, 9, 2, '#8a5a2b')
    c.rect(6, 3, 9, 3, '#6a421d')
    c.rect(7, 4, 8, 6, '#cfe9f2')
    c.art(
        [
            '...aaaa...',
            '..abbbba..',
            '.abbbbbba.',
            'abccccccca',
            'abcddddcca',
            'abcdeedcca',
            'abcdddddca',
            '.abcccccca',
            '..aaaaaaa.',
        ],
        {
            'a': '#9fc8d8',
            'b': '#dff3f9',
            'c': '#b04ad6',
            'd': '#c777ec',
            'e': '#ead0fa',
        },
        3,
        6,
    )
    c.rect(4, 8, 4, 9, '#ffffff')
    c.set(11, 3, '#ffe27a')
    c.set(12, 2, '#ffe27a')
    c.set(3, 4, '#ffe27a')
    return c


ICONS = {
    'sword': sword,
    'pickaxe': pickaxe,
    'tree': tree,
    'house': house,
    'monster': monster,
    'gem': gem,
    'castle': castle,
    'rocket': rocket,
    'heart': heart,
    'flame': flame,
    'map': world_map,
    'potion': potion,
}

if __name__ == '__main__':
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    sheet = Image.new('RGBA', (4 * 72, 3 * 72), (24, 24, 27, 255))
    for i, (name, make) in enumerate(ICONS.items()):
        img = make().image()
        img.save(out / f'{name}.png', optimize=True)
        sheet.paste(img, ((i % 4) * 72 + 4, (i // 4) * 72 + 4))
    if len(sys.argv) > 2:
        sheet.resize((sheet.width * 2, sheet.height * 2), Image.NEAREST).save(sys.argv[2])
