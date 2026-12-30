import sys,random;sys.path.insert(0,sys.argv[1])
import red
from red import *
from collections import Counter
def P(h,init):return {'h':h,'init':init}
F0={'x':0,'d':0,'r':'B'}
ign={(k,st,e):'ignore' for k in'PQRK' for st in'ST' for e in'abc'}
def show(t,p,mon=False,**k):
    r=compare(p,**k);q={m:proj(r[m],mon) for m in r}
    print(t,{m:(len(r[m]),len(q[m]),sorted(errs(r[m]))) for m in r},'fine-only',len(q['fine']-q['atomic']),'fine-outbox',len(q['fine']-q['outbox']),'outbox-fine',len(q['outbox']-q['fine']))
    return r,q
# 1 idle
h=dict(ign);h['P','S','entry']=(('send','B','a',1),('send','B','b',1))
h['Q','S','a']=(('set','d',1),);h['Q','S','b']=(('set','d',2),);h['Q','S','idle']=(('assert',lambda f,a:f.get('d')!=1),)
show('idle',P(h,{'A':('P',F0),'B':('Q',F0)}),idle=True)
# 2 assertion that reads the monitor right after the send
for want in('sync','stale'):
    h=dict(ign);h['P','S','entry']=(('send','B','a',1),('assertmon',(lambda m:('a',1) in m) if want=='sync' else (lambda m:('a',1) not in m)))
    show('assert reads spec, true in P' if want=='sync' else 'assert reads spec, FALSE in P',P(h,{'A':('P',F0),'B':('Q',F0)}))
# 3 masking of a particular assertion
h=dict(ign);h['P','S','entry']=(('send','B','a',1),('assertmon',lambda m:False));h['Q','S','a']=(('assert',lambda f,a:False),)
show('masked error',P(h,{'A':('P',F0),'B':('Q',F0)}))
# 4 order seen by a spec
h=dict(ign);h['P','S','entry']=(('send','C','a',1),('send','C','b',1));h['Q','S','entry']=(('send','C','c',1),)
show('spec order',P(h,{'A':('P',F0),'B':('Q',F0),'C':('R',F0)}),mon=True)
# 5 ack before durable write, with crash
h=dict(ign);h['P','S','a']=(('send','B','b',1),('set','d',1));h['Q','S','entry']=(('send','A','a',1),)
def bad(q):return sum(1 for w in q if any(e[1]=='b' for e in w[2]) and dict(dict(w[0])['A'][2])['d']==0)
for u in(True,False):
    r,q=show(f'ack before durable undo={u}',P(h,{'A':('P',F0),'B':('Q',F0)}),crash=1,undo=u);print('   states with ack sent and d=0:',{m:bad(q[m]) for m in q})
# 6 crash granularity
class Coarse(Sem):
    skipfirst=False
    def next(s,w):
        for x in Sem.next(s,w):
            if x[4]>w[4]:
                a=dict(w[0]);b=dict(x[0]);mid=[k for k in a if a[k]!=b[k] or a[k][4]][0]
                # crashed machine: the one whose volatile state was reset
                ok=True
                for k in a:
                    m=a[k]
                    if a[k]!=b[k] and m[4] and m[4][0]=='RUN' and m[4][2][0][0] not in('send','new'):ok=False
                if not ok:continue
            yield x
rg=random.Random(11);c=Counter()
for i in range(40):
    p=rnd(rg,False);A=Coarse(p,'fine',crash=1).reach();O=Sem(p,'outbox',crash=1).reach()
    if A is None or O is None:c['big']+=1;continue
    c['n']+=1;a=proj(A,1);o=proj(O,1);c['differ']+=a!=o;c['fine-out']+=bool(a-o);c['out-fine']+=bool(o-a);print(i,flush=True) if a!=o else None
print('crash only at sends/new and between handlers:',dict(c))
