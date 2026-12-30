
import sys,random;sys.path.insert(0,sys.argv[1])
from red import *
import red
F0={'x':0,'d':0,'r':'B'}
ign={(k,st,e):'ignore' for k in'PQRK' for st in'ST' for e in'abc'}
h=dict(ign);h['P','S','entry']=(('send','B','a',1),('send','B','b',1))
h['Q','S','a']=(('set','x',('+','$x',1)),);h['Q','S','b']=(('set','x',('+','$x',2)),);h['Q','S','idle']=(('assert',lambda f,a:f.get('x')!=1),)
r=compare({'h':h,'init':{'A':('P',F0),'B':('Q',F0)}},idle=True);print('idle: errors',{k:sorted(errs(v)) for k,v in r.items()},flush=True)
rg=random.Random(11);c=Counter()
for i in range(45):
    p=rnd(rg,False);F=Sem(p,'fine',crash=1).reach(2500)
    if F is None:c['big']+=1;continue
    row=[]
    for dw in(False,True):
        o=Sem(p,'outbox',crash=1);o.dw=dw;O=o.reach(6000)
        if O is None:row.append('big');continue
        f=proj(F,1);q=proj(O,1);row.append((len(f-q),len(q-f)))
    c['n']+=1
    for n,x in zip(('sends only','sends+durable+halt'),row):
        if x!='big':c[n+' missing']+=x[0]>0;c[n+' extra']+=x[1]>0
        else: c[n+' big']+=1
print('crash:',dict(c))
