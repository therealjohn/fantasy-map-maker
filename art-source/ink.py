# Draws hills, mountains and trees the way a map is drawn by hand: a wobbly pen, a few strokes for shade, a flat wash,
# and nothing at the bottom, where the color thins out into the map. Run from the project folder:
#   python art-source/ink.py OUTPUT_FOLDER
import sys,os,math,numpy as np
from PIL import Image,ImageDraw,ImageFilter
OUT=sys.argv[1] if len(sys.argv)>1 else sys.exit('say where to put the pictures'); os.makedirs(OUT,exist_ok=True)
UP=3; INK=(52,42,32)
rng=None
def seed(n):
    global rng; rng=np.random.default_rng(n)
def wander(n,size,smooth):
    """Slow random wobble, n values."""
    k=max(int(n/smooth),2)+3; p=rng.normal(size=k)*size; t=np.linspace(0,k-3.001,n); i=t.astype(int); f=(t-i)[...]
    f=f*f*(3-2*f); return p[i]*(1-f)+p[i+1]*f
def curve(pts,per=14):
    """A smooth line through points."""
    p=np.array(pts,float); q=np.vstack([2*p[0]-p[1],p,2*p[-1]-p[-2]]); o=[]
    for i in range(1,len(q)-2):
        a,b,c,d=q[i-1:i+3]; t=np.linspace(0,1,per,endpoint=False)[:,None]
        o.append(.5*(2*b+(c-a)*t+(2*a-5*b+4*c-d)*t**2+(3*b-a-3*c+d)*t**3))
    return np.vstack(o+[p[-1:]])
