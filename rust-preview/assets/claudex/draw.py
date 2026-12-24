# Draws the Claudex icon; needs `pip install shapely`.
import math,os
from shapely.geometry import Polygon,LineString,Point
from shapely.ops import unary_union
def P(r,a): t=math.radians(a); return (54+r*math.cos(t),54-r*math.sin(t))
def add(p,l,a): t=math.radians(a); return (p[0]+l*math.cos(t),p[1]-l*math.sin(t))
def soft(g,o,i): return g.buffer(-o,quad_segs=24).buffer(o+i,quad_segs=24).buffer(-i,quad_segs=24)
def d(g):
    o=''
    for p in (g.geoms if hasattr(g,'geoms') else [g]):
        for r in [p.exterior,*p.interiors]:
            c=list(r.simplify(.015).coords)[:-1]; o+='M'+'L'.join(f'{x:.2f} {y:.2f}' for x,y in c)+'Z'
    return o
def shapes(R=42,rnd=7,gap=6.2,r1=22,out=1.5,taper=0,nw=4.6,hub=5,nlen=None,air=2.2):
    k=rnd/math.cos(math.pi/6); hexa=Polygon([P(R-k,90+60*i) for i in range(6)]).buffer(rnd,quad_segs=24)
    cuts=[]
    for i in range(6):
        a=90+60*i; c=P(r1,a)
        cuts.append(LineString([(54,54),c,add(c,45,a-60)]).buffer(gap/2,cap_style='flat',join_style='mitre'))
        if taper: cuts.append(Polygon([add(P(0,0),gap/2,a+90),add(c,gap/2+taper,a+90),add(c,gap/2+taper,a-90),add(P(0,0),gap/2,a-90)]))
    nl=nlen or r1+gap/2; tip=P(nl-nw*.35,30); need=unary_union([Point(54,54).buffer(hub,quad_segs=32),Polygon([add((54,54),nw*.62,120),add(tip,nw*.35,120),add(tip,nw*.35,-60),add((54,54),nw*.62,-60)]).buffer(.0),Point(tip).buffer(nw*.35)])
    ink=hexa.difference(unary_union(cuts)).difference(need.buffer(air))
    ink=unary_union([soft(p,out,0) for p in ink.geoms if p.area>8])
    return ink,need
L,D,H='#f4efe9','#262321','#e8743b'
def tile(ink,bg,sh,hot=H): return f'<rect width="108" height="108" rx="25" fill="{bg}"/><path fill="{ink}" d="{d(sh[0])}"/><path fill="{hot}" d="{d(sh[1])}"/>'
# Everything the packages use, in assets/. Sizes that end up tiny get a wider
# mark with wider gaps, so that they stay a hexagon and not a smudge.
def picture(size, mark, body=1.0, over=8):
    from PIL import Image, ImageDraw
    n = min(size * over, 4096)
    k = n / 108
    out = Image.new('RGBA', (n, n))
    pen = ImageDraw.Draw(out)
    at = lambda v: ((v - 54) * body + 54) * k
    pen.rounded_rectangle([at(0), at(0), at(108) - 1, at(108) - 1], 25 * body * k, fill=D)
    for shape, colour in zip(mark, (L, H)):
        for p in getattr(shape, 'geoms', [shape]):
            pen.polygon([(at(x), at(y)) for x, y in p.exterior.coords], fill=colour)
    return out.resize((size, size), Image.LANCZOS)
# The mark alone, for places that already have a ground of their own: the tray,
# the menu bar, inside the app. `ink` follows that ground.
def bare(size, mark, ink, over=16):
    from PIL import Image, ImageDraw
    n = min(size * over, 4096)
    x0, y0, x1, y1 = unary_union(mark).bounds
    k = n / max(x1 - x0, y1 - y0)
    at = lambda x, y: ((x - (x0 + x1) / 2) * k + n / 2, (y - (y0 + y1) / 2) * k + n / 2)
    out = Image.new('RGBA', (n, n), ink + '00')
    pen = ImageDraw.Draw(out)
    for shape, colour in zip(mark, (ink, H)):
        for p in getattr(shape, 'geoms', [shape]):
            pen.polygon([at(x, y) for x, y in p.exterior.coords], fill=colour)
    return out.resize((size, size), Image.LANCZOS)
def android(mark, scale=.62):
    paths = ''.join(f'<path android:pathData="{d(s)}" android:fillColor="{c.upper()}"/>\n' for s, c in zip(mark, (L, H)))
    return ('<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="108dp" android:height="108dp" '
            'android:viewportWidth="108" android:viewportHeight="108">\n<group android:scaleX="%s" android:scaleY="%s" '
            'android:pivotX="54" android:pivotY="54">\n%s</group></vector>\n' % (scale, scale, paths))
if __name__ == '__main__':
    here, mark = os.path.dirname(os.path.abspath(__file__)), shapes(out=1.8)
    small = shapes(R=48, gap=8, nw=7, hub=7, air=3, out=1.2)
    assets = os.path.dirname(here)
    for name, ink, ground in (('dark', L, D), ('light', D, L)):
        with open(f'{here}/claudex-{name}.svg', 'w') as out:
            out.write(f'<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 108 108">{tile(ink, ground, mark)}</svg>')
    picture(512, mark).save(f'{assets}/claudex.png')
    for name, ink in (('dark', L), ('light', D)):
        bare(192, mark, ink).save(f'{assets}/claudex-mark-{name}.png')
        bare(32, small, ink).save(f'{assets}/claudex-tray-{name}.png')
    picture(1024, mark, 88 / 108, 4).save(f'{assets}/claudex-macos.png')
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    icons = [picture(n, small if n < 40 else mark, over=16) for n in sizes]
    icons[-1].save(f'{assets}/claudex.ico', sizes=[(n, n) for n in sizes], append_images=icons[:-1])
    res = os.path.join(os.path.dirname(assets), 'android/app/src/main/res/drawable')
    # The launcher crops its icon to the middle; a status bar shows it whole.
    for name, body in (('foreground', android(mark)), ('notice', android(small, 1.08).replace('"108dp"', '"24dp"'))):
        with open(f'{res}/ic_claudex_{name}.xml', 'w', newline='\n') as out:
            out.write(body)
