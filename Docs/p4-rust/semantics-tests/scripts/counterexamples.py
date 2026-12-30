"""Counterexamples to the first version of C1/Theorem 1 in FORMAL_SEMANTICS.md ("as printed"). Loads the reference interpreter and adds what it lacks:
assumeS (assume that reads the spec) and `received`. It removes the crash point after the exit code of halt."""
import os
SRC=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','reference_interpreter.py')
s=open(SRC).read()
def r(a,b,n=1):
    global s
    assert s.count(a)==n,(a,s.count(a)); s=s.replace(a,b)
# assume / assert reading the spec state (cond = python predicate on spec state)
r("            elif k == 'halt': nxt",
"""            elif k == 'assumeS':
                if op[1](c.spec): nxt(c, did=(True if FIXREAD else m.did))
            elif k == 'assertS':
                if op[1](c.spec): nxt(c, did=(True if FIXREAD else m.did))
                else: res.append(c._replace(err='assertS'))
            elif k == 'halt': nxt""")
r("if k in ('send', 'announce', 'new') and not go and s.pauses(op, m, c, f, mid):",
"""if k == 'halt' and HALTSTOP and m.did and not go:
                res.append(s.put(c, mid, m)); continue
            if k in ('assumeS','assertS') and not go and (s.sem.pause=='every' or m.did):
                res.append(s.put(c, mid, m)); continue
            if k in ('send', 'announce', 'new') and not go and s.pauses(op, m, c, f, mid):""")
r("'halt', '_halted', 'assume') or","'halt', 'assume') or")
r("m.boot and m.cont[0][0] in ('_fin', 'goto', 'raise') or","m.cont[0][0] in EXTRACP or m.boot and m.cont[0][0] in ('_fin', 'goto', 'raise') or")
# received, as printed: its target took it, or was halted when it arrived
r("if m.status == 'halted': return c\n","if m.status == 'halted': return c._replace(nid=c.nid | frozenset([(msg[1], t)])) if TRACKR else c\n")
r("snd, ev, pay = m.buf[i]\n","snd, ev, pay = m.buf[i]\n        if TRACKR: c = c._replace(nid=c.nid | frozenset([(ev, mid)]))\n")
r("(), (), (), fz(s.p.get('faults', {})), None, 0)","(), (), (), fz(s.p.get('faults', {})), None, frozenset() if TRACKR else 0)")
FIXREAD=False; HALTSTOP=False; TRACKR=False; EXTRACP=()
g=dict(__name__='x',FIXREAD=False,HALTSTOP=False,TRACKR=False,EXTRACP=())
exec(compile(s,'patched','exec'),g)
K,prog,snd,run,REFI,FIX,SINK=(g[x] for x in ('K','prog','snd','run','REFI','FIX','SINK'))
REFI=REFI._replace(assumepause=True); FIX=FIX._replace(assumepause=True); PTS=FIX._replace(crash='points')
def st(R): return {(tuple((mid,m.status) for mid,m in c.ms), c.faults, c.nid) for c in R.I.parent if not c.err and all(m.status!='run' for _,m in c.ms)}
def show(n,a,b): print(f'{n}\n    every interleaving: {a}\n    ->R as printed:     {b}')

print('1. assume that reads the specs, before the first visible operation')
def step(x,ev,_):
    if ev=='b': return 1
    assert x==0,'b before a'; return x
def P1(k): return prog({'A':K({'s':dict(entry=((k,lambda x:x==0),('announce','a',None)))}),'B':K({'s':dict(entry=(('announce','b',None),))})},('a','b'),spec=dict(init=0,step=step))
a,b=run(P1('assumeS'),REFI),run(P1('assumeS'),FIX); show('  errors',set(a.errs),set(b.errs))
g['FIXREAD']=True; print('    with the correction:',set(run(P1('assumeS'),FIX).errs)); g['FIXREAD']=False
def P1b(): 
    p=P1('assertS'); p['spec']=dict(init=0,step=lambda x,ev,_:1 if ev=='b' else x); return p
o=lambda R:{tuple(e for e,_ in k) for k,c in R.obs.items() if not c.err and all(m.status=='ready' for _,m in c.ms)}
show('1b. the same with assert: spec orders at quiet configurations',o(run(P1b(),REFI)),o(run(P1b(),FIX)))
g['FIXREAD']=True; print('    with the correction:',o(run(P1b(),FIX))); g['FIXREAD']=False

print('3. crash after the exit code of halt')
p=prog({'G':K({'s':dict(entry=(snd('A','go'),))}),'A':dict(K({'s':dict(on={'go':(('halt',),)},exit=(snd('T','x'),))}),restart=(snd('T','y'),)),
  'T':K({'s':dict(on={'x':(('set','k',1),)},ignore={'y'},) ,},fields={'k':0})},faults={'crash A':1})
p['kinds']['T']['buffer']='perSender'; p['kinds']['T']['states']['s']=dict(on={'x':(('goto','t'),),'y':(('goto','u'),)}); p['kinds']['T']['states']['t']=dict(on={'y':(('assert',False,'x, then y'),)}); p['kinds']['T']['states']['u']=dict(ignore={'x','y'})
show('  errors',set(run(p,REFI).errs),set(run(p,PTS).errs)); g['EXTRACP']=('_halted',); print('    with the correction:',set(run(p,PTS).errs)); g['EXTRACP']=()

print('4. received: a message sent to a machine that has halted (stop (4) is on)')
g['TRACKR']=True; g['HALTSTOP']=True
p=prog({'A':K({'s':dict(entry=(snd('C','x'),snd('C','m')))}),'C':K({'s':dict(on={'x':(('halt',),)},defer={'m'})})})
f=lambda R:sorted({tuple(sorted(e for e,_ in x[2])) for x in st(R)}); show('  sets of received events',f(run(p,REFI)),f(run(p,FIX)))
g['TRACKR']=False; g['HALTSTOP']=False

print('5. a loss used up on a machine that then halts')
p=prog({'A':K({'s':dict(entry=(snd('D','go'),('halt',)))}),'D':K({'s':dict(on={'go':(snd('A','e'),)})})},faults={'lose e':1})
f=lambda R:sorted({(x[0],x[1]) for x in st(R) if all(m!='start' for _,m in x[0])}); g['HALTSTOP']=True; R0=run(p,REFI); g['HALTSTOP']=False; show('  final',f(R0),f(run(p,FIX)))

print('6. a crash after taking a message whose handler fails')
p=prog({'G':K({'s':dict(entry=(snd('A','e'),))}),'A':K({'s':dict(on={'e':(('assert',False,'no'),)})})},faults={'crash A':1})
f=lambda R:sorted({tuple((mid,m.status,len(m.buf)) for mid,m in c.ms) for c in R.quiet.values() if dict(c.ms)['A'].status=='crashed' and dict(c.ms)['G'].status!='start'}); show('  A crashed',f(run(p,REFI)),f(run(p,PTS)))

