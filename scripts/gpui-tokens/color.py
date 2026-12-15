"""CSS Color 4 resolution for the forms app.css uses: hex, rgb(), oklch(),
named white/black/transparent, and color-mix(in oklch, A p%, B q%)."""
import math,re
def srgb_to_lin(c): return c/12.92 if c<=0.04045 else ((c+0.055)/1.055)**2.4
def lin_to_srgb(c): return 12.92*c if c<=0.0031308 else 1.055*c**(1/2.4)-0.055
def rgb_to_oklch(r,g,b):
    r,g,b=map(srgb_to_lin,(r,g,b))
    l=0.4122214708*r+0.5363325363*g+0.0514459929*b
    m=0.2119034982*r+0.6806995451*g+0.1073969566*b
    s=0.0883024619*r+0.2817188376*g+0.6299787005*b
    l,m,s=(x**(1/3) if x>=0 else -((-x)**(1/3)) for x in (l,m,s))
    L=0.2104542553*l+0.7936177850*m-0.0040720468*s
    a=1.9779984951*l-2.4285922050*m+0.4505937099*s
    bb=0.0259040371*l+0.7827717662*m-0.8086757660*s
    C=math.hypot(a,bb); H=math.degrees(math.atan2(bb,a))%360
    return [L,C,None if C<2e-4 else H]
def oklch_to_rgb(L,C,H):
    H=H or 0; a=C*math.cos(math.radians(H)); b=C*math.sin(math.radians(H))
    l=(L+0.3963377774*a+0.2158037573*b)**3
    m=(L-0.1055613458*a-0.0638541728*b)**3
    s=(L-0.0894841775*a-1.2914855480*b)**3
    r=4.0767416621*l-3.3077115913*m+0.2309699292*s
    g=-1.2684380046*l+2.6097574011*m-0.3413193965*s
    bl=-0.0041960863*l-0.7034186147*m+1.7076147010*s
    return [min(1,max(0,lin_to_srgb(x))) for x in (r,g,bl)]
def split_args(s):
    out,depth,cur=[],0,''
    for ch in s:
        if ch=='(':depth+=1
        if ch==')':depth-=1
        if ch==',' and depth==0: out.append(cur.strip()); cur=''
        else: cur+=ch
    out.append(cur.strip()); return out
def pct(x): return float(x[:-1])/100 if x.endswith('%') else float(x)
def parse(s):
    """-> (L, C, H|None, alpha) in oklch."""
    s=s.strip()
    if s=='transparent': return [0,0,None,0]
    if s=='white': return [1,0,None,1]
    if s=='black': return [0,0,None,1]
    if s.startswith('#'):
        h=s[1:]
        if len(h) in (3,4): h=''.join(c*2 for c in h)
        r,g,b=(int(h[i:i+2],16)/255 for i in (0,2,4)); a=int(h[6:8],16)/255 if len(h)==8 else 1
        return rgb_to_oklch(r,g,b)+[a]
    m=re.fullmatch(r'rgba?\((.*)\)',s)
    if m:
        p=re.split(r'[\s,/]+',m.group(1).strip()); r,g,b=(float(x)/255 for x in p[:3]); a=pct(p[3]) if len(p)>3 else 1
        return rgb_to_oklch(r,g,b)+[a]
    m=re.fullmatch(r'oklch\((.*)\)',s)
    if m:
        body,_,alpha=m.group(1).partition('/'); p=body.split()
        L=0 if p[0]=='none' else pct(p[0]) if p[0].endswith('%') else float(p[0]); C=0 if p[1]=='none' else float(p[1]); H=None if p[2]=='none' else float(p[2])
        return [L,C,H,pct(alpha.strip()) if alpha.strip() else 1]
    m=re.fullmatch(r'color-mix\(in (oklch|oklab|srgb),(.*)\)',s,re.S)
    if m:
        (a,pa),(b,pb)=[(lambda t:(t.rsplit(None,1)[0],pct(t.rsplit(None,1)[1])) if re.search(r'\s[\d.]+%$',t) else (t,None))(x) for x in split_args(m.group(2))]
        space=m.group(1)
        if pa is None and pb is None: pa=pb=.5
        elif pa is None: pa=1-pb
        elif pb is None: pb=1-pa
        tot=pa+pb; wa,wb=pa/tot,pb/tot
        A,B=parse(a),parse(b)
        if space!='oklch':
            def lab(P):
                if space=='oklab':
                    h=math.radians(P[2] or 0); return [P[0],P[1]*math.cos(h),P[1]*math.sin(h)]
                return oklch_to_rgb(P[0],P[1],P[2])
            la,lb=lab(A),lab(B); al=A[3]*wa+B[3]*wb
            v=[(la[i]*A[3]*wa+lb[i]*B[3]*wb)/al if al else 0 for i in range(3)]
            if space=='oklab':
                C=math.hypot(v[1],v[2]); H=math.degrees(math.atan2(v[2],v[1]))%360
                return [v[0],C,None if C<2e-4 else H,al*min(1,tot)]
            return rgb_to_oklch(*v)+[al*min(1,tot)]
        # Missing (powerless) hue takes the other colour's.
        ha,hb=A[2],B[2]
        if ha is None: ha=hb
        if hb is None: hb=ha
        # Premultiplied interpolation of L and C; hue shorter arc.
        al=A[3]*wa+B[3]*wb
        def pm(i): return (A[i]*A[3]*wa+B[i]*B[3]*wb)/al if al else 0
        if ha is None: H=None
        else:
            d=((hb-ha+180)%360)-180; H=(ha+d*wb)%360
        res=[pm(0),pm(1),H,al*min(1,tot)]
        return res
    raise ValueError(s)
def rgba8(s):
    L,C,H,a=parse(s); r,g,b=oklch_to_rgb(L,C,H); return [round(r*255),round(g*255),round(b*255),round(a,3)]
