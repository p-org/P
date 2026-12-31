import random,subprocess,sys,os,tempfile
import os
P=os.environ.get('P_BIN','target/release/p')
NE=4
# AST: ('send',j,ev,pl) j index in machines list (0=C) ; pl int or 'x'; ('set',v); ('choose',A,B); ('goto',s); ('assume',v) x!=v ; ('ann',ev,pl); ('recv',ev,body); ('halt',); ('killsend',j)
def gen_body(r,cur,nm,opt,depth=0,tail=True,ent=False):
    n=r.choice([0,1,1,2,2,3]) if depth else r.choice([1,1,2,2,3])
    b=[]
    for i in range(n):
        k=r.random()
        hi=[e for e in range(cur+1,NE)]
        if k<0.55 and hi:
            j=0 if r.random()<0.45 else r.randrange(1,nm)
            b.append(('send',j,r.choice(hi),r.choice([0,1,'x'])))
        elif k<0.65: b.append(('set',r.randrange(3)))
        elif k<0.78 and depth<2: b.append(('choose',gen_body(r,cur,nm,opt,depth+1,False),gen_body(r,cur,nm,opt,depth+1,False)))
        elif k<0.83 and opt['assume']: b.append(('assume',r.randrange(3)))
        elif k<0.90 and opt['spec'] : b.append(('ann',r.randrange(NE),r.choice([0,1,'x'])))
        elif k<0.94 and opt['recv'] and depth==0: b.append(('recv',r.randrange(NE)))
        elif k<0.97 and opt['halt']: b.append(('killsend',r.randrange(1,nm)))
        elif opt['halt'] and tail and i==n-1: b.append(('halt',))
    return tuple(b)
def gen(r):
    opt={k:r.random()<0.4 for k in ('assume','spec','recv','halt','null')}
    ntypes=r.choice([2,2,3]); insts=list(range(ntypes))
    if r.random()<0.5: insts.append(r.randrange(ntypes))
    nm=1+len(insts)
    types=[]
    for t in range(ntypes):
        st=[]
        for s in range(2):
            h={}
            for e in range(NE):
                k=r.random()
                if k<0.15: h[e]=('ignore',)
                elif k<0.3 : h[e]=('defer',)
                elif k<0.5 and s==0: h[e]=('goto',gen_body(r,e,nm,opt))
                else: h[e]=('do',gen_body(r,e,nm,opt))
            ent=gen_body(r,(-1 if r.random()<.6 else 1),nm,opt)
            nul=gen_body(r,1,nm,opt) if opt['null'] and s==1 and r.random()<.7 else None
            st.append({'h':h,'entry':ent,'null':nul})
        types.append(st)
    return {'types':types,'insts':insts,'opt':opt}
# ---------- emit P
def pl(p): return 'x' if p=='x' else str(p)
def emit_body(b,ind='      '):
    o=[]
    for s in b:
        k=s[0]
        if k=='send': o.append(f"send rf[{s[1]}], e{s[2]}, {pl(s[3])};")
        elif k=='set': o.append(f"x = {s[1]};")
        elif k=='choose': o.append("if ($) {"+emit_body(s[1])+"} else {"+emit_body(s[2])+"}")
        elif k=='assume': o.append(f"assume x != {s[1]};")
        elif k=='ann': o.append(f"announce e{s[1]}, {pl(s[2])};")
        elif k=='recv': o.append(f"receive {{ case e{s[1]}: (q: int) {{ x = q; }} }}")
        elif k=='halt': o.append("raise halt;")
        elif k=='killsend': o.append(f"send rf[{s[1]}], halt;")
    return ' '.join(o)
