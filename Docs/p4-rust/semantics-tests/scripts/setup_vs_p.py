#!/usr/bin/env python3
"""Compares `p check` with the reference interpreter on programs whose main machine creates the system.

The interpreter explores every interleaving, also those in which a new machine runs before the setup
ends. `p` leaves them out (SEMANTICS 2.1a). Both must find a bug in the same programs.

usage: P_BIN=target/release/p python3 setup_vs_p.py FIRST LAST DIR     (keeps differing programs in DIR)
"""
import importlib.util, os, random, subprocess, sys
here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('ref', os.path.join(here, '..', 'reference_interpreter.py'))
ref = importlib.util.module_from_spec(spec); spec.loader.exec_module(ref)
P = os.environ.get('P_BIN', 'target/release/p')
EVS = ['e1', 'e2', 'e3', 'e4']
NOTES = ['n' + k for k in 'ABDNM'] + ['x' + k for k in 'ABDNM']
MODES = [['--mode', 'pex'], ['--bfs'], ['--dpor'], ['--dpor', '--no-liveness'], ['--symmetry'], ['--scalarset'], ['-s', '300']]

def program(r):
    feats = ref.F('bag', idle=True, asserts=True, assume=True)
    if r.random() < .7: feats['actions'] = 1
    # The interpreter takes a state whose only step ends in a false `assume` for a deadlock.
    del feats[r.choice(['assume', 'recv'])]
    p = ref.gen_main(r, feats)
    text = repr(p['kinds'])
    sent = [e for e in EVS + NOTES if f"('announce', '{e}'" in text or any(f"('send', '{t}', '{e}'" in text for t in ('p', '_x', 'this', 'c', 'r0', 'r1', 'r2'))]
    if not sent: return None
    a, b = r.choice(sent), r.choice(sent)      # a spec that forbids one order
    p['observes'] = {a, b}
    def step(seen, ev, pay):
        if ev == b and seen: raise AssertionError('order')
        return seen or ev == a
    p['spec'] = dict(init=False, step=step); p['order'] = (a, b)
    return p

