"""Generate original synthetic uncompressed DDS materials for the real UI demo."""
import math, struct, pathlib, sys
out=pathlib.Path(sys.argv[1]);out.mkdir(parents=True,exist_ok=True)
def write(name, mode):
    w=h=256
    header=[124,0x100f,h,w,w*4,0,1]+[0]*11+[32,0x41,0,32,0xff0000,0xff00,0xff,0xff000000,0x1000,0,0,0,0]
    pixels=bytearray()
    for y in range(h):
        for x in range(w):
            grain=(math.sin(x*.29+y*.12)+math.cos(y*.11-x*.04))*12
            mortar=(x+(32 if (y//32)%2 else 0))%64<3 or y%32<3
            if mode=="color":
                r,g,b=(35,42,44) if mortar else (145+grain,98+grain,57+grain)
            elif mode=="normal":
                r,g,b=(128+50*math.sin(x*.15),128+50*math.cos(y*.2),235)
            elif mode=="rough":
                r=g=b=80+60*((x//32+y//32)%2)+grain
            elif mode=="metal":
                r=g=b=35+180*(math.sin(x*.05)*math.cos(y*.08)>0)
            else:
                ring=abs(math.hypot(x-128,y-128)-66)<3 or abs(x-128)<2 or abs(y-128)<2
                r,g,b=(130,245,65) if ring else (15,23,36)
            pixels.extend(int(max(0,min(255,c))) for c in (b,g,r,255))
    (out/name).write_bytes(b"DDS "+struct.pack("<31I",*header)+pixels)
for name,mode in [("brick_albedo.dds","color"),("brick_normal.dds","normal"),("brick_roughness.dds","rough"),("steel_metal.dds","metal"),("ui_reticle.dds","ui")]:write(name,mode)
