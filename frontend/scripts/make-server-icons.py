#!/usr/bin/env python3
"""Original craftd badges. Usage: make-server-icons.py output_dir [preview.png]."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

INK = '#10142b'
GOLD = '#ffb737'
LIGHT = '#fff6aa'
ICE = '#98efff'
BLUE = '#438bea'
WHITE = '#faffff'


def badge(name, glow):
    image = Image.new('RGB', (32, 32))
    for y in range(32):
        for x in range(32):
            k = max(0, 1 - ((x-15)**2 + (y-13)**2)**0.5/24)**2
            image.putpixel((x, y), tuple(round(b + k*v) for b, v in zip((14, 17, 36), glow)))
    bg = ImageDraw.Draw(image)
    for x, y in [(5, 9), (24, 4), (26, 22), (9, 26), (3, 18), (18, 5)]:
        bg.point((x, y), '#a5b9df')
    bg.line((6, 4, 6, 8), WHITE)
    bg.line((4, 6, 8, 6), WHITE)
    layer = Image.new('RGBA', image.size)
    d = ImageDraw.Draw(layer)
    p, r, e = d.polygon, d.rectangle, d.ellipse
    if name == 'sword':
        p([5,24, 14,15, 17,18, 8,27], '#c36847')
        p([11,17, 23,5, 27,4, 26,10, 15,21], WHITE)
        p([13,19, 26,6, 26,10, 15,21], ICE)
        p([15,20, 26,9, 26,11, 16,21], BLUE)
        p([7,14, 12,15, 18,21, 18,25, 16,24, 7,16], GOLD)
        d.line((8,14,17,23), LIGHT)
        r((11,17,14,20), BLUE)
        r((4,24,7,27), GOLD)
        r((4,24,5,25), LIGHT)
    elif name == 'pickaxe':
        p([4,25, 21,8, 24,11, 7,28], '#c97543')
        d.line((4,25,21,8), GOLD)
        p([6,10, 13,5, 19,5, 26,12, 26,19, 22,26, 22,18, 14,10], BLUE)
        p([6,10, 13,5, 19,5, 26,12, 26,19, 23,23, 24,15, 16,8], '#32eed5')
        d.line((7,9,13,5,19,5,26,12), WHITE)
        r((17,8,22,13), '#17518d')
        r((18,8,21,11), ICE)
    elif name == 'tree':
        p([4,23, 15,20, 27,23, 23,27, 16,29, 8,27], '#985640')
        p([4,23, 15,20, 27,23, 16,26], '#b6f758')
        r((13,13,18,23), '#723540')
        r((14,15,15,22), '#ffad51')
        for x, y in [(9,13),(21,13),(15,8)]:
            e((x-6,y-5,x+6,y+6),'#08756b')
            e((x-6,y-5,x+5,y+3),'#28cf76')
            e((x-5,y-5,x+2,y-2),'#c4fc62')
        for x,y in [(9,12),(21,14),(15,9)]:
            r((x,y,x+1,y+1),'#ff5b50')
    elif name in ('house','castle'):
        r((7,14,24,25),'#b2b6e2')
        r((7,14,16,25),'#fff2c6')
        if name == 'house':
            r((20,7,22,13),'#ffb35a')
            p([3,16,15,4,16,4,28,16],'#a63257')
            p([3,14,15,3,16,3,28,14],'#ff623e')
            d.line((4,14,15,4,16,4,27,14),LIGHT)
        else:
            r((15,3,15,13), WHITE)
            p([16,3,23,5,16,7],'#ff395c')
            for x in [4,21]:
                r((x,10,x+6,25),'#8492cd')
                r((x,10,x+2,25),ICE)
                for i in [0,3,6]:
                    r((x+i,8,x+i,10), WHITE)
                r((x+3,13,x+4,17),INK)
        r((13,19,18,25),INK)
        r((14,18,17,19),INK)
        for x in [9,20]:
            r((x,18,x+1,20), GOLD)
        r((5,26,26,27),'#44d697')
    elif name == 'monster':
        p([5,5,12,10,19,10,26,5,25,20,20,25,11,25,6,20], '#1ca879')
        p([5,5,12,10,19,10,26,5,23,16,8,16], '#bdf53b')
        for x in (8,18):
            r((x,13,x+5,17), INK)
            r((x+2,14,x+3,15), LIGHT)
        r((10,20,21,22),INK)
        for x in (11,18):
            p([x,20,x+2,20,x+1,23],WHITE)
    elif name == 'gem':
        p([3,13,9,6,22,6,28,13,16,27],BLUE)
        p([3,13,9,6,22,6,28,13],ICE)
        p([3,13,11,13,16,27],'#0ad5ed')
        p([11,13,20,13,16,27],ICE)
        p([11,13,16,6,20,13],WHITE)
        p([9,6,16,6,11,13],'#48c0ef')
        d.line((3,13,28,13), WHITE)
    elif name == 'rocket':
        p([4,27,7,17,14,23], '#ff6935')
        p([5,26,10,17,14,21],LIGHT)
        p([4,16,7,12,19,11,19,23,15,27,14,17],'#ff4656')
        p([8,17,18,7,26,5,24,13,14,23],WHITE)
        p([12,21,26,5,24,13,14,23],ICE)
        p([18,7,26,5,24,13],'#ff485a')
        e((14,11,20,17),INK)
        e((15,12,19,16),BLUE)
        r((16,12,17,13),WHITE)
    elif name == 'heart':
        for y, color in [(3,'#9b194f'),(0,'#ff3159')]:
            p([(x,v+y) for x,v in [(4,10),(8,6),(12,6),(16,10),(20,6),(24,6),(28,10),(28,14),(16,26),(4,14)]],color)
        p([5,11,9,7,12,7,15,10,9,16,5,14],'#ff7783')
        r((8,9,11,10), WHITE)
        r((7,11,8,12), WHITE)
    elif name == 'flame':
        p([6,21,6,16,11,9,11,15,16,8,15,3,21,8,22,15,25,12,26,20,22,26,16,28,10,26],'#ff4936')
        p([9,22,13,14,13,19,18,11,23,21,20,26,15,28,11,26],GOLD)
        p([13,25,17,18,20,25,16,28],LIGHT)
    elif name == 'map':
        for x,y,c in [(4,9,LIGHT),(12,6,'#e6a957'),(20,9,LIGHT)]:
            p([x,y,x+7,y-3 if x!=12 else y+3,x+7,y+14 if x!=12 else y+20,x,y+17],c)
        d.line((10,7,14,14,12,18,17,24),BLUE,2)
        p([5,15,8,10,11,12,9,16], '#389567')
        d.line((7,21,19,15),INK)
        for a,b in [(11,17),(17,11)]:
            d.line((19,a,24,b),'#ed3340',2)
    elif name == 'potion':
        r((12,4,19,11),'#d67b48')
        r((13,4,18,5),GOLD)
        r((10,8,21,10),WHITE)
        r((13,11,18,16),ICE)
        e((6,11,25,28),ICE)
        e((8,13,23,26),'#7661b7')
        d.chord((8,13,23,26),0,180,'#e737dd')
        e((8,17,23,21),'#ff9cf5')
        r((10,15,12,17),WHITE)
        r((16,22,17,23),WHITE)
    mask = layer.getchannel('A').filter(ImageFilter.MaxFilter(3))
    image.paste(INK, (0, 0, 32, 32), mask)
    image.paste(layer, mask=layer)
    return image.resize((64,64), Image.Resampling.NEAREST)


if __name__ == '__main__':
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    names = 'sword pickaxe tree house monster gem castle rocket heart flame map potion'
    colors = [(48,118,200),(14,132,142),(10,100,86),(154,80,54),(26,108,52),(50,68,212),
              (76,89,176),(81,62,151),(178,33,81),(181,67,13),(89,104,75),(132,38,172)]
    sheet = Image.new('RGB', (432,144), '#191919')
    for i, (name, glow) in enumerate(zip(names.split(), colors)):
        icon = badge(name, glow)
        icon.save(out / f'{name}.png', optimize=True)
        sheet.paste(icon, ((i % 6)*72+4,(i//6)*72+4))
    if len(sys.argv)>2:
        sheet.resize((864,288), Image.Resampling.NEAREST).save(sys.argv[2])
