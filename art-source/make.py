import sys,os,numpy as np
from PIL import Image,ImageFilter
class nd:
    @staticmethod
    def gaussian_filter(a,s,mode=None):
        f=np.fft.fftfreq(a.shape[0]); g=np.exp(-2*(np.pi*s*f)**2)
        return np.fft.ifft2(np.fft.fft2(a)*g[:,None]*g[None,:]).real
def runs(on,want):
    r=[];st=None
    for i,v in enumerate(list(on)+[False]):
        if v and st is None: st=i
        if not v and st is not None: r.append([st,i]); st=None
    while len(r)>want:   # join the closest pieces
        g=min(range(len(r)-1),key=lambda i:r[i+1][0]-r[i][1]); r[g][1]=r[g+1][1]; del r[g+1]
    return r
S="art-source/"; D="crates/render/assets/"
os.makedirs(D,exist_ok=True)
def ground(n):
    a=np.asarray(Image.open(S+n+".png").convert("RGB").crop((12,12,1012,1012)).resize((1024,1024),Image.LANCZOS)).astype(float)
    keep={"sand":.62,"water":.62,"grass":.85}.get(n,1); grey=a@np.array([.3,.59,.11]); a=grey[...,None]+(a-grey[...,None])*keep
    # Even out slow changes in brightness and color, which would show as a repeating pattern.
    low=np.stack([nd.gaussian_filter(a[...,c],140,mode="wrap") for c in range(3)],-1)
    a=a-(low-a.mean((0,1)))*0.85
    soft={'grass':.72,'snow':.8}.get(n,1); a=a.mean((0,1))+(a-a.mean((0,1)))*soft; a=a*{'forest':1.3,'snow':.97}.get(n,1)
    # Crossfade each edge with the picture shifted by half, along a wandering line.
    rng=np.random.default_rng(5)
    noise=nd.gaussian_filter(rng.normal(size=(1024,1024)),14,mode="wrap"); noise/=noise.std()
    def ax(a,axis):
        b=np.roll(a,512,axis)
        d=np.abs(np.arange(1024)-511.5); d=512-d          # distance to the nearer edge
        d=d[:,None] if axis==0 else d[None,:]
        w=np.clip((d+noise*22-95)/60,0,1); w=np.where(d<8,0,w)
        w=(w*w*(3-2*w))[...,None]
        # keep contrast steady where two pictures are mixed
        m=a.mean((0,1)); k=np.sqrt(w**2+(1-w)**2)
        return m+(a*w+b*(1-w)-m)/k
    a=ax(ax(a,0),1)
    Image.fromarray(np.clip(a,0,255).round().astype("uint8")).save(D+n+".webp",quality=92,method=6)
    t=Image.open(D+n+".webp").convert("RGB"); o=Image.new("RGB",(2048,2048)); [o.paste(t,(x,y)) for x in(0,1024) for y in(0,1024)]; return o.resize((512,512),Image.LANCZOS)
def sheet(n,names,cols):
    if "--stamps" not in sys.argv: return   # the starter stamps are drawn by ink.py now
    im=Image.open(S+n+".png").convert("RGBA"); a=np.asarray(im).copy(); a[a[...,3]<12]=0
    al=a[...,3]>90; rows=len(names)//cols; k=0
    for y0,y1 in runs(al.sum(1)>2,rows):
        R=runs(al[y0:y1].sum(0)>0,cols); print(n,(y0,y1),R)
        for x0,x1 in R:
            c=Image.fromarray(a[max(y0-4,0):y1+4,max(x0-4,0):x1+4]); nm=names[k]; k+=1
            e=max(c.size)/760
            if e>1: c=c.resize((round(c.width/e),round(c.height/e)),Image.LANCZOS)
            c.save(D+nm+".webp",quality=92,method=6)
    assert k==len(names)
sheet("trees",["pine","pine-2","pine-3","oak","oak-2","oak-3"],3)
sheet("mountains",["mountain","mountain-2","mountain-3","snow-mountain","snow-mountain-2","rocks"],3)
sheet("homes",["hill","hill-2","house","village"],2)
sheet("towns",["town","castle","ship","compass"],2)
g=[ground(n) for n in ["grass","forest","rock","sand","snow","water"]]
o=Image.new("RGB",(1536,1024)); [o.paste(t,(i%3*512,i//3*512)) for i,t in enumerate(g)]; o.save("out/grounds.png")

names="pine pine-2 pine-3 oak oak-2 oak-3 mountain mountain-2 mountain-3 snow-mountain snow-mountain-2 rocks hill hill-2 house village town castle ship compass".split()
o=Image.new("RGB",(1500,1200),(112,122,72))
for i,m in enumerate(names):
    t=Image.open(D+m+".webp"); t.thumbnail((290,290)); o.paste(t,(i%5*300+5,i//5*300+5),t)
o.save("out/stamps.png")
