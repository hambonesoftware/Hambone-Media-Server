"""Cinematic, deterministic, wholly synthetic RGB PNG artwork for browser evidence.

No external downloads, font dependencies, copyrighted art, or real media.
A procedural sky, ringed moon, geometric mountains and haze produce useful visual
contrast for hero gradients, portrait crops, and fallback / image-load testing.
"""
import math
import struct
import zlib

def artwork(path, width, height, variant=0):
    def clamp(v):
        return min(255,max(0,round(v)))
    def blend(a,b,t):
        return tuple(a[k]+(b[k]-a[k])*t for k in range(3))
    sky, glow, mountain, foreground = (
        ((17,27,48),(225,134,72),(39,49,64),(14,23,36)) if variant==0
        else ((12,31,47),(85,189,184),(27,68,72),(12,29,39))
    )
    rows=[]
    for y in range(height):
        yn=y/(height-1)
        row=bytearray([0])
        for x in range(width):
            xn=x/(width-1)
            horizon=max(0,1-abs(yn-.62)*2.1)
            color=blend(sky,glow,horizon*.8*(.7+.3*xn))
            dx=(x-width*(.70 if width>height else .52))/height
            dy=yn-.28
            radius=math.hypot(dx,dy)
            moon=.107
            if radius<moon:
                color=blend(glow,(250,229,188),.65)
                if int((yn+.012*math.sin(xn*33))*100)%17<1:
                    color=blend(color,sky,.28)
            if moon+.012<radius<moon+.016 and -.08<dy<.1:
                color=blend(color,glow,.88)
            if ((x*12797+y*7187+variant*2731)%19073)==0 and yn<.36:
                color=(235,225,197)
            ridge=.60-.11*math.sin(xn*9.4+variant*1.7)-.06*math.sin(xn*25)-.025*math.sin(xn*63)
            ridge2=.79-.07*math.sin(xn*14+1)-.06*math.sin(xn*29+variant)
            if yn>ridge:
                color=blend(mountain,glow,max(0,.14-(yn-ridge)*.35))
                if yn-ridge<.007:
                    color=blend(color,glow,.5)
            if yn>ridge2:
                color=blend(foreground,mountain,max(0,.4-(yn-ridge2)))
            grain=(((x*31+y*43+x*y*7)%31)-15)*.35
            row.extend(clamp(v+grain) for v in color)
        rows.append(bytes(row))
    def chunk(tag,data):
        return struct.pack(">I",len(data))+tag+data+struct.pack(">I",zlib.crc32(tag+data)&0xffffffff)
    path.write_bytes(b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">2I5B",width,height,8,2,0,0,0))+chunk(b"IDAT",zlib.compress(b"".join(rows),9))+chunk(b"IEND",b""))
