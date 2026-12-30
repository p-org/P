"""Tiny exhaustive actor simulator (stateless DFS by replay) for the module theorems.
Buffers: bag / perSender / queue (queue has a pause between label and enqueue if gap=True).
Handlers are generators yielding ('send',t,e,v) ('new',kind,args) ('choose',n) ; assertion -> AssertionError."""
import sys
class Sys:
    def __init__(s, kinds, buffers, main, component=(), gap=False, count_visible_only=False):
        s.kinds=kinds; s.buf=buffers; s.main=main; s.comp=set(component); s.gap=gap; s.cvo=count_visible_only
def run(sy, choices):
    """returns (trace, error, branching list) ; choices = prefix, later choices default 0"""
    M=[]; trace=[]; br=[]; k=[0]
    cnt={}
    def pick(n):
        i=k[0]; k[0]+=1
        c=choices[i] if i<len(choices) else 0
        br.append(n); return c
    def create(kind,args,creator):
        inside = kind in sy.comp or (creator is not None and M[creator]['in'])
        hidden = inside and creator is not None and M[creator]['in']
        m={'kind':kind,'o':sy.kinds[kind](),'in':inside,'q':[],'gen':None,'val':None,'pend':None,'halt':False,'started':False}
        i=len(M); M.append(m); m['o'].me=i
        if hidden and sy.cvo: m['name']=('hidden',i)
        else:
            c=cnt.get(kind,0); cnt[kind]=c+1; m['name']=(kind,c)
        if hasattr(m['o'],'setup'): m['o'].setup(*args)
        elif type(m['o']).entry is not Mach.entry: m['gen']=m['o'].entry(*args)
        if creator is not None and not hidden: trace.append(('new',m['name']))
        return i
    def nm(v):
        if isinstance(v,Ref): return M[v.i]['name']
        if isinstance(v,tuple): return tuple(nm(x) for x in v)
        return v
    def elig(m):
        o=m['o']; q=[(j,x) for j,x in enumerate(m['q']) if x[1] not in o.defers()]
        b=sy.buf.get(m['kind'],'bag')
        if b=='queue': return [j for j,_ in q[:1]]
        if b=='perSender':
            seen=set(); out=[]
            for j,x in q:
                if x[0] not in seen: seen.add(x[0]); out.append(j)
            return out
        return [j for j,_ in q]
    try:
        create(sy.main,(),None)
        for _ in range(400):
            en=[]
            for i,m in enumerate(M):
                if m['pend'] is not None or m['gen'] is not None: en.append((i,None))
                else: en += [(i,j) for j in elig(m)]
            if not en: return trace,None,br
            i,j=en[pick(len(en))] if len(en)>1 else en[0]
            m=M[i]
            if m['pend'] is not None:
                t,msg=m['pend']; m['pend']=None; M[t]['q'].append(msg); continue
            if m['gen'] is None:
                snd,e,v=m['q'].pop(j); m['gen']=getattr(m['o'],'on_'+e)(v); m['val']=None
                if m['gen'] is None: continue
            # run until just after next visible op
            while True:
                try: op=m['gen'].send(m['val'])
                except StopIteration: m['gen']=None; break
                m['val']=None
                if op[0]=='choose': m['val']=pick(op[1]) if op[1]>1 else 0; continue
                if op[0]=='new': m['val']=Ref(create(op[1],op[2],i)); break
                if op[0]=='send':
                    _,t,e,v=op
                    if not (m['in'] and M[t.i]['in']): trace.append((e,M[t.i]['name'],nm(v),m['name']))
                    msg=(i,e,v)
                    if sy.gap and sy.buf.get(M[t.i]['kind'],'bag')=='queue': m['pend']=(t.i,msg)
                    else: M[t.i]['q'].append(msg)
                    break
        raise RuntimeError('step bound')
    except AssertionError as ex: return trace,str(ex),br
class Ref:
    def __init__(s,i): s.i=i
class Mach:
    def defers(s): return ()
    def entry(s,*a):
        return; yield
def explore(sy, cap=400000):
    tr=set(); errs={}; ch=[]; n=0
    while True:
        t,e,br=run(sy,ch); n+=1
        if e: errs.setdefault(e,t)
        tr.add(tuple(t))
        c=(ch+[0]*len(br))[:len(br)]
        i=len(br)-1
        while i>=0 and c[i]+1>=br[i]: i-=1
        if i<0: return tr,errs,n
        c=c[:i]+[c[i]+1]; ch=c
        if n>=cap: return tr,errs,-n
def included(a,b):
    pre=set()
    for t in b:
        for i in range(len(t)+1): pre.add(t[:i])
    for t in sorted(a,key=len):
        if t not in pre:
            for i in range(len(t)+1):
                if t[:i] not in pre: return False,t[:i]
    return True,None
