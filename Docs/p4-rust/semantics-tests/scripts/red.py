import random,sys
from collections import Counter
# machine = (kind,state,fields(tuple of (k,v)),halted,cont,outbox,wait)  cont: None|tuple(ops) ; wait: None|(ev,ops)
# world = (machines tuple of (id,m), net frozenset(Counter items), sent frozenset, mon tuple, crashes, err)
class Sem:
    def __init__(s,prog,mode,idle=False,crash=0,monassert=None,durable=('d',),rawref=False,undo=True):
        s.p=prog;s.mode=mode;s.idle=idle;s.crash=crash;s.durable=durable;s.monassert=monassert;s.rawref=rawref;s.undo=undo
    dw=False
    def snap(s,f):return tuple((k,v) for k,v in sorted(f.items()) if k in s.durable)
    def init(s):
        ms=tuple((n,(k,'S',tuple(sorted(f.items())),False,tuple(s.p['h'].get((k,'S','entry'),())) ,(),None)) for n,(k,f) in s.p['init'].items())
        ms=tuple((n,m[:4]+(('PEND',),)+m[5:]) for n,m in ms)
        return (ms,frozenset(),frozenset(),(),0,None)
    def val(s,e,f,arg,me):
        if e=='arg':return arg
        if e=='me':return me
        if isinstance(e,tuple) and e[0]=='+':return min(3,(s.val(e[1],f,arg,me) or 0)+e[2])
        if isinstance(e,str) and e.startswith('$'):return f.get(e[1:])
        return e
    # execute one op; returns list of (world', cont') 
    def op(s,w,mid,arg,ops):
        ms=dict(w[0]);m=ms[mid];f=dict(m[2]);o=ops[0];rest=ops[1:]
        def put(m2,w=w,net=None,sent=None,mon=None,err=None):
            d=dict(w[0]);d[mid]=m2
            return (tuple(sorted(d.items(),key=str)),w[1] if net is None else net,w[2] if sent is None else sent,w[3] if mon is None else mon,w[4],err)
        cont=lambda r:('RUN',arg,r) if r else None
        if o[0]=='set':
            old=s.snap(f);f[o[1]]=s.val(o[2],f,arg,mid)
            ob=m[5]+((('dw',None,old),) if s.dw and s.mode=='outbox' and o[1] in s.durable else ())
            return put((m[0],m[1],tuple(sorted(f.items())),m[3],cont(rest),ob,m[6]))
        if o[0]=='assert':
            ok=o[1](f,arg)
            return put(m[:4]+(cont(rest),)+m[5:],err=None if ok else 'assert')
        if o[0]=='assertmon':
            return put(m[:4]+(cont(rest),)+m[5:],err=None if o[1](w[3]) else 'assertmon')
        if o[0]=='halt':return put(m[:3]+(True,None)+(m[5]+((('dw',None,s.snap(f)),) if s.dw and s.mode=='outbox' else ()),None))
        if o[0]=='goto':return put((m[0],o[1])+m[2:4]+(('PEND',),m[5],None))
        if o[0]=='recv':return put(m[:4]+(None,m[5],(o[1],arg,rest)))
        if o[0]=='send':
            t=s.val(o[1],f,arg,mid);e=(t,o[2],s.val(o[3],f,arg,mid))
            if t is None:return put(m[:4]+(None,)+m[5:],err='null')
            m2=m[:4]+(cont(rest),)+m[5:]
            if s.mode=='outbox':
                return put(m2[:5]+(m2[5]+(('send',e,tuple((k,v) for k,v in m2[2] if k in s.durable)),),)+m2[6:])
            return s.emitsend(put(m2),e)
        if o[0]=='new':
            n=len([1 for k in ms if str(k).startswith(str(mid)+'.')])+len([1 for x in m[5] if x[0]=='new'])
            ref=f'{mid}.{n}' 
            f[o[1]]=ref
            m2=(m[0],m[1],tuple(sorted(f.items())),m[3],cont(rest),m[5],m[6])
            if s.mode=='outbox':
                return put(m2[:5]+(m2[5]+(('new',(ref,o[2]),tuple((k,v) for k,v in m2[2] if k in s.durable)),),)+m2[6:])
            return s.emitnew(put(m2),ref,o[2])
    def emitsend(s,w,e):
        c=Counter(dict(w[1]));c[e]+=1
        mon=w[3]+((e[1],e[2]),) if len(w[3])<8 else w[3]
        return (w[0],frozenset(c.items()),w[2]|{e},mon,w[4],w[5])
    def emitnew(s,w,ref,kind):
        d=dict(w[0]);d[ref]=(kind,'S',(),False,('PEND',),(),None)
        return (tuple(sorted(d.items(),key=str)),)+w[1:]
    def start(s,w,mid,arg,ops,strip=None):
        d=dict(w[0]);m=d[mid];d[mid]=m[:4]+((('RUN',arg,tuple(ops)) if ops else None),m[5],None if strip is None else strip)
        w=(tuple(sorted(d.items(),key=str)),)+w[1:]
        if s.mode=='fine':return w
        while w[5] is None:
            m=dict(w[0])[mid]
            if not m[4] or m[4][0]!='RUN':break
            w=s.op(w,mid,m[4][1],m[4][2])
        return w
    def accepts(s,m,ev):
        if m[6]:return m[6][0]==ev
        h=s.p['h'].get((m[0],m[1],ev));return h!='defer'
    def next(s,w):
        if w[5]:return
        for mid,m in w[0]:
            if s.crash>w[4]:
                f=dict(m[2])
                keep={k:v for k,v in f.items() if k in s.durable}
                if s.mode=='outbox' and s.undo and m[5]: keep=dict(m[5][0][2])
                d=dict(w[0]);d[mid]=(m[0],'S',tuple(sorted(keep.items())),False,('PEND',),(),None)
                if not m[3] or (s.dw and m[5]): yield (tuple(sorted(d.items(),key=str)),)+w[1:4]+(w[4]+1,None)
            if m[5]:
                o=m[5][0];d=dict(w[0]);d[mid]=m[:5]+(m[5][1:],m[6]);w2=(tuple(sorted(d.items(),key=str)),)+w[1:]
                yield w2 if o[0]=='dw' else s.emitsend(w2,o[1]) if o[0]=='send' else s.emitnew(w2,*o[1]);continue
            if m[4] and m[4][0]=='RUN':
                yield s.op(w,mid,m[4][1],m[4][2]);continue
            if m[4] and m[4][0]=='PEND':
                yield s.start(w,mid,None,s.p['h'].get((m[0],m[1],'entry'),()));continue
            can=False
            for e,c in w[1]:
                if e[0]!=mid:continue
                if not m[3] and not s.accepts(m,e[1]):continue
                can=True
                n=Counter(dict(w[1]));n[e]-=1;n+=Counter();w2=(w[0],frozenset(n.items()))+w[2:]
                if m[3]:yield w2;continue
                if m[6]:yield s.start(w2,mid,e[2],m[6][2]);continue
                h=s.p['h'].get((m[0],m[1],e[1]))
                if h is None:yield w2[:5]+('unhandled',)
                elif h=='ignore':yield w2
                else:yield s.start(w2,mid,e[2],h)
            if s.idle and not can and not m[3] and not m[6]:
                h=s.p['h'].get((m[0],m[1],'idle'))
                if h:yield s.start(w,mid,None,h)
    def reach(s,limit=6000):
        i=s.init();seen={i};st=[i]
        while st:
            w=st.pop()
            for x in s.next(w):
                if x not in seen:
                    seen.add(x);st.append(x)
                    if len(seen)>limit:return None
        return seen
