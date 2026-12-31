#!/usr/bin/env python3
"""Compares `p verify` with `p check` on random small models that have specs.

If the verifier passes a model, the exhaustive checker must find no bug in it. Seeds from 5000 up
make models whose handlers are fine as one step but usually not when another machine runs in the
middle. Seeds from 9000 up make the same models with invariants about what waits (`unsent`), so
that some have a proof. If PLean's outbox releases everything in the step of the handler
(`World.release` in `PLean/Semantics/Outbox.lean`), this script must fail on seeds from 5000 up.

  verify_vs_check.py --p target/debug/p [--from 0] [--to 30] [--jobs 4]

Needs a built PLean (`PLEAN_ROOT`).
"""
import argparse
import collections
import concurrent.futures
import os
import random
import re
import subprocess
import tempfile


def sends_all(events, payload=''):
    """Code that never runs. A spec may only observe events that the system can send."""
    return 'if (false) { %s }' % ' '.join('announce %s%s;' % (e, payload) for e in events)


def model(seed):
    r=random.Random(seed); ev=['e1','e2','e3']; n=r.choice([2,2,3]); names=['A','B','C'][:n]
    obs=r.sample(ev,r.choice([1,2,2,3])); two=r.random()<.4
    def expr(): return r.choice(['x','k','1','x + k','2'])
    def cond():
        a=r.choice(['x == 0','x > 0','k > 0','x < 3','k == x','k in m','!(k in m)','x >= 0'])
        return a
    def act(depth=0):
        q=r.random()
        if q<.3: return 'x = %s;'%expr()
        if q<.4: return 'x = x + 1;'
        if q<.5: return 'm[k] = %s;'%expr()
        if q<.55: return 'if (k in m) { x = m[k]; }'
        if q<.6: return 'x = m[k];'
        if q<.82: return 'assert %s;'%cond()
        if depth<1: return 'if (%s) { %s } else { %s }'%(cond(),act(1),act(1))
        return 'x = 0;'
    states=['S','T'] if two else ['S']; sb=''
    for s in states:
        b=''
        if s=='S' and r.random()<.25: b+=' entry { x = %d; }'%r.choice([0,1,2])
        for e in obs:
            q=r.random()
            if q<.12: b+=' ignore %s;'%e; continue
            if two and q<.35: b+=' on %s goto %s;'%(e,r.choice(states)); continue
            a=' '.join(act() for _ in range(r.choice([1,1,2])))
            if two and r.random()<.4: a+=' goto %s;'%r.choice(states)
            b+=' on %s do (k: int) { %s }'%(e,a)
        sb+=' %sstate %s {%s }'%('start ' if s=='S' else '',s,b)
    spec='spec W observes %s { var x: int; var m: map[int, int];%s }'%(', '.join(obs),sb)
    def body(me,depth=0):
        out=[]
        for _ in range(r.choice([1,1,2,2,3]) if depth==0 else 1):
            q=r.random(); e=r.choice(ev); v=r.choice(['0','1','n'])
            if q<.45: out.append('announce %s, %s;'%(e,v))
            elif q<.7: out.append('send this, %s, %s;'%(e,v))
            elif q<.85 and depth==0: out.append('if (%s) { %s } else { %s }'%(r.choice(['$','n > 0']),body(me,1),body(me,1)))
            else: out.append('n = n + 1;')
        return ' '.join(out)
    ms=''
    for i,a in enumerate(names):
        new=''
        if a=='A': new=' '.join('new %s();'%b for b in names[1:]); 
        b=body(a); parts=[new,b] if r.random()<.6 else [b,new]
        if a=='A': parts.insert(0,sends_all(obs,', 0'))
        on=''.join(' on %s do (k: int) { %s }'%(e,'n = 0; '+(('announce %s, k;'%r.choice([z for z in ev if z>e])) if e!='e3' and r.random()<.5 else '')) if r.random()<.35 else ' ignore %s;'%e for e in ev)
        ms+='machine %s { var n: int; start state S { entry { %s }%s } }\n'%(a,' '.join(parts),on)
    return 'event e1: int; event e2: int; event e3: int;\n%s%s\n\ntest tc [main=A]: assert W in { %s };\n'%(ms,spec,', '.join(names))