def emit(m,target,where):
    o=[f"event e{e}: int;" for e in range(NE)]+["event eInit: seq[machine];"]
    tgt=' && '.join([f"sizeof(l)=={len(target)}"]+[f"l[{i}]=={v}" for i,v in enumerate(target)])
    logh=lambda e,chk: f"on e{e} do (q: int) {{ l += (sizeof(l), {e*10}+q); {chk} }}"
    chk=f'assert !({tgt}), "HIT";'
    o.append("machine C { var l: seq[int]; start state S { "+' '.join(logh(e,chk if where=='C' else '') for e in range(NE))+" } }")
    if where=='spec' or m['opt']['spec']:
        o.append("spec Sp observes "+', '.join(f"e{e}" for e in range(NE))+" { var l: seq[int]; start state S { "+' '.join(logh(e,chk if where=='spec' else '') for e in range(NE))+" } }")
    for t,st in enumerate(m['types']):
        s=f"machine W{t} {{ var x: int; var rf: seq[machine];\n  start state I {{ defer "+', '.join(f"e{e}" for e in range(NE))+"; on eInit do (r: seq[machine]) { rf = r; goto S0; } }\n"
        for si,sd in enumerate(st):
            s+=f"  state S{si} {{ entry {{ {emit_body(sd['entry'])} }}\n"
            for e,h in sd['h'].items():
                if h[0] in('ignore','defer'): s+=f"    {h[0]} e{e};\n"
                elif h[0]=='do': s+=f"    on e{e} do (p: int) {{ x = p; {emit_body(h[1])} }}\n"
                else: s+=f"    on e{e} do (p: int) {{ x = p; {emit_body(h[1])} goto S1; }}\n"
            if sd['null'] is not None: s+=f"    on null do {{ {emit_body(sd['null'])} goto S2; }}\n"
            s+="  }\n"
        s+="  state S2 { ignore "+', '.join(f"e{e}" for e in range(NE))+"; }\n}"
        o.append(s)
    k=len(m['insts'])
    o.append("machine Main { start state S { entry { var a: seq[machine]; var i: int; a += (0, new C()); "+' '.join(f"a += ({i+1}, new W{t}());" for i,t in enumerate(m['insts']))+f" i = 1; while (i <= {k}) {{ send a[i], eInit, a; i = i + 1; }} }} }} }}")
    names=['Main','C']+sorted({f"W{t}" for t in m['insts']})
    mod='{ '+', '.join(names)+' }'
    o.append(f"test tc [main=Main]: "+(f"assert Sp in {mod};" if where=='spec' or m['opt']['spec'] else mod+';'))
    return '\n'.join(o)
