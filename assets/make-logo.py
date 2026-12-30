"""Draws the logo: a locked book, for a library only its owner can search. The keyhole is a search lens.

    pip install shapely numpy && python assets/make-logo.py

writes opensearch-logo.svg and, for icons under 40 pixels, the plainer opensearch-logo-small.svg.
Edges wander on purpose, as if cut by hand.
"""
import math
from pathlib import Path

import numpy as np
from shapely.geometry import Polygon, Point
from shapely.ops import unary_union
from shapely import affinity
def curve(P,closed=True,n=24):
    P=np.array([p[:2] for p in P],float); N=len(P); out=[]
    for i in range(N if closed else N-1):
        g=lambda k:P[k%N] if closed else P[min(max(k,0),N-1)]
        a,b,c,d=g(i-1),g(i),g(i+1),g(i+2)
        for t in np.linspace(0,1,n,endpoint=False):
            out.append(.5*((2*b)+(c-a)*t+(2*a-5*b+4*c-d)*t*t+(3*b-a-3*c+d)*t**3))
    if not closed: out.append(P[-1])
    return np.array(out)
def blob(P): return Polygon(curve(P)).buffer(0)
def poly(P): return Polygon(P).buffer(0)
def stroke(P):
    "P: (x,y,width)"
    c=curve(P,False); w=curve([(p[2],0) for p in P],False)[:,0]
    return unary_union([unary_union([Point(*c[i]).buffer(max(w[i]/2,.4)),Point(*c[i+1]).buffer(max(w[i+1]/2,.4))]).convex_hull for i in range(len(c)-1)])
def gouge(x1,y1,x2,y2,w,bend=0):
    "one tapered cut of the tool"
    mx,my=(x1+x2)/2,(y1+y2)/2; dx,dy=x2-x1,y2-y1; L=np.hypot(dx,dy) or 1
    mx+=-dy/L*bend; my+=dx/L*bend
    return stroke([(x1,y1,1.5),(mx,my,w),(x2,y2,1)])
def rough(g,amp=1.8,step=11,seed=1):
    r=np.random.default_rng(seed)
    def ring(R):
        n=max(int(R.length/step),8); ds=np.linspace(0,R.length,n,endpoint=False)+r.uniform(-.25,.25,n)*R.length/n
        return [(R.interpolate(d%R.length).x+r.normal(0,amp*.5),R.interpolate(d%R.length).y+r.normal(0,amp*.5)) for d in ds]
    out=[]
    for q in getattr(g,'geoms',[g]):
        if q.is_empty or q.area<14: continue
        out.append(Polygon(ring(q.exterior),[ring(h) for h in q.interiors if h.length>16]).buffer(0))
    return unary_union(out)
def path(g,fill):
    d=''
    for q in getattr(g,'geoms',[g]):
        if q.is_empty: continue
        for R in [q.exterior,*q.interiors]:
            d+='M'+'L'.join(f'{x:.1f} {y:.1f}' for x,y in list(R.coords)[:-1])+'Z'
    return f'<path fill="{fill}" fill-rule="evenodd" d="{d}"/>'
K, Y, C, W = '#17181c', '#ffd43b', '#ff7a59', '#fffaf0'
U=unary_union
ell=lambda x,y,a,b,r=0:affinity.rotate(affinity.scale(Point(x,y).buffer(1,64),a,b),r)
rot=lambda g,d,o=(256,256):affinity.rotate(g,d,origin=o)
def ground(c,seed):
    P=[(250,14),(392,34),(484,140),(498,268),(462,404),(350,488),(214,494),(84,436),(18,314),(24,168),(108,58)]
    r=np.random.default_rng(seed); return path(rough(blob([(x+r.normal(0,5),y+r.normal(0,5)) for x,y in P]),3,34,seed),c)
def lens(cx,cy,R,L,w1,w2):
    "a keyhole laid on its side: round eye, stem widening to the lower right"
    a=math.radians(45); u=(math.cos(a),math.sin(a)); n=(-u[1],u[0]); s=R*.7; e=R+L
    return U([ell(cx,cy,R,R),poly([(cx+u[0]*s+n[0]*w1,cy+u[1]*s+n[1]*w1),(cx+u[0]*s-n[0]*w1,cy+u[1]*s-n[1]*w1),(cx+u[0]*e-n[0]*w2,cy+u[1]*e-n[1]*w2),(cx+u[0]*e+n[0]*w2,cy+u[1]*e+n[1]*w2)])])
def book(sm):
    # small sizes get a bigger book, lock and keyhole, and none of the fine cuts
    r=lambda g:affinity.scale(affinity.translate(rot(g,-7),-14,-16),*((1.0,1.0) if sm else (.88,.88)),origin=(256,256))
    cover=blob([(112,92),(150,74),(256,72),(372,76),(392,96),(394,256),(392,402),(368,424),(250,428),(140,426),(110,404),(106,250)])
    pages=poly([(150,404),(398,398),(410,408),(410,444),(398,452),(150,456),(130,444),(130,416)])
    back=blob([(108,360),(120,440),(156,470),(280,472),(404,466),(416,456),(400,448),(260,454),(160,452),(136,430),(134,380)])
    lines=[gouge(158,y,404,y-2,4,2) for y in(418,430,442)]
    spine=[gouge(140,100,138,396,8,2)]
    strap=poly([(300,196),(430,194),(432,304),(300,306)])
    plate=blob([(190,150),(300,146),(384,152),(392,250),(384,346),(300,350),(188,344),(180,250)] if sm else [(218,164),(300,160),(376,166),(384,250),(376,336),(300,340),(216,334),(208,250)])
    key=lens(286,236,40,38,11,20) if not sm else lens(268,228,58,46,20,32)
    s=ground(C,21)+path(rough(r(U([back,cover,pages.buffer(6)])),1.8,11,2),K)+path(rough(r(pages.difference(U(lines)) if not sm else pages),1.2,11,3),W)
    if not sm: s+=path(rough(r(U(spine+[gouge(176,104,350,100,7,-2),gouge(176,390,350,386,7,2)])),.8,9,5),C)
    s+=path(rough(r(U([strap,plate]).buffer(9)),1.2,11,6),K)+path(rough(r(U([strap,plate])),1.6,10,6),Y)+path(rough(r(key),1.4,8,7),K)
    if not sm: s+=path(rough(r(U([stroke([(264,240,2),(268,224,7),(284,214,2)])])),.4,5,7),Y)+path(rough(r(U([ell(232,184,6,6),ell(360,184,6,6),ell(232,316,6,6),ell(360,316,6,6)])),.5,5,8),K)
    return s

for name, sm in (('opensearch-logo', False), ('opensearch-logo-small', True)):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">{book(sm)}</svg>\n'
    Path(__file__).with_name(name + '.svg').write_text(svg)