def order(seed, waiting=False):
    """Balanced handlers: fine if a handler is one step, usually not if another machine runs inside."""
    r=random.Random(seed); names=['A','B']
    def bal():
        q=r.random()
        if q<.35: return ['announce up;','announce down;']
        if q<.5: return ['send this, up;','send this, down;']
        if q<.65: return ['if ($) { announce up; announce down; }']
        if q<.75: return ['if (n > 0) { n = 0; }','announce up;','n = 1;','announce down;']
        if q<.85: return ['announce up;','send this, other;','announce down;']
        return ['announce check;']
    def body(): return ' '.join(x for _ in range(r.choice([1,1,2])) for x in bal())
    b=[r.choice([body(),'announce check;','announce check;'])]
    a=body() if r.random()<.75 else 'announce check;'
    ig=' ignore up, down, check, other;'
    if r.random()<.35: ig=' ignore up, down, check; on other do { %s }'%r.choice(['announce check;','n = 2;'])
    first='new B(); '+a if r.random()<.6 else a+' new B();'
    first=sends_all(['up','down','check'])+' '+first
    spec=r.choice(['spec W observes up, down, check { var x: int; start state S { on up do { x = x + 1; } on down do { x = x - 1; } on check do { assert x == 0; } } }\ninvariant zero: W.x == 0;',
      'spec W observes up, down, check { start state S { on up goto T; ignore down, check; } state T { on down goto S; } }\ninvariant in_s: W is S;'])
    if waiting:
        for now, then in [('W.x == 0', 'W.x == 1'), ('W is S', 'W is T')]:
            i = spec.find('\ninvariant')
            if now in spec[i:]:
                spec = spec[:i] + ('\ninvariant quiet: (forall (e: down) :: !(unsent e)) ==> %s;'
                    '\ninvariant middle: forall (e: down) :: unsent e ==> %s;'
                    '\ninvariant front: forall (e: up) :: !(unsent e);' % (now, then))
                break
    return 'event up; event down; event check; event other;\nmachine A { var n: int; start state S { entry { %s }%s } }\nmachine B { var n: int; start state S { entry { %s }%s } }\n%s\n\ntest tc [main=A]: assert W in { A, B };\n'%(first,ig,b[0],ig,spec)


def verdicts(p, folder, seed):
    path = os.path.join(folder, f"m{seed}.p")
    with open(path, "w") as f:
        f.write(order(seed, seed >= 9000) if seed >= 5000 else model(seed))
    compiled = subprocess.run([p, "compile", "-pf", path], capture_output=True, text=True, timeout=120)
    if compiled.returncode:
        raise SystemExit(f"{path} does not compile:\n{compiled.stdout}{compiled.stderr}")
    check = subprocess.run(
        [p, "check", "-pf", path, "-tc", "tc", "--mode", "pex", "--default-buffer", "bag",
         "-o", os.path.join(folder, f"c{seed}")],
        capture_output=True, text=True, timeout=120)
    verify = subprocess.run(
        [p, "verify", "--auto", "-pf", path, "-j", "2", "-o", os.path.join(folder, f"v{seed}")],
        capture_output=True, text=True, timeout=300)
    found = re.search(r"^p verify \[([^\]]*)", verify.stdout, re.M)
    return seed, check.returncode, found.group(1) if found else "no verdict"


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--p", required=True)
    a.add_argument("--from", dest="first", type=int, default=0)
    a.add_argument("--to", type=int, default=30)
    a.add_argument("--jobs", type=int, default=4)
    a = a.parse_args()
    folder = tempfile.mkdtemp(prefix="verify_vs_check_")
    count, wrong = collections.Counter(), []
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for seed, code, verdict in pool.map(
                lambda s: verdicts(os.path.abspath(a.p), folder, s), range(a.first, a.to)):
            check = {0: "no bug", 1: "bug", 3: "incomplete"}.get(code, f"exit {code}")
            count[check, verdict] += 1
            if code == 1 and verdict.startswith("PASS"):
                wrong.append(seed)
    for (check, verdict), n in sorted(count.items()):
        print(f"{n:5}  check: {check:12} verify: {verdict}")
    if wrong:
        print(f"PROVED ALTHOUGH THERE IS A BUG, seeds {wrong}, in {folder}")
    return bool(wrong)


if __name__ == "__main__":
    raise SystemExit(main())