# ---------- independent explorer (SEMANTICS 2.2: other machines may run before every send, announce and receive, and at choose)
# machine: (kind,state,x,queue tuple,cont,halted)  cont: None idle | ('entry',) | ('k',stmts tuple list) | ('recv',ev,stmts)
INIT=99; HALT=98
class Bug(Exception): pass
class Prune(Exception): pass
class Big(Exception): pass
def tup(b): return tuple(b)
def explore(m,bag,limit=int(os.environ.get('MAX_STATES','20000'))):
    insts=m['insts']
    nm=len(insts)
    # C state = log ; spec state = log
    # state: (Clog, Cqueue, speclog, machines)
    # main runs first (atomic) : all created pending; init sent. Main pauses after send to null machine -> model Main as pc
    spec_on=m['opt']['spec']
    def handlers(i,s): return m['types'][insts[i]][s]
    root=(0,(),(),(),tuple(('I',0,(),('start',),False) for _ in range(nm)),True)
    # fields: mainpc, clog, cq, slog, ms, Cpending
    seen={root}; stack=[root]; clogs=set(); slogs=set(); bugs=set()
    def push(ns):
        if ns not in seen:
            seen.add(ns); stack.append(ns)
            if len(seen)>limit: raise Big()
    def run(st,i,stmts):
        # generator of successor states of running stmts on machine i from st ; until pause/finish. deterministic between pauses
        mpc,clog,cq,slog,ms,cp=st; ms=list(ms); s,x,q,c,h=ms[i]
        stmts=list(stmts); q=list(q)
        def save(cont): 
            ms[i]=(s,x,tuple(q),cont,h); return (mpc,clog,cq,slog,tuple(ms),cp)
        while True:
            if not stmts: return save(None)
            a=stmts.pop(0); k=a[0]
            if k=='set': x=a[1]
            elif k=='setx': x=a[1]
            elif k=='assume':
                if x==a[1]: raise Prune()
            elif k=='choose': return save(('choose',a[1],a[2],tuple(stmts)))
            elif k=='recv': return save(('recv',a[1],tuple(stmts)))
            elif k=='ann':
                v=x if a[2]=='x' else a[2]
                if spec_on: slog=slog+(a[1]*10+v,)
                if stmts: return save(('k',tuple(stmts)))
            elif k in('send','killsend'):
                j=a[1]; 
                if k=='send':
                    v=x if a[3]=='x' else a[3]; ev=a[2]
                    if spec_on: slog=slog+(ev*10+v,)
                else: ev=HALT;v=0
                if j==0: cq=cq+((ev,v),)
                elif j-1==i: q.append((ev,v,i))
                else:
                    t=ms[j-1]
                    if not t[4]:
                        ms[j-1]=(t[0],t[1],t[2]+((ev,v,i),),t[3],t[4])
                if stmts: return save(('k',tuple(stmts)))
            elif k=='halt': 
                h=True; q=[]; return save(None)
            elif k=='goto':
                s=a[1]; stmts=list(m['types'][insts[i]][s]['entry']) if s<2 else []
    def cont_of(q): return q
    while stack:
        st=stack.pop(); mpc,clog,cq,slog,ms,cp=st
        clogs.add(clog); slogs.add(slog)
        succ=[]; en=False
        def tryrun(f):
            try: push(f())
            except Prune: pass
            except Bug as b: bugs.add(str(b))
        # main: sends init to machines in order, pausing after each send
        if mpc<nm:
            en=True
            pc=mpc; l=list(ms)
            while pc<nm:
                t=l[pc]
                if not t[4]:
                    l[pc]=(t[0],t[1],t[2]+((INIT,0,-1),),t[3],t[4])
                pc+=1
                break
            push((pc,clog,cq,slog,tuple(l),cp))
        # C
        if cq:
            idxs=range(len(cq)) if bag else [0]
            for qi in idxs:
                en=True; ev,v=cq[qi]
                push((mpc,clog+(ev*10+v,),cq[:qi]+cq[qi+1:],slog,ms,cp))
        for i,(s,x,q,c,h) in enumerate(ms):
            if h: continue
            if c==('start',):
                en=True; l=list(ms); l[i]=(s,x,q,None,h); push((mpc,clog,cq,slog,tuple(l),cp)); continue
            if c is None:
                cand=[]
                for qi,(ev,v,snd) in enumerate(q):
                    if s=='I': d= ev not in (INIT,HALT)
                    elif ev==HALT or ev==INIT or s==2: d=False
                    else: d=m['types'][insts[i]][s]['h'][ev][0]=='defer'
                    if not d:
                        cand.append(qi)
                        if not bag: break
                for qi in cand:
                    en=True; ev,v,_=q[qi]; q2=q[:qi]+q[qi+1:]
                    l=list(ms); l[i]=(s,x,q2,None,h); st2=(mpc,clog,cq,slog,tuple(l),cp)
                    if ev==HALT: tryrun(lambda: run(st2,i,[('halt',)]))
                    elif s=='I': tryrun(lambda: run(st2,i,[('goto',0)]))
                    elif s==2: push(st2)
                    else:
                        hd=m['types'][insts[i]][s]['h'][ev]
                        if hd[0]=='ignore': push(st2)
                        else: tryrun(lambda: run(st2,i,[('setx',v)]+list(hd[1])+([('goto',1)] if hd[0]=='goto' else [])))
                if not cand and s in(0,1) and m['types'][insts[i]][s]['null'] is not None:
                    en=True; tryrun(lambda: run(st,i,list(m['types'][insts[i]][s]['null'])+[('goto',2)]))
            elif c[0]=='k': en=True; tryrun(lambda: run(st,i,c[1]))
            elif c[0]=='choose':
                en=True
                for b in (c[1],c[2]): tryrun(lambda: run(st,i,list(b)+list(c[3])))
            elif c[0]=='recv':
                for qi,(ev,v,snd) in enumerate(q):
                    if ev==c[1] or ev==HALT:
                        en=True; l=list(ms); l[i]=(s,x,q[:qi]+q[qi+1:],None,h); st2=(mpc,clog,cq,slog,tuple(l),cp)
                        tryrun(lambda: run(st2,i,[('halt',)] if ev==HALT else [('setx',v)]+list(c[2])))
                        if not bag: break
        if not en and any(not h and c is not None and c[0]=='recv' for (s,x,q,c,h) in ms): bugs.add('deadlock')
    return clogs,slogs,bugs,len(seen)