class Sheet:
    def __init__(s,w,h,above=0):
        """above: extra room at the top."""
        s.up=np.array([0,above],float); s.mirror=None; h+=above; s.w,s.h=w,h; s.ink=Image.new('L',(w*UP,h*UP),0); s.dink=ImageDraw.Draw(s.ink)
        s.rgb=np.zeros((h,w,3)); s.a=np.zeros((h,w))
    def to(s,pts):
        p=np.array(pts,float)
        if s.mirror is not None: p[:,0]=2*s.mirror-p[:,0]
        return p+s.up
    def pen(s,pts,width,taper=(.25,.15),strength=1,wobble=1.0):
        """A pen line, thin where it starts and lifts off, pressed unevenly in between."""
        p=s.to(curve(pts)); n=len(p); p=p+np.stack([wander(n,wobble,9),wander(n,wobble,9)],1)
        t=np.linspace(0,1,n); w=np.minimum(1,np.minimum(t/max(taper[0],1e-3),(1-t)/max(taper[1],1e-3)))
        w=width*(.25+.75*w)*(1+wander(n,.22,12))
        for i in range(n-1):
            r=max(w[i]*UP/2,.6)
            for k in np.linspace(0,1,max(int(math.dist(p[i],p[i+1])*UP/max(r*.35,1)),1),endpoint=False):
                x,y=(p[i]*(1-k)+p[i+1]*k)*UP; s.dink.ellipse([x-r,y-r,x+r,y+r],fill=int(255*strength))
        return p
    def erase(s,poly):
        """Whatever stands in front hides the ink behind it."""
        s.dink.polygon([tuple(q) for q in s.to(poly)*UP],fill=0)
    def mask(s,poly,soft=0):
        m=Image.new('L',(s.w*2,s.h*2),0); ImageDraw.Draw(m).polygon([tuple(q) for q in s.to(poly)*2],fill=255)
        m=m.resize((s.w,s.h),Image.LANCZOS)
        if soft: m=m.filter(ImageFilter.GaussianBlur(soft))
        return np.asarray(m)/255
    def wash(s,m,color,over=True):
        c=np.array(color,float); a=m[...,None]
        s.rgb=np.where((s.a+m)[...,None]>0,(s.rgb*s.a[...,None]*(1-a)+c*a)/np.maximum(s.a[...,None]*(1-a)+a,1e-6),0) if over else np.where(a>0,s.rgb*(1-a)+c*a,s.rgb)
        if over: s.a=s.a+m*(1-s.a)
    def mottle(s,amount):
        n=np.asarray(Image.fromarray((rng.random((s.h//9+2,s.w//9+2))*255).astype('uint8')).resize((s.w,s.h),Image.BICUBIC))/255-.5
        s.rgb=s.rgb*(1+n[...,None]*amount)
    def save(s,name,fade=None,ground=.0):
        ink=np.asarray(s.ink.resize((s.w,s.h),Image.LANCZOS))/255*.92
        a=s.a; f=np.ones_like(a)
        if fade is not None:   # fade(x) gives where the wash starts to thin and where it is gone
            y=np.arange(s.h)[:,None]; top,end=fade; f=np.clip((end[None,:]-y)/np.maximum(end-top,1)[None,:],0,1); f=f*f*(3-2*f)
        wash=a*f; ink=ink*np.clip(f*1.7,0,1)
        out=ink+wash*(1-ink); rgb=(np.array(INK)*ink[...,None]+s.rgb*(wash*(1-ink))[...,None])/np.maximum(out,1e-6)[...,None]
        im=np.dstack([np.clip(rgb,0,255),out*255]).round().astype('uint8'); im[im[...,3]<4]=0
        im=Image.fromarray(im); b=im.getbbox(); im=im.crop((max(b[0]-3,0),max(b[1]-3,0),b[2]+3,b[3]+3)); im.save(f'{OUT}/{name}.webp',quality=94,method=6); return im
def hill(name,n,humps,wash=(146,140,74),dark=(98,96,50),light=(180,172,100),w=620,h=330,tufts=0):
    seed(n); s=Sheet(w,h); foot=np.zeros(w)
    for x,y,rx,ry in humps:
        side=rng.uniform(-.12,.12)
        t=np.linspace(-1,1,13); shape=np.cos(t*math.pi/2)**.8
        pts=[(x+rx*(q+side*(1-q*q)),y+ry-ry*v+rng.normal()*2.2) for q,v in zip(t,shape)]
        c=curve(pts); body=np.vstack([c,[(x+rx,y+ry*1.35),(x-rx,y+ry*1.35)]])
        s.erase(body); m=s.mask(body,1.2); s.wash(m,wash)
        sh=[(px+rx*.0,py) for px,py in c if px>x-rx*.05]+[(x+rx,y+ry*1.3),(x+rx*.18,y+ry*1.3),(x+rx*.22,y+ry*.5)]
        s.wash(s.mask(sh,rx*.11)*m*.75,dark,False); li=[(px,py) for px,py in c if x-rx*.75<px<x+rx*.05]+[(x-rx*.05,y+ry*.45),(x-rx*.5,y+ry*.8)]
        s.wash(s.mask(li,rx*.10)*m*.55,light,False)
        s.pen(pts,6.4,(.12,.2),wobble=1.2)
        for k in range(4):                                            # contour strokes down the shaded side
            q=.18+k*.17+rng.normal()*.03; j=np.interp(q,t,range(13)); top=(np.interp(q,t,[p[0] for p in pts]),np.interp(q,t,[p[1] for p in pts]))
            L=ry*rng.uniform(.22,.42); s.pen([(top[0]-3,top[1]+ry*.10),(top[0]+rx*.05,top[1]+ry*.10+L*.5),(top[0]+rx*.13,top[1]+ry*.10+L)],3.8,(.15,.6),.8)
        for k in range(2):
            q=rng.uniform(-.6,-.1); X=x+rx*q; Y=y+ry*rng.uniform(.55,.8); s.pen([(X,Y),(X+rx*.10,Y-ry*.05),(X+rx*.2,Y)],2.2,(.4,.4),.6)
        xs=np.arange(w); d=np.clip(1-((xs-x)/rx)**2,0,1); foot=np.maximum(foot,(y+ry*(.72+.50*d))*(np.abs(xs-x)<rx*1.02))
        for k in range(tufts):
            q=rng.uniform(-.6,.55); X=x+rx*q; Y=y+ry*rng.uniform(.45,.85)
            for e in (-7,0,7): s.pen([(X+e*.35,Y),(X+e*.7,Y-6),(X+e,Y-13+abs(e)*.4)],2.6,(.05,.6),.8)
    s.mottle(.10); foot=np.where(foot==0,1,foot)+wander(w,5,60); return s.save(name,(foot-h*.30,foot))
def mountain(name,n,peaks,wash=(150,134,104),dark=(96,82,64),light=(206,192,158),snow=None,w=640,h=560,crag=.025,spurs=((1,.30),(-1,.40),(1,.62)),sharp=1.08):
    seed(n); s=Sheet(w,h); foot=np.zeros(w)
    for x,y,rx,ry,*lean in peaks:
        lean=lean[0] if lean else 0
        def slope(sign):
            k0=1+sign*lean
            p=[(x,y)]; k=6
            for i in range(1,k+1):
                f=i/k; p.append((x+sign*rx*k0*(f**sharp+rng.normal()*crag),y+ry*(f**.92)+rng.normal()*ry*crag*.72))
            return p
        L,R=slope(-1),slope(1); Lc,Rc=curve(L),curve(R); base=y+ry*1.08
        body=np.vstack([Lc[::-1],Rc,[(x+rx,base),(x-rx,base)]]); s.erase(body); m=s.mask(body,.8); s.wash(m,wash)
        # The ridge wanders down from the top, and one side of it is in shade.
        ridge=[(x,y)]; dx=0
        for i in range(1,7): dx+=rng.normal()*rx*.055+(rx*.05 if i%2 else -rx*.035); ridge.append((x+dx,y+ry*i/6.2))
        rc=curve(ridge); s.wash(s.mask(np.vstack([rc,[(x+rx,base)],Rc[::-1]]),2.5)*m*.85,dark,False)
        s.wash(s.mask(np.vstack([Lc,[(x-rx*.35,base)],[(x-rx*.12,y+ry*.45)]]),7)*m*.45,light,False)
        if snow:
            jag=[(x-rx*.36,y+ry*.36)]+[(x-rx*.36+rx*.72*i/8,y+ry*(.36+(.10 if i%2 else -.03)+rng.normal()*.02)) for i in range(1,8)]+[(x+rx*.36,y+ry*.36)]
            cap=np.vstack([[(x,y-6)],jag[::-1]]); s.wash(s.mask(np.vstack([[(x-rx*.05,y-9),(x+rx*.05,y-9)],jag[::-1]]),1)*m*.95,snow,False)
        for sg,f0 in spurs:                       # smaller ridges on both sides, each with its own shade
            side=Rc if sg>0 else Lc; a=rc[int(f0*(len(rc)-1))]; b=side[int(min(f0+.12,.9)*(len(side)-1))]; q=rng.uniform(.45,.62); st=a*(1-q)+b*q
            sp=[tuple(st)]; X,Y=st
            for i in range(1,5): X+=sg*rx*rng.uniform(.03,.085)*(1 if i%2 else .35); Y+=(base-st[1])*.21; sp.append((X,Y))
            sc=curve(sp); s.wash(s.mask(np.vstack([sc,[(sc[-1][0]+rx*.20,sc[-1][1])],[(st[0]+rx*.10,st[1]+(base-st[1])*.45)]]),3)*m*(.55 if sg<0 else .4),dark,False)
            s.pen(sp,3.2,(.1,.5),.9,1.4)
            for i in range(3):
                g=sc[int((.2+.24*i)*(len(sc)-1))]; e=rx*rng.uniform(.07,.13); s.pen([(g[0]+3,g[1]+2),(g[0]+e*.5,g[1]+e*.5),(g[0]+e,g[1]+e*1.3)],2.2,(.1,.6),.7)
        s.pen(L,7,(.05,.3),wobble=1.4); s.pen(R,8.2,(.05,.3),wobble=1.4); s.pen(ridge,5.2,(.05,.5),.95,1.6)
        for i in range(7):                                             # shade strokes, falling away from the ridge
            f=.12+i*.105; a=rc[int(f*(len(rc)-1))]; r=rx*f*rng.uniform(.34,.58)
            s.pen([(a[0]+4,a[1]+3),(a[0]+r*.5,a[1]+r*.42),(a[0]+r,a[1]+r*1.0)],2.8,(.1,.65),.85)
        for i in range(3):
            f=rng.uniform(.3,.7); a=Lc[int(f*(len(Lc)-1))]; s.pen([(a[0]+rx*.13,a[1]+ry*.02),(a[0]+rx*.10,a[1]+ry*.09),(a[0]+rx*.02,a[1]+ry*.17)],2.2,(.2,.6),.65)
        xs=np.arange(w); d=np.clip(1-np.abs((xs-x)/rx)**1.6,0,1); foot=np.maximum(foot,(y+ry*(.80+.26*d))*(np.abs(xs-x)<rx*1.03))
    s.mottle(.10); foot=np.where(foot==0,1,foot)+wander(w,7,55); return s.save(name,(foot-h*.26,foot))
def pine(name,n,wash=(74,90,48),dark=(46,60,34),light=(112,124,66),h=300,wide=78,tiers=5,lean=0,ragged=0):
    seed(n); w=230; s=Sheet(w,h); x=w/2; top=14; low=h-46
    s.wash(s.mask([(x-6,low-12),(x+6,low-12),(x+7,h-16),(x-7,h-16)],.6),(98,72,48)); s.pen([(x-6,low-6),(x-7,h-18)],3); s.pen([(x+6,low-6),(x+7,h-18)],3.6)
    L,R=[],[]
    for i in range(tiers):
        f=(i+1)/tiers; y=top+(low-top)*f; r=wide*(.22+.78*f)*rng.uniform(.93-ragged,1.07+ragged*.4); inn=wide*(.10+.58*f)
        L+=[(x-r,y+rng.normal()*3)]+([(x-inn,y-7)] if i<tiers-1 else []); R+=[(x+r,y+rng.normal()*3)]+([(x+inn,y-7)] if i<tiers-1 else [])
    bottom=[(x+wide*.45,low+5),(x,low-4),(x-wide*.45,low+5)]
    sway=lambda P:[(a+lean*max(1-(b-top)/(low-top),0)**1.5,b) for a,b in P]
    L,R=sway(L),sway(R); x0=x; x=x+lean
    body=[(x,top)]+R+bottom+L[::-1]; m=s.mask(body,.8); s.erase(np.array(body)); s.wash(m,wash)
    s.wash(s.mask([(x+4,top)]+R+[(x+wide*.3,low+5),(x+8,low),(x+14,(top+low)/2)],5)*m*.85,dark,False); s.wash(s.mask([(x-2,top+16)]+L+[(x-wide*.35,low),(x-wide*.2,(top+low)/2)],6)*m*.5,light,False)
    def edge(side,wd):
        P=[(x,top)]+side
        for a,b in zip(P,P[1:]): s.pen([a,((a[0]+b[0])/2+rng.normal()*1.5,(a[1]+b[1])/2+rng.normal()*1.5),b],wd,(.1,.1),wobble=.7)
    edge(L,4.0); edge(R,4.8); s.pen([L[-1]]+bottom[::-1]+[R[-1]],3.6,(.1,.1)); x=x0+lean*.4
    for i in range(1,tiers):
        y=top+(low-top)*(i+.35)/tiers; r=wide*(.16+.55*i/tiers); s.pen([(x-r*.1,y-6),(x+r*.4,y),(x+r*.8,y+8)],2.8,(.2,.5),.85)
        if i%2: s.pen([(x-r*.7,y+9),(x-r*.4,y+4),(x-r*.15,y+6)],2.2,(.3,.5),.6)
    s.mottle(.12); y=np.full(w,h-14.); return s.save(name,(y-26,y))
def tree(name,n,blobs,wash=(84,96,48),dark=(52,64,34),light=(122,128,68),w=290,h=300):
    seed(n); s=Sheet(w,h); x=w/2; low=max(b[1]+b[2]*(b[3] if len(b)>3 else .9) for b in blobs)+34
    s.wash(s.mask([(x-9,low-70),(x+9,low-70),(x+10,low),(x-10,low)],.6),(104,78,52)); s.pen([(x-9,low-60),(x-8,low-25),(x-12,low)],3.6,(.05,.4)); s.pen([(x+9,low-60),(x+8,low-25),(x+12,low)],4.4,(.05,.4))
    for bx,by,r,*tall in blobs:
        tall=tall[0] if tall else .9
        k=int(5+r/16); pts=[]
        for i in range(k):                                              # a scalloped, cloud-like edge
            a=2*math.pi*i/k+rng.normal()*.08; pts+=[(a-math.pi/k*.45,r*rng.uniform(.95,1.02)),(a+math.pi/k*.45,r*rng.uniform(.95,1.02)),(a+math.pi/k,r*rng.uniform(.83,.88))]
        P=[(bx+math.cos(a)*q*(1-.22*max(tall-1,0)*(1-math.sin(a))),by+math.sin(a)*q*tall) for a,q in pts]; c=curve(P+P[:1]); s.erase(c); m=s.mask(c,.8); s.wash(m,wash)
        s.wash(s.mask([(bx+math.cos(a)*r*1.1,by+math.sin(a)*r*max(tall,1)) for a in np.linspace(-.7,2.5,20)]+[(bx-r*.1,by+r*.25)],r*.16)*m*.85,dark,False)
        s.wash(s.mask([(bx-r*.35+math.cos(a)*r*.42,by-r*.35+math.sin(a)*r*.36) for a in np.linspace(0,6.28,20)],r*.16)*m*.7,light,False)
        s.pen(P+P[:1],4.2,(.03,.03),wobble=.8)
        for i in range(3):
            a=rng.uniform(-.3,1.6); q=r*rng.uniform(.3,.65); X,Y=bx+math.cos(a)*q,by+math.sin(a)*q; s.pen([(X-9,Y-3),(X,Y+4),(X+9,Y-2)],2.6,(.3,.3),.8)
    s.mottle(.12); y=np.full(w,low+4.); return s.save(name,(y-26,y))
# ---- buildings
WALL=(186,168,130); SHADE=(140,122,92); STONE=(160,153,138); STONED=(112,106,96); RED=(146,68,46); REDD=(104,46,34); BROWN=(138,96,56); BROWND=(98,66,40); BLUE=(96,116,150); BLUED=(66,80,110)
def block(s,pts,color,line=3.2,edge=None):
    """A flat side of something: washed, then outlined with one pen line per edge."""
    s.erase(pts); s.wash(s.mask(pts,.6),color); n=len(pts)
    for i in (range(n) if edge is None else edge):
        a,b=pts[i],pts[(i+1)%n]; d=math.dist(a,b)*.012; s.pen([a,((a[0]+b[0])/2+rng.normal()*d,(a[1]+b[1])/2+rng.normal()*d),b],line,(.06,.06),wobble=.45)
def tiles(s,a,b,c,d,rows,line=1.8):
    """Short strokes across a roof whose top edge is a-b and bottom edge is d-c."""
    a,b,c,d=[np.array(p,float) for p in (a,b,c,d)]
    for i in range(1,rows+1):
        f=i/(rows+1); l,r=a*(1-f)+d*f,b*(1-f)+c*f
        for q in np.arange(.12,.9,.24): t=q+rng.normal()*.03; s.pen([l*(1-t)+r*t,l*(1-t-.06)+r*(t+.06)+[0,1.5],l*(1-t-.12)+r*(t+.12)],line,(.2,.3),.7,.3)
def house(s,x,y,w,h,roof=RED,roofd=REDD,wall=WALL,door=True,flip=False,timber=False,chimney=False):
    if flip: s.mirror=x
    f=house_(s,x,y,w,h,roof,roofd,wall,door,timber,chimney); s.mirror=None
    return (2*x-f[1],2*x-f[0],f[2]) if flip else f
def house_(s,x,y,w,h,roof,roofd,wall,door,timber,chimney):
    """x, y is the middle of its foot. The gable faces us, the roof runs back to the right."""
    g=w*.46; l=x-w/2; rh=h*.62; wh=h*.46; dx,dy=w*.54,-h*.10
    block(s,[(l+g,y),(l+g+dx,y+dy),(l+g+dx,y+dy-wh),(l+g,y-wh)],SHADE,edge=(0,1,2))
    block(s,[(l,y),(l+g,y),(l+g,y-wh),(l+g/2,y-wh-rh*.86),(l,y-wh)],wall)
    if timber:
        for q in (.0,.5): s.pen([(l+2,y-wh*(1+q*.9)),(l+g-2,y-wh*(1+q*.9))] if q==0 else [(l+g*.5,y-wh),(l+g*.5,y-wh-rh*.7)],2.6,(.05,.05),.9)
        for q in (.3,.72): s.pen([(l+g+dx*q,y+dy*q),(l+g+dx*q,y+dy*q-wh)],2.4,(.05,.05),.9)
    if chimney: X,Y=l+g/2+dx*.72,y-wh-rh+dy*.72; block(s,[(X-w*.05,Y+h*.12),(X+w*.05,Y+h*.12),(X+w*.05,Y-h*.13),(X-w*.05,Y-h*.13)],STONED,2.4)
    e=w*.05; T=(l+g/2,y-wh-rh); B=(l+g/2+dx,y-wh-rh+dy); a=(l+g+e,y-wh+e); b=(l+g+dx+e,y-wh+dy+e)
    block(s,[T,B,b,a],roof); tiles(s,T,B,b,a,2)
    block(s,[T,(l-e,y-wh+e),(l-e+w*.06,y-wh+e*1.6),(l+g/2,y-wh-rh+w*.09)],roofd,2.6)
    if door: block(s,[(l+g*.34,y),(l+g*.34,y-wh*.62),(l+g*.5,y-wh*.74),(l+g*.66,y-wh*.62),(l+g*.66,y)],(84,60,40),2.2)
    s.pen([(l+g+dx*.45,y+dy*.45-wh*.35),(l+g+dx*.45,y+dy*.45-wh*.65)],4,(.1,.1))
    return l-6,l+g+dx+6,y
def tower(s,x,y,w,h,roof=None,roofd=None,wall=STONE,shade=STONED,rh=None):
    l,r=x-w/2,x+w/2; t=y-h; bow=w*.10
    block(s,[(l,y),(x,y+bow),(r,y),(r,t),(l,t)],wall,edge=(2,4)); s.wash(s.mask([(x+w*.12,y+bow),(r,y),(r,t),(x+w*.12,t)],w*.05),shade,False)
    s.pen([(l,y),(x,y+bow),(r,y)],2.4,(.3,.3),.7)
    if roof:
        rh=rh or w*1.35; o=w*.16; tip=(x,t-rh); s.erase([tip,(r+o,t+4),(l-o,t+4)]); s.wash(s.mask([tip,(r+o,t+4),(x,t+4+bow),(l-o,t+4)],.6),roof); s.wash(s.mask([tip,(r+o,t+4),(x+w*.1,t+4+bow)],w*.05),roofd,False)
        s.pen([tip,(l-o,t+4)],3.4,(.05,.05)); s.pen([tip,(r+o,t+4)],4,(.05,.05)); s.pen([(l-o,t+4),(x,t+4+bow),(r+o,t+4)],3,(.05,.05)); s.pen([(x-w*.05,t-rh*.6),(x-w*.12,t-rh*.2)],1.8)
    else:
        n=3; k=w*1.2/(2*n-1); L=x-w*.6; top=t-k*.9
        pts=[(L,t+k*.8)]+sum([[(L+2*i*k,top),(L+(2*i+1)*k,top),(L+(2*i+1)*k,t),(L+(2*i+2)*k,t)] for i in range(n)],[])[:-2]+[(L+w*1.2,t+k*.8)]
        block(s,pts,wall,2.8)
    s.pen([(x-w*.08,t+h*.30),(x-w*.08,t+h*.30+min(h*.16,15))],4.6,(.1,.1))
    for i in range(3): X=x+rng.uniform(-.38,.1)*w; Y=t+h*rng.uniform(.5,.9); s.pen([(X,Y),(X+w*.10,Y+1),(X+w*.18,Y)],1.8,(.3,.3),.6)
    return l-6,r+6,y+bow
def wall(s,x0,y0,x1,y1,h,color=STONE):
    block(s,[(x0,y0),(x1,y1),(x1,y1-h),(x0,y0-h)],color,2.8); n=max(int(math.dist((x0,y0),(x1,y1))/15),2)
    for i in range(0,n,2): f=i/n+.25/n; g=(i+1)/n; X0,X1=x0+(x1-x0)*f,x0+(x1-x0)*g; Y0,Y1=y0+(y1-y0)*f-h,y0+(y1-y0)*g-h; block(s,[(X0,Y0+1),(X0,Y0-8),(X1,Y1-8),(X1,Y1+1)],color,2.2)
    for i in range(int(n*1.2)): f=rng.random(); X=x0+(x1-x0)*f*.9; Y=y0+(y1-y0)*f-h*rng.uniform(.2,.75); s.pen([(X,Y),(X+9,Y+1)],1.7,(.3,.3),.6)
    return min(x0,x1)-6,max(x0,x1)+6,max(y0,y1)
def finish(s,name,feet,soft=20):
    foot=np.zeros(s.w); xs=np.arange(s.w)
    for l,r,y in feet: foot=np.maximum(foot,y*((xs>=l)&(xs<=r)))
    foot=np.where(foot==0,foot.max(),foot)+6+s.up[1]; s.mottle(.08); return s.save(name,(foot-soft,foot))
def scene(name,n,w,h,draw,soft=20):
    seed(n); s=Sheet(w,h,110); return finish(s,name,draw(s),soft)
def village(s): return [house(s,x,y,w,q,*c) for x,y,w,q,c in [(250,120,120,92,(BROWN,BROWND)),(120,165,130,100,()),(385,170,125,98,()),(255,232,150,118,(BROWN,BROWND)),(105,285,130,96,(BROWN,BROWND)),(415,290,135,100,())]]
def town(s):
    f=[wall(s,70,190,200,130,46),wall(s,400,130,530,190,46)]
    f+=[tower(s,200,140,46,84,RED,REDD),tower(s,400,140,46,84,RED,REDD)]
    f+=[house(s,x,y,w,q,*c) for x,y,w,q,c in [(235,175,96,78,()),(380,180,96,78,(BROWN,BROWND))]]
    f+=[tower(s,305,215,62,150,RED,REDD,rh=92)]
    f+=[house(s,x,y,w,q,*c) for x,y,w,q,c in [(165,235,110,86,(BROWN,BROWND)),(445,235,110,86,()),(235,280,112,88,()),(390,285,112,88,(BROWN,BROWND))]]
    f+=[wall(s,75,250,190,330,52),wall(s,420,330,535,250,52),wall(s,190,335,270,350,52),wall(s,340,350,420,335,52)]
    f+=[tower(s,75,255,50,92,RED,REDD),tower(s,535,255,50,92,RED,REDD),tower(s,190,340,52,92,RED,REDD),tower(s,420,340,52,92,RED,REDD)]
    block(s,[(270,356),(340,356),(340,280),(270,280)],STONE); block(s,[(287,358),(287,318),(305,302),(323,318),(323,358)],(66,50,38),2.6); return f+[(262,348,356)]
def castle(s):
    f=[tower(s,150,190,58,120,BLUE,BLUED),tower(s,330,190,58,120,BLUE,BLUED),tower(s,240,215,92,165,None),tower(s,262,75,40,46,BLUE,BLUED)]
    f+=[wall(s,95,270,185,285,66),wall(s,295,285,385,270,66),tower(s,90,275,60,112,None),tower(s,390,275,60,112,None),tower(s,185,292,52,104,BLUE,BLUED),tower(s,295,292,52,104,BLUE,BLUED)]
    block(s,[(210,292),(270,292),(270,212),(210,212)],STONE); block(s,[(222,294),(222,252),(240,234),(258,252),(258,294)],(66,50,38),2.6); return f+[(205,275,292)]
def one_house(s): return [house(s,140,190,200,165)]
def camp(s):
    f=[]
    for x,y in [(60,205),(85,165),(125,140),(300,135),(345,150),(385,180),(405,215)]: s.pen([(x,y),(x+rng.normal()*4,y-34)],6,(.02,.7)); f.append((x-8,x+8,y))
    def tent(x,y,w,h,c,d):
        t=(x,y-h); L=(x-w*.5,y-w*.06); M=(x+w*.10,y+w*.05); R=(x+w*.5,y-w*.10)
        for q in (-9,9): s.pen([(x,y-h+6),(x+q*.6,y-h-12),(x+q,y-h-22)],3.4,(.05,.3))
        block(s,[t,M,R],d); block(s,[t,L,M],c); block(s,[(x-w*.02,y-h*.52),(x-w*.20,y-w*.005),(x+w*.02,y+w*.03)],(62,44,32),2.4)
        for q in (.3,.62): s.pen([(x+w*.5*q*.9,y-h*(1-q)+4),(x+w*.30*q,y-h*(1-q)+12)],2,(.2,.3),.7)
        f.append((x-w*.5-6,x+w*.5+6,y+w*.05))
    tent(225,175,170,150,(176,140,78),(128,98,54)); tent(110,240,150,118,(170,76,48),(120,52,36)); tent(345,245,160,120,(182,118,58),(130,82,42)); tent(228,265,84,66,(196,178,140),(148,130,98))
    for x,y in [(35,245),(55,275),(150,295),(185,305),(290,302),(320,295),(420,260),(432,238)]: s.pen([(x,y),(x+rng.normal()*4,y-32)],6,(.02,.7)); f.append((x-8,x+8,y))
    return f
def gate(s):
    block(s,[(20,300),(20,130),(60,60),(120,28),(180,60),(220,130),(220,300)],(126,126,134)); s.wash(s.mask([(130,300),(130,30),(180,60),(220,130),(220,300)],8),(92,92,102),False)
    block(s,[(52,300),(52,150),(82,102),(120,82),(158,102),(188,150),(188,300)],(70,82,104)); s.pen([(120,84),(120,298)],4)
    for y in (150,205,260): s.pen([(56,y),(120,y+2),(184,y)],3)
    for x in (104,136): s.pen([(x,210),(x,224)],7,(.1,.1))
    return [(14,226,302)]
def bare(n):
    def draw(s):
        x=150; low=300; br=(92,70,50)
        def limb(x,y,a,l,w,d):
            X,Y=x+math.cos(a)*l,y+math.sin(a)*l; k=rng.normal()*l*.10; mid=((x+X)/2-math.sin(a)*k,(y+Y)/2+math.cos(a)*k); s.pen([(x,y),mid,(X,Y)],w,(.0,.5 if d==0 else .02),1,.8)
            if d:
                for q in ((-.55,.35) if d%2 else (-.35,.6)): limb(X,Y,a+q+rng.normal()*.12,l*rng.uniform(.62,.78),w*.62,d-1)
        limb(x,low,-math.pi/2+rng.normal()*.08,95,17,4); return [(x-14,x+14,low)]
    return draw
def rocks(s):
    f=[]
    for x,y,r in [(110,130,64),(235,112,78),(68,176,40),(290,168,54),(180,172,66)]:
        P=[(x+math.cos(a)*r*rng.uniform(.85,1.1),y+math.sin(a)*r*.72*rng.uniform(.85,1.1)) for a in np.linspace(math.pi,2*math.pi,7)]+[(x+r*.9,y+r*.45),(x-r*.9,y+r*.45)]
        block(s,P,(158,150,136),edge=range(6)); s.wash(s.mask([(x+r*.15,y-r*.6)]+P[4:7]+[(x+r*.9,y+r*.4),(x+r*.2,y+r*.4)],5),(108,102,94),False); s.pen([(x+r*.12,y-r*.62),(x+r*.05,y-r*.2),(x+r*.2,y+r*.2)],2.8,(.1,.6)); s.pen([(x+r*.35,y-r*.2),(x+r*.55,y+r*.1)],2.2,(.1,.6),.8); f.append((x-r,x+r,y+r*.42))
    return f
THATCH=(158,132,78); THATCHD=(112,88,50); SLATE=(104,110,120); SLATED=(70,76,88); PLUM=(122,92,112); PLUMD=(84,62,80); GREEN=(92,112,76); GREEND=(62,78,52)
def fence(s,x0,y0,x1,y1,n=6):
    for i in range(n): f=i/(n-1); X,Y=x0+(x1-x0)*f,y0+(y1-y0)*f; s.pen([(X,Y),(X+rng.normal()*1.5,Y-15)],3.4,(.05,.3))
    s.pen([(x0,y0-9),((x0+x1)/2,(y0+y1)/2-10),(x1,y1-9)],2.2,(.1,.1)); return min(x0,x1)-4,max(x0,x1)+4,max(y0,y1)
def chapel(s,x,y,w=120,h=92,c=(SLATE,SLATED),flip=False):
    k=-1 if flip else 1; f=[tower(s,x-k*w*.52,y-h*.10,w*.32,h*1.15,*c,rh=w*.62)]; f.append(house(s,x+k*w*.12,y,w,h,*c,flip=flip))
    X,Y=x-k*w*.52,y-h*.10-h*1.15-w*.62; s.pen([(X,Y+4),(X,Y-16)],2.6,(.05,.1)); s.pen([(X-6,Y-9),(X+6,Y-9)],2.6,(.1,.1)); return f
def windmill(s,x,y,w=70,h=120):
    block(s,[(x-w*.5,y),(x,y+6),(x+w*.5,y),(x+w*.32,y-h),(x-w*.32,y-h)],WALL,edge=(2,4)); s.wash(s.mask([(x+w*.1,y+5),(x+w*.5,y),(x+w*.32,y-h),(x+w*.06,y-h)],4),SHADE,False); s.pen([(x-w*.5,y),(x,y+6),(x+w*.5,y)],2.6)
    block(s,[(x-w*.40,y-h+3),(x-w*.2,y-h-w*.34),(x+w*.2,y-h-w*.34),(x+w*.40,y-h+3)],THATCH); block(s,[(x-9,y+4),(x-9,y-24),(x,y-32),(x+9,y-24),(x+9,y+4)],(84,60,40),2.2)
    c=(x,y-h-4)
    for i in range(4):
        a=.45+i*math.pi/2; d=np.array([math.cos(a),math.sin(a)]); n=np.array([-d[1],d[0]]); c0=np.array(c); q=[c0+d*18,c0+d*w*1.15,c0+d*w*1.15+n*17,c0+d*18+n*17]
        block(s,[tuple(v) for v in q],(214,202,170),2); s.pen([c,tuple(c0+d*w*1.2)],4,(.02,.05))
        for t in (.4,.6,.8): s.pen([tuple(c0+d*w*1.15*t),tuple(c0+d*w*1.15*t+n*17)],1.6,(.1,.1),.8)
    return x-w*.5-5,x+w*.5+5,y+5
def well(s,x,y):
    block(s,[(x-16,y),(x+16,y),(x+16,y-16),(x-16,y-16)],STONE,2.4)
    for q in (-13,13): s.pen([(x+q,y-14),(x+q,y-40)],3)
    block(s,[(x-22,y-36),(x,y-54),(x+22,y-36)],BROWN,2.6); return x-20,x+20,y
def village(s):
    H=lambda x,y,w,h,c,**k: house(s,x,y,w,h,*c,**k); R=(RED,REDD); B=(BROWN,BROWND)
    return [H(215,118,112,86,B,flip=True),H(345,132,118,92,R,timber=True),H(120,176,124,100,R,chimney=True),H(425,205,116,92,B,flip=True),H(265,232,158,126,B,timber=True,chimney=True),well(s,372,262),H(128,292,130,96,R,flip=True,timber=True),H(300,322,112,84,R),fence(s,360,325,455,300)]
def village_2(s):   # around a chapel
    T=(THATCH,THATCHD); f=[house(s,115,150,112,86,*T),house(s,405,150,116,88,*T,flip=True)]
    f+=chapel(s,262,212,158,120); f+=[house(s,105,255,124,94,*T,flip=True,timber=True),house(s,425,258,122,94,*T,chimney=True),house(s,285,318,120,90,*T,timber=True),fence(s,165,318,215,326,4)]; return f
def village_3(s):   # by a windmill
    O=(180,104,50),(128,68,36); f=[house(s,330,132,116,90,*O,flip=True),windmill(s,170,196,84,140),house(s,435,196,112,88,*O,timber=True),house(s,300,238,140,110,*O,chimney=True,timber=True),house(s,95,285,120,92,*O,flip=True),house(s,220,328,112,86,*O),fence(s,300,322,430,292,8)]; return f
def house_2(s): return [house(s,150,195,200,165,THATCH,THATCHD,timber=True,chimney=True,flip=True)]
def house_3(s): return [house(s,175,150,130,120,SLATE,SLATED,chimney=True),house(s,125,205,180,140,SLATE,SLATED,timber=True,flip=True)]
def town_2(s):   # a keep on a mound, with houses below it
    P=(PLUM,PLUMD); R=(RED,REDD); B=(BROWN,BROWND); m=[(90,250),(170,185),(260,160),(360,165),(440,205),(510,255),(400,300),(200,300)]
    s.wash(s.mask(m,14),(132,122,76)); s.pen([(120,232),(175,186),(235,166)],4,(.2,.3)); s.pen([(390,176),(450,208),(500,250)],4.4,(.3,.2))
    f=[tower(s,215,175,50,120,*P),tower(s,375,185,54,104,*R)]
    block(s,[(238,196),(350,196),(350,96),(238,96)],STONE); s.wash(s.mask([(300,196),(350,196),(350,96),(300,96)],6),STONED,False)
    for i in range(5): X=236+i*24; block(s,[(X,98),(X+14,98),(X+14,82),(X,82)],STONE,2.6)
    for x,y in ((262,130),(292,130),(322,130),(262,162),(322,162)): s.pen([(x,y),(x,y+14)],5,(.1,.1))
    f+=[(238,350,196),tower(s,350,212,52,150,*R,rh=80),tower(s,240,215,40,84,*P)]
    f+=[house(s,118,262,112,88,*B,timber=True),house(s,470,268,116,90,*R,flip=True),house(s,215,300,116,90,*R,flip=True),house(s,395,318,118,92,*B,timber=True,chimney=True),house(s,300,342,108,84,*R),house(s,135,340,108,82,*R)]; return f
def castle_2(s):   # one great tower on a crag
    m=[(60,320),(95,250),(150,225),(185,190),(300,185),(335,220),(385,245),(425,320)]; s.erase(m); s.wash(s.mask(m,1),(140,130,110)); s.wash(s.mask([(250,190),(300,185),(335,220),(385,245),(425,320),(270,320)],8),(98,88,74),False)
    s.pen(m[:4],5,(.2,.1)); s.pen(m[4:],5.6,(.1,.2))
    for a in ([(150,232),(158,265),(145,300)],[(215,205),(222,250),(205,300)],[(300,200),(312,250),(330,300)],[(350,238),(362,270),(380,302)],[(262,215),(268,250),(258,285)]): s.pen(a,3,(.1,.6),.85)
    G=(GREEN,GREEND); f=[(60,425,318),tower(s,175,205,48,92,*G),tower(s,322,212,52,110,*G)]
    f+=[wall(s,170,222,330,226,48)]; tower(s,248,222,84,178,None); tower(s,270,50,34,40,*G); tower(s,205,228,40,70,*G)
    block(s,[(276,228),(276,196),(290,184),(304,196),(304,228)],(66,50,38),2.6); return f
def camp_2(s):   # a war camp: long tents and banners
    f=[]
    def ridge(x,y,w,h,c,d,flip=False):
        if flip: s.mirror=x
        A=(x-w*.5,y); B=(x-w*.18,y+w*.04); T=(x-w*.34,y-h); U=(x+w*.34,y-h*1.06); C=(x+w*.5,y-w*.05)
        block(s,[T,U,C,B],c); block(s,[A,T,B],d); block(s,[(x-w*.40,y),(x-w*.335,y-h*.66),(x-w*.27,y+w*.02)],(62,44,32),2.2)
        for q in (.3,.6): s.pen([(T[0]+(U[0]-T[0])*q,T[1]+3),(B[0]+(C[0]-B[0])*q,B[1]+(C[1]-B[1])*q-6)],2,(.1,.5),.7)
        s.mirror=None; f.append((x-w*.5-5,x+w*.5+5,y+w*.04))
    def banner(x,y,c):
        s.pen([(x,y),(x+1,y-88)],4,(.02,.1)); block(s,[(x+2,y-86),(x+36,y-80),(x+24,y-70),(x+34,y-58),(x+2,y-62)],c,2.4); f.append((x-5,x+5,y))
    banner(230,120,(146,68,46)); ridge(140,165,170,86,(186,168,130),(140,122,92)); ridge(330,170,170,86,(146,96,60),(104,64,42),True); banner(235,235,(84,100,130))
    ridge(110,265,170,88,(146,96,60),(104,64,42)); ridge(355,270,176,90,(186,168,130),(140,122,92),True)
    for q in (-14,0,14): s.pen([(235+q,292),(235-q*.6,278)],5,(.05,.2))
    s.erase([(226,284),(235,252),(246,284)]); s.wash(s.mask([(226,284),(230,266),(235,252),(241,266),(246,284)],1),(206,120,44)); s.pen([(226,284),(229,266),(235,252),(241,266),(246,284)],2.4); f.append((215,255,294)); return f
def ruins(s):
    f=[tower(s,110,190,60,110,None)]; block(s,[(170,215),(170,120),(196,96),(215,130),(240,122),(262,160),(262,218)],STONE); block(s,[(196,217),(196,170),(214,152),(232,170),(232,217)],(84,74,60),2.6); f.append((165,268,216))
    for x,t in ((310,130),(350,165),(388,112)): block(s,[(x-11,228),(x+11,228),(x+10,t+rng.uniform(0,8)),(x,t-6),(x-10,t+4)],STONE); f.append((x-14,x+14,228))
    for x,y in ((60,240),(145,245),(290,255),(372,250),(225,258)): block(s,[(x-15,y),(x+14,y+1),(x+11,y-14),(x-9,y-16)],STONED,2.4); f.append((x-17,x+17,y))
    return f
def volcano(s):
    x,y=300,120; L=[(x-55,y),(x-95,y+90),(x-165,y+190),(x-265,y+290)]; R=[(x+60,y+4),(x+105,y+95),(x+170,y+190),(x+270,y+290)]; Lc,Rc=curve(L),curve(R)
    b=np.vstack([Lc[::-1],[(x-20,y+12),(x+25,y+8)],Rc,[(x+270,430),(x-265,430)]]); s.erase(b); m=s.mask(b,1); s.wash(m,(118,100,86)); s.wash(s.mask(np.vstack([[(x+10,y+8)],Rc,[(x+270,430),(x+40,430),(x+20,y+150)]]),12)*m*.8,(76,62,56),False)
    for P in ([(x-10,y+10),(x-30,y+70),(x-12,y+120),(x-45,y+190)],[(x+20,y+8),(x+38,y+60),(x+30,y+110)]):
        c=curve(P); w=np.linspace(11,3,len(c)); s.wash(s.mask(np.vstack([c-np.stack([w,0*w],1),(c+np.stack([w,0*w],1))[::-1]]),1.2),(206,92,38),False)
    s.pen(L,7,(.05,.3)); s.pen(R,8,(.05,.3)); s.pen([(x-55,y),(x-20,y+13),(x+25,y+9),(x+60,y+4)],5,(.05,.05))
    for q in (.2,.34,.5,.66): a=Rc[int(q*(len(Rc)-1))]; s.pen([(a[0]-22,a[1]+12),(a[0]-14,a[1]+50),(a[0]+6,a[1]+88)],3.6,(.1,.6),.9)
    for q in (.35,.6): a=Lc[int(q*(len(Lc)-1))]; s.pen([(a[0]+30,a[1]+10),(a[0]+20,a[1]+50),(a[0]-4,a[1]+84)],3,(.1,.6),.7)
    for bx,by,r in ((x+5,y-28,34),(x+42,y-62,30),(x+18,y-92,24)):
        P=[(bx+math.cos(a)*r*(1+.07*math.sin(a*5+bx)),by+math.sin(a)*r*.8*(1+.07*math.sin(a*5+bx))) for a in np.linspace(0,2*math.pi,29)]; s.wash(s.mask(curve(P),2),(150,142,134)); s.pen(P,3.4,(.1,.1),.85)
    return [(X,X+5,330+76*max(1-((X-302)/275)**2,0)) for X in range(0,600,5)]
def ship(s):
    hull=[(70,235),(95,290),(170,308),(270,300),(335,262),(360,205),(300,232),(200,244),(120,238),(110,205),(66,205)]
    for x,t,b in ((165,20,240),(265,45,236)): s.pen([(x,b),(x+2,(t+b)/2),(x,t)],7,(.02,.3))
    def sail(x,y,w,h,c=(222,210,178),d=(178,162,126)):
        P=[(x-w*.5,y),(x+w*.5,y-4),(x+w*.60,y+h*.55),(x+w*.52,y+h),(x+w*.02,y+h*.88),(x-w*.44,y+h),(x-w*.36,y+h*.5)]
        block(s,P,c); s.wash(s.mask([(x+w*.18,y),(x+w*.5,y-4),(x+w*.6,y+h*.55),(x+w*.52,y+h),(x+w*.2,y+h*.9),(x+w*.3,y+h*.5)],6),d,False)
        for q in (-.18,.12): s.pen([(x+w*q,y+4),(x+w*(q+.08),y+h*.4),(x+w*(q+.02),y+h*.75)],2,(.2,.5),.7)
    sail(265,75,100,62); sail(265,145,118,74); sail(165,48,112,70); sail(165,126,136,88)
    s.pen([(335,232),(375,205),(410,192)],5,(.02,.4)); s.pen([(400,195),(330,130),(268,50)],1.8,(.1,.1),.8); s.pen([(75,206),(120,110),(164,24)],1.8,(.1,.1),.8)
    block(s,[(166,22),(166,40),(200,36),(192,28),(202,20)],(168,74,48),2.4)
    s.erase(hull); s.wash(s.mask(hull,.6),(132,92,56)); s.wash(s.mask([(75,255),(200,275),(350,235),(335,262),(270,300),(170,308),(95,290)],7),(92,62,40),False)
    for a,b in zip(hull,hull[1:]+hull[:1]): s.pen([a,((a[0]+b[0])/2,(a[1]+b[1])/2+1),b],4,(.05,.05),wobble=.5)
    for y in (258,274): s.pen([(84,y-6),(200,y+8),(338,y-22)],2.2,(.1,.2),.8)
    for x in (140,180,220,260): s.pen([(x,262),(x+7,262)],7,(.1,.1))
    return [(60,415,306)]
def compass(s):
    c=250; q=lambda a,l:(c+math.sin(a)*l,c-math.cos(a)*l)
    for l,w in ((150,3),(162,5),(122,2)): s.pen([q(a,l) for a in np.linspace(.2,.2+2*math.pi*1.01,40)],w,(.02,.05),wobble=.8)
    for i in range(48): a=i*math.pi/24; s.pen([q(a,150),q(a,156),q(a,162)],2,(.1,.1))
    for off,l,w,lt,dk in ((math.pi/4,142,34,(196,176,128),(128,100,64)),(0,205,44,(226,212,172),(168,74,48))):
        for i in range(4):
            a=off+i*math.pi/2; tip=q(a,l); mid=(c,c)
            block(s,[mid,q(a-math.pi/4,w),tip],lt,3.4); block(s,[mid,tip,q(a+math.pi/4,w)],dk,3.4)
    n=q(0,232); s.pen([(n[0]-11,n[1]+13),(n[0]-11,n[1]-13)],5.5,(.05,.05)); s.pen([(n[0]-11,n[1]-13),(n[0]+11,n[1]+13)],5.5,(.05,.05)); s.pen([(n[0]+11,n[1]+13),(n[0]+11,n[1]-13)],5.5,(.05,.05))
    return [(0,500,499)]
JOBS={'hill':lambda:hill('hill',11,[(300,70,250,150)]),'hill-2':lambda:hill('hill-2',12,[(200,60,170,120),(410,95,190,120)]),
 'mountain':lambda:mountain('mountain',21,[(175,215,165,255),(340,60,265,400)]),
 'mountain-2':lambda:mountain('mountain-2',22,[(280,70,255,390),(480,235,150,235)]),
 'mountain-3':lambda:mountain('mountain-3',23,[(320,90,300,370)]),
 'snow-mountain':lambda:mountain('snow-mountain',24,[(165,190,155,280),(345,50,270,410)],snow=(236,240,244),wash=(150,152,158),dark=(98,102,114),light=(204,208,214)),
 'snow-mountain-2':lambda:mountain('snow-mountain-2',25,[(320,60,290,400)],snow=(236,240,244),wash=(150,152,158),dark=(98,102,114),light=(204,208,214)),
 **{n:(lambda n=n,i=i:pine(n,31+i,wide=[78,66,88][i],tiers=[5,6,4][i])) for i,n in enumerate(('pine','pine-2','pine-3'))},
 'oak':lambda:tree('oak',41,[(100,120,62),(190,125,60),(145,86,68)]),'oak-2':lambda:tree('oak-2',42,[(145,112,92)]),'oak-3':lambda:tree('oak-3',43,[(108,140,58),(178,112,72)]),
 'village':lambda:scene('village',51,530,345,village),'town':lambda:scene('town',52,610,400,town),'castle':lambda:scene('castle',53,480,340,castle),'house':lambda:scene('house',54,290,230,one_house),
 'tent-camp':lambda:scene('tent-camp',55,470,330,camp),'gate':lambda:scene('gate',56,240,320,gate,46),'rocks':lambda:scene('rocks',57,370,230,rocks,30),
 'hill-3':lambda:hill('hill-3',13,[(150,95,140,110),(470,85,140,112),(310,45,190,150)],tufts=1),'hill-4':lambda:hill('hill-4',14,[(300,120,280,90)],tufts=4),
 'mountain-4':lambda:mountain('mountain-4',26,[(150,235,140,225,.1),(610,215,170,245,-.1),(300,120,205,345,.12),(465,70,235,390,-.1)],w=800,crag=.03),
 'mountain-5':lambda:mountain('mountain-5',27,[(250,60,230,395,-.25),(425,130,190,330,.2)],crag=.045,sharp=1.25,spurs=((1,.22),(-1,.3),(1,.5),(-1,.62))),
 'mountain-6':lambda:mountain('mountain-6',28,[(480,240,140,225),(300,90,285,370,.22),(120,270,110,190)],crag=.035,sharp=.95,spurs=((1,.35),(-1,.25),(1,.55),(-1,.6))),
 'snow-mountain-3':lambda:mountain('snow-mountain-3',29,[(140,220,135,240,.1),(560,190,160,270,-.1),(345,60,260,400)],w=720,crag=.035,snow=(236,240,244),wash=(150,152,158),dark=(98,102,114),light=(204,208,214)),
 'pine-4':lambda:pine('pine-4',34,wide=60,tiers=7,lean=8),'pine-5':lambda:pine('pine-5',35,wide=82,tiers=5,ragged=.22,lean=-7),'pine-6':lambda:pine('pine-6',36,wide=96,tiers=3,h=250),
 'oak-4':lambda:tree('oak-4',44,[(145,120,60,1.5)]),'oak-5':lambda:tree('oak-5',45,[(75,150,46),(215,150,46),(110,100,56),(182,100,56),(145,130,62)]),'oak-6':lambda:tree('oak-6',46,[(150,75,48),(115,125,58),(180,140,52)]),
 'village-2':lambda:scene('village-2',62,530,345,village_2),'village-3':lambda:scene('village-3',63,530,345,village_3),'house-2':lambda:scene('house-2',64,300,240,house_2),'house-3':lambda:scene('house-3',65,300,240,house_3),
 'town-2':lambda:scene('town-2',66,600,370,town_2),'castle-2':lambda:scene('castle-2',67,480,340,castle_2,40),'tent-camp-2':lambda:scene('tent-camp-2',68,470,310,camp_2),'ruins':lambda:scene('ruins',69,430,270,ruins),
 'volcano':lambda:scene('volcano',70,600,430,volcano,90),
 'ship':lambda:scene('ship',58,430,330,ship,34),'compass':lambda:scene('compass',59,500,510,compass,4),
 **{n:(lambda n=n,i=i:scene(n,61+i,300,320,bare(i),24)) for i,n in enumerate(('bare-tree','bare-tree-2','bare-tree-3'))}}
def run(n): return n,JOBS[n]()
if __name__=='__main__':
    from multiprocessing import Pool
    with Pool(6) as pool: made=dict(pool.map(run,JOBS,1))
    if len(sys.argv)>2:
        o=Image.new('RGB',(2160,-(-len(made)//9)*235),(148,142,80))
        for i,(k,im) in enumerate(made.items()): t=im.copy(); t.thumbnail((230,225)); o.paste(t,(i%9*240+5,i//9*235+5),t)
        o.save(sys.argv[2])