def quiet(w):return w[5] is None and all(not(m[4] and m[4][0]=='RUN') and not m[5] for _,m in w[0])
def proj(ws,mon=False):return {(w[0],w[1],w[2])+((w[3],) if mon else ()) for w in ws if quiet(w)}
def errs(ws):return {w[5] for w in ws if w[5]}
def compare(p,**k):
    r={}
    for m in('fine','atomic','outbox'):
        x=Sem(p,m,**k).reach()
        if x is None:return None
        r[m]=x
    return r
def rnd(rg,idle):
    evs=['a','b','c'];h={}
    def ops(ev):
        out=[]
        for _ in range(rg.randint(0,4)):
            z=rg.random()
            tg=rg.choice(['A','B','$r','me','C'])
            if z<.45:out.append(('send',tg,rg.choice(evs),rg.choice([0,1,'arg','$x'])))
            elif z<.62:out.append(('set',rg.choice(['x','d']),rg.choice([0,1,'arg','$d',('+','$x',1)])))
            elif z<.70:out.append(('new','r','K'))
            elif z<.76:out.append(('recv',rg.choice(evs)))
            elif z<.82:
                c=rg.choice([0,1]);out.append(('assert',lambda f,a,c=c:f.get('x')!=c or f.get('d')!=1))
            elif z<.88:out.append(('goto',rg.choice(['S','T'])));break
            elif z<.92:out.append(('halt',));break
        return tuple(out)
    for k in 'PQRK':
        for st in 'ST':
            if rg.random()<.6:h[k,st,'entry']=ops(None)
            if idle and rg.random()<.5:h[k,st,'idle']=(('set','x',1),)
            for e in evs:
                z=rg.random()
                h[k,st,e]=ops(e) if z<.4 else 'defer' if z<.6 else 'ignore'
                if z>.97:del h[k,st,e]
    return {'h':h,'init':{'A':('P',{'x':0,'d':0,'r':'B'}),'B':('Q',{'x':0,'d':0,'r':'A'}),'C':('R',{'x':0,'d':0,'r':'A'})}}
if __name__=='__main__':
    N=int(sys.argv[1]);idle=len(sys.argv)>2 and 'idle' in sys.argv[2];crash=1 if len(sys.argv)>2 and 'crash' in sys.argv[2] else 0
    rg=random.Random(7);st=Counter()
    for i in range(N):
        p=rnd(rg,idle);r=compare(p,idle=idle,crash=crash)
        if r is None:st['toolarge']+=1;continue
        st['n']+=1
        F,A,O=(r[k] for k in('fine','atomic','outbox'))
        st['states']+=len(F)
        # an error anywhere truncates: compare quiescent states and error existence
        st['proj F!=A']+=proj(F)!=proj(A);st['proj F!=O']+=proj(F)!=proj(O)
        st['mon F!=A']+=proj(F,1)!=proj(A,1);st['mon F!=O']+=proj(F,1)!=proj(O,1)
        st['errExist F!=A']+=bool(errs(F))!=bool(errs(A));st['errKind F!=A']+=errs(F)!=errs(A);st['errExist F!=O']+=bool(errs(F))!=bool(errs(O))
        st['with error']+=bool(errs(F))
        if not errs(F):st['errfree proj F!=A']+=proj(F)!=proj(A)
    print(sys.argv[1:],dict(st))