MODES={'fifo':[['--mode','pex'],['--bfs'],['--iddfs'],['--mode','pex','--exact-state'],['--dpor'],['--dpor','--no-liveness'],['--dpor','--no-liveness','--exact-state'],['--symmetry'],['--dpor','--symmetry'],['--scalarset'],['--scalarset','--dpor','--no-liveness'],['--scalarset','--exact-state'],['--mode','pex','--no-liveness','-j','3'],['--bfs','-j','3']],
 'bag':[['--mode','pex','--default-buffer','bag'],['--mode','pex','--default-buffer','bag','--exact-state'],['--default-buffer','bag','--scalarset'],['--default-buffer','bag','--symmetry'],['--default-buffer','bag','--bfs']]}
def runp(path,flags):
    r=subprocess.run([P,'check','-pf',path,'--max-depth','100000','--max-states','2000000','--timeout','20','--no-shrink']+flags,capture_output=True,text=True)
    # Every run discarded by `assume`: nothing to report, but not a bug either.
    if r.returncode==3: return 'ok' if 'NOTHING CHECKED' in r.stdout else 'incomplete'
    if r.returncode not in(0,1) or '[' not in r.stdout: return 'ERR '+(r.stderr+r.stdout)[:300]
    return 'BUG' if r.returncode else 'ok'
def main():
    a,b=int(sys.argv[1]),int(sys.argv[2]); d=sys.argv[3]; os.makedirs(d,exist_ok=True)
    stats={'models':0,'runs':0,'bugmodels':0,'big':0}; bad={}
    for sd in range(a,b):
        r=random.Random(sd); m=gen(r)
        for net in('fifo','bag'):
            try: cl,sl,bugs,n=explore(m,net=='bag')
            except Big: stats['big']+=1; continue
            stats['models']+=1
            cases=[]
            if bugs: stats['bugmodels']+=1; cases=[((77,),'C',True)]
            else:
                L=sorted(cl,key=lambda t:(len(t),t)); 
                for t in r.sample(L[1:],min(2,len(L)-1))+( [L[-1]] if len(L)>1 else []): cases.append((t,'C',True))
                if len(L)>1:
                    t=list(L[-1]); r.shuffle(t); t=tuple(t); cases.append((t,'C',t in cl))
                    t=t+(77,); cases.append((t,'C',False))
                if m['opt']['spec'] and len(sl)>1:
                    L=sorted(sl); 
                    for t in r.sample(L,min(2,len(L))): 
                        if t: cases.append((t,'spec',True))
                    t=list(max(sl,key=len)); r.shuffle(t); t=tuple(t); cases.append((t,'spec',t in sl))
            for ci,(t,w,exp) in enumerate(cases):
                path=f"{d}/f{sd}_{net}_{ci}.p"; open(path,'w').write(emit(m,t,w)); keep=False
                for fl in MODES[net]:
                    res=runp(path,fl); stats['runs']+=1
                    if res!=('BUG' if exp else 'ok'):
                        keep=True; k=net+' '+' '.join(fl)+(' false-PASS' if exp and res=='ok' else ' false-BUG' if res=='BUG' else ' '+res[:200]); bad.setdefault(k,[]).append((path,n,sorted(bugs)))
                if not keep: os.remove(path)
    print(stats)
    for k,v in sorted(bad.items()): print(len(v),k,[(os.path.basename(x[0]),x[1],x[2]) for x in v[:6]])
main()