def to_p(p):
    ref_type = {'p', 'c', 'r0', 'r1', 'r2', '_x'}; name = lambda f: 'xx' if f == '_x' else f
    def val(x):
        if x is None: return 'default(machine)'
        if not isinstance(x, tuple): return str(x)
        return name(x[1]) if x[0] == 'f' else f'{x[1]} {x[0]} {x[2]}'
    def cond(c):
        if c in (True, False): return str(c).lower()
        return f'{name(c[1])} {c[0]} {val(c[2])}'
    def body(b):
        o = []
        for s in b:
            k = s[0]
            if k == 'send': o.append(f'send {name(s[1])}, {s[2]}, {val(s[3])};')
            elif k == 'announce': o.append(f'announce {s[1]};' if s[1] not in EVS else f'announce {s[1]}, {val(s[2])};')
            elif k == 'new': o.append(f'{s[1]} = new {s[2]}({val(s[3])});')
            elif k == 'set': o.append(f'{s[1]} = {val(s[2])};')
            elif k == 'goto': o.append(f'goto {s[1]};')
            elif k == 'raise': o.append(f'raise {s[1]}, {val(s[2])};')
            elif k == 'halt': o.append('raise halt;')
            elif k == 'if': o.append(f'if ({cond(s[1])}) {{ {body(s[2])} }} else {{ {body(s[3])} }}')
            elif k == 'choose': o.append(f'{s[1]} = choose(1);')
            elif k == 'assert': o.append(f'assert {cond(s[1])}, "{s[2]}";')
            elif k == 'assume': o.append(f'assume {cond(s[1])};')
            elif k == 'recv': o.append('receive { ' + ' '.join(f'case null: {{ {body(b)} }}' if e == 'idle' else f'case {e}: (q: machine) {{ xx = q; {body(b)} }}' for e, b in s[1]) + ' }')
        return ' '.join(o)
    out = [f'event {e}: machine;' for e in EVS] + [f'event {e};' for e in NOTES]
    a, b = p['order']
    on = lambda e: f'on {e} do (q: machine)' if e in EVS else f'on {e} do'
    chk = lambda e: ('assert !seen, "order"; ' if e == b else '') + ('seen = true;' if e == a else '')
    out.append(f'spec Order observes {", ".join(sorted(p["observes"]))} {{ var seen: bool; start state S {{ ' + ' '.join(f'{on(e)} {{ {chk(e)} }}' for e in sorted(p['observes'])) + ' } }')
    for n, K in p['kinds'].items():
        fs = sorted(set(K['fields']) | {'c', 'xx', 'p'})
        out.append(f'machine {n} {{ ' + ' '.join(f'var {f}: {"machine" if f in ref_type | {"xx"} else "int"};' for f in fs))
        for q, S in K['states'].items():
            start = q == K['start']
            out.append(f'  {"start " if start else ""}state {q} {{')
            par = ' (q: machine)' if start and n != 'M' else ''
            out.append(f'    entry{par} {{ xx = {"q" if par else "default(machine)"}; {body(S.get("entry", ()))} }}')
            if S.get('exit'): out.append(f'    exit {{ {body(S["exit"])} }}')
            for e, b2 in S.get('on', {}).items(): out.append(f'    on {e} do (q: machine) {{ xx = q; {body(b2)} }}')
            for k in ('defer', 'ignore'):
                if S.get(k): out.append(f'    {k} {", ".join(sorted(S[k]))};')
            for a, c, fair, b2 in S.get('actions', ()):
                out.append(f'    {"fair " if fair == "fair" else ""}action {a} when {cond(c)} {{ xx = default(machine); {body(b2)} }}')
            if S.get('idle'): out.append(f'    on null do {{ xx = default(machine); {body(S["idle"])} }}')
            out.append('  }')
        out.append('}')
    return '\n'.join(out + [f'test tc [main=M]: assert Order in {{ {", ".join(p["kinds"])} }};'])

def run_p(path, flags):
    r = subprocess.run([P, 'check', '-pf', path, '-tc', 'tc', '--max-depth', '100000', '--max-states', '1000000', '--no-shrink'] + flags, capture_output=True, text=True)
    if r.returncode == 3: return False if 'NOTHING CHECKED' in r.stdout else 'incomplete'
    if r.returncode not in (0, 1) or '[' not in r.stdout: return 'error: ' + (r.stderr + r.stdout).split('\n')[0][:200]
    return r.returncode == 1

def main():
    first, last, d = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]; os.makedirs(d, exist_ok=True)
    used = bugs = big = missed = acts = 0; bad = []
    for i in range(first, last):
        p = program(random.Random(f'setup/{i}'))
        if p is None: continue
        for buf in ('queue', 'perSender', 'bag'):
            sem = ref.REFI._replace(assumepause=True)
            R = ref.Interp(p, sem, buf, (), 20000).explore()
            if not R.complete or 'send to nobody' in R.errs: big += 1; continue
            used += 1; want = bool(R.errs or R.dead); bugs += want
            acts += any(st.get('actions') for K in p['kinds'].values() for st in K['states'].values())
            path = f'{d}/s{i}_{buf}.p'; open(path, 'w').write(to_p(p)); keep = False
            for fl in MODES:
                got = run_p(path, fl + ['--default-buffer', buf])
                if got != want:
                    if fl[0] == '-s' and got is False: missed += 1; continue     # random testing may miss a bug
                    keep = True; bad.append((path, fl, 'reference: ' + ('bug' if want else 'no bug'), f'p: {got}'))
            if not keep: os.remove(path)
    print(f'{used} programs ({bugs} with a bug, {acts} with actions, {big} skipped as too large), {len(bad)} differences; random testing missed {missed} bugs')
    for b in bad[:20]: print(' ', *b)
    sys.exit(bool(bad))
main()
