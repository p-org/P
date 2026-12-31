import random,subprocess,sys,os
import os
P=os.environ.get('P_BIN','target/release/p')
def gen(r):
    n=r.choice([2,3]); 
    # W program: phase list of ops
    def ops(d=0):
        o=[]
        for _ in range(r.choice([1,1,2])):
            k=r.random()
            if k<.3: o.append(f"send c, eA, this;")
            elif k<.45: o.append(f"send c, eB, (w=this, n=x);")
            elif k<.6: o.append(f"x = {r.randrange(3)};")
            elif k<.7: o.append("announce eS, this;")
            elif k<.8 and d<1: o.append("if ($) {"+ops(1)+"} else {"+ops(1)+"}")
            elif k<.9: o.append("if (p != default(machine) && p != this) { send p, eP, this; }")
            else: o.append("x = x + 1;")
        return ' '.join(o)
    w=f"""machine W {{ var c: machine; var p: machine; var x: int;
  start state S {{ entry (cc: machine) {{ c = cc; {ops()} }} on eP do (q: machine) {{ p = q; {ops().replace('send p, eP, this;','x = x + 1;')} }} on eR do (q: machine) {{ if (q != this) p = q; {ops().replace('send p, eP, this;','x = x + 1;')} }} }} }}"""
    ca=r.choice(["got += (m);","cnt = cnt + 1; last = m;","if (!(m in got)) { got += (m); send m, eR, m; }","if (last != default(machine)) send m, eR, last; last = m;","got += (m); if (sizeof(got) == 2) { send choose(got), eR, m; }"])
    cb=r.choice(["cnt = cnt + b.n;","if (b.w == last) cnt = cnt + 1;","got -= (b.w);","last = b.w;","if (b.w in got) { cnt = cnt + 1; } else { got += (b.w); }"])
    asr=r.choice([f"assert cnt != {r.randrange(1,5)}, \"H\";",f"assert sizeof(got) != {r.randrange(1,n+1)}, \"H\";","assert !(last != default(machine) && !(last in got) && sizeof(got) > 0), \"H\";",f"assert !(cnt == {r.randrange(1,4)} && last in got), \"H\";"])
    sp=r.choice(["if (f != default(machine) && f != m) k = k + 1; f = m; assert k != %d, \"H\";"%r.choice([1,2,3]),"if (m in g) k = k + 1; g += (m); assert k != %d, \"H\";"%r.choice([1,2]),"k = k + 1; assert k != %d, \"H\";"%r.randrange(2,6)])
    return f"""event eA: machine; event eB: (w: machine, n: int); event eS: machine; event eP: machine; event eR: machine;
spec Sp observes eS, eA {{ var f: machine; var g: set[machine]; var k: int; start state S {{ on eS do (m: machine) {{ {sp} }} on eA do (m: machine) {{ {r.choice(['','f = m;','g += (m);'])} }} }} }}
{w}
machine C {{ var got: set[machine]; var cnt: int; var last: machine;
  start state S {{ on eA do (m: machine) {{ {ca} {asr} }} on eB do (b: (w: machine, n: int)) {{ {cb} {asr} }} }} }}
machine Main {{ start state S {{ entry {{ var c: machine; var i: int; c = new C(); while (i < {n}) {{ new W(c); i = i + 1; }} }} }} }}
test tc [main=Main]: assert Sp in {{ Main, W, C }};
"""
M=[['--mode','pex','--no-liveness'],['--symmetry'],['--scalarset'],['--scalarset','--symmetry'],['--scalarset','--dpor','--no-liveness'],['--symmetry','--dpor','--no-liveness'],['--dpor'],['--dpor','--no-liveness'],['--bfs','--scalarset']]
B=[['--mode','pex','--default-buffer','bag'],['--default-buffer','bag','--scalarset'],['--default-buffer','bag','--symmetry']]
def run(p,f):
    x=subprocess.run([P,'check','-pf',p,'--max-depth','100000','--max-states','300000','--timeout','10','--no-shrink']+f,capture_output=True,text=True); return x.returncode if '[' in x.stdout else 'ERR'+(x.stderr+x.stdout)[:200]
a,b=int(sys.argv[1]),int(sys.argv[2]); d=sys.argv[3]; os.makedirs(d,exist_ok=True); c={0:0,1:0}; bad=[]
for s in range(a,b):
    p=f'{d}/s{s}.p'; open(p,'w').write(gen(random.Random(s))); keep=0
    for G in (M,B):
        rs=[run(p,f) for f in G]; c[rs[0]]=c.get(rs[0],0)+1
        for f,x in zip(G[1:],rs[1:]):
            if x!=rs[0]: bad.append((s,' '.join(f),rs[0],x)); keep=1
    if not keep: os.remove(p)
print(c,len(bad)); print(*bad[:30],sep='\n')
