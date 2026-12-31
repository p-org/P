#!/usr/bin/env python3
"""Compares `p check` with ../reference_interpreter.py on random programs, most of them with actions.

    P_BIN=target/release/p python3 -I reference_vs_check.py [programs] [seed]

For each program: `p check` finds a bug exactly if the interpreter does, and of a kind that it found. If
there is none, a spec that fails for every sequence of events the interpreter did *not* see must pass,
and a spec that fails for one that it did see must fail.
"""
import importlib.util, json, multiprocessing, os, random, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
P = os.path.abspath(os.environ.get('P_BIN', 'target/release/p'))
spec = importlib.util.spec_from_file_location('ref', os.path.join(HERE, '..', 'reference_interpreter.py'))
ref = importlib.util.module_from_spec(spec); spec.loader.exec_module(ref)

EVENTS = ['e1', 'e2', 'e3', 'e4']
SEM = ref.REFI._replace(assumepause=True)
MODES = [['--mode', 'pex'], ['--bfs', '--exact-state'], ['--symmetry'], ['--scalarset']]
BUFFERS = ('bag', 'perSender', 'queue')

def features(r):
    f = {k: 1 for k in ('new', 'raise', 'defer', 'recv', 'halt', 'choose', 'if', 'exit') if r.random() < .5}
    f['buffers'] = BUFFERS
    if r.random() < .85: f['actions'] = 1
    if r.random() < .3: f['idle'] = 1
    if r.random() < .25: f['assert'] = 1
    if r.random() < .15: f['assume'] = 1
    return f

def text(prog, check=''):
    """The program as P. A driver creates the machines and tells each one who the others are."""
    names = [i for i, _, _ in prog['setup']]
    def value(x): return f'{x[1]} + {x[2]}' if isinstance(x, tuple) else str(x)
    def cond(c): return str(c).lower() if c in (True, False) else f'{c[1]} {c[0]} {c[2]}'
    def target(t): return 'this' if t == 'this' else 'm' + t[1:] if t[0] == '@' else t
    def body(b): return ' '.join(map(stmt, b))
    def stmt(o):
        k = o[0]
        if k == 'send' and o[1] == '@N': return 'assert false;'   # nobody has this name; such programs are skipped
        if k == 'send': return f'send {target(o[1])}, {o[2]};'
        if k == 'announce': return f'announce {o[1]};'
        if k == 'new': return f'{o[1]} = new {o[2]}(({", ".join("m" + n for n in names)}));'
        if k == 'set': return f'{o[1]} = {value(o[2])};'
        if k == 'goto': return f'goto {o[1]};'
        if k == 'raise': return f'raise {o[1]};'
        if k == 'halt': return 'raise halt;'
        if k == 'if': return f'if ({cond(o[1])}) {{ {body(o[2])} }} else {{ {body(o[3])} }}'
        if k == 'choose': return f'{o[1]} = choose({len(o[2]) - 1});'
        if k == 'assert': return f'assert {cond(o[1])};'
        if k == 'assume': return f'assume {cond(o[1])};'
        if k == 'recv':
            return 'receive { ' + ' '.join(f'case {"null" if e == "idle" else e}: {{ {body(b)} }}' for e, b in o[1]) + ' }'
        raise ValueError(o)
    peers = '(' + ', '.join('machine' for _ in names) + ')'
    learn = ' '.join(f'm{n} = p.{i};' for i, n in enumerate(names))
    seen = sorted(prog['observes'])
    out = [f'event {e};' for e in sorted(set(EVENTS) | set(seen) | {f'{c}{n}' for c in 'nx' for n in names + ['N']})]
    out += [f'event ePeers: {peers};', f'spec Log observes {", ".join(seen)} {{ var l: seq[int]; start state S {{']
    for i, e in enumerate(seen): out.append(f'  on {e} do {{ l += (sizeof(l), {i}); {check} }}')
    out.append('} }')
    for name, kind in prog['kinds'].items():
        out.append(f'machine {name} [buffer = {kind["buffer"]}] {{ var v: int; var k: int; var c: machine; '
                   + ' '.join(f'var m{n}: machine;' for n in names))
        if name in names:
            out.append(f'  start state Boot {{ defer {", ".join(EVENTS)}; on ePeers do (p: {peers}) {{ {learn} goto s0; }} }}')
        else:
            out.append(f'  start state Boot {{ entry (p: {peers}) {{ {learn} goto s0; }} }}')
        for sn, st in kind['states'].items():
            out.append(f'  state {sn} {{')
            for key in ('entry', 'exit'):
                if st.get(key): out.append(f'    {key} {{ {body(st[key])} }}')
            for e, b in st.get('on', {}).items(): out.append(f'    on {e} do {{ {body(b)} }}')
            for key in ('defer', 'ignore'):
                if st.get(key): out.append(f'    {key} {", ".join(sorted(st[key]))};')
            if 'idle' in st: out.append(f'    on null do {{ {body(st["idle"])} }}')
            for a, c, fair, b in st.get('actions', ()):
                out.append(f'    {"fair " if fair == "fair" else ""}action {a} when {cond(c)} {{ {body(b)} }}')
            out.append('  }')
        out.append('}')
    out.append('machine Main { var never: bool; start state S { entry { ' + ' '.join(f'var m{n}: machine;' for n in names)
               + f' var p: {peers}; ' + ' '.join(f'm{n} = new {n}();' for n in names)
               + f' p = ({", ".join("m" + n for n in names)}); ' + ' '.join(f'send m{n}, ePeers, p;' for n in names)
               + ' if (never) { ' + ' '.join(f'announce {e};' for e in seen) + ' } } } }')   # so that the spec may observe them
    out.append(f'test tc [main=Main]: assert Log in {{ Main, {", ".join(prog["kinds"])} }};')
    return '\n'.join(out)

def run(path, src, mode):
    with open(path, 'w') as f: f.write(src)
    r = subprocess.run([P, 'check', '--json', '--no-shrink', '-pf', path, '-tc', 'tc', '--max-depth', '100000',
                        '--max-states', '1000000', '--timeout', '60'] + mode, capture_output=True, text=True)
    try: report = json.loads(r.stdout)['reports'][0]
    except Exception: raise SystemExit(f'p failed on {path}: {r.stdout[:1500]}{r.stderr[:1500]}')
    return report['bug']['category'] if report.get('bug') else report['verdict']

def one(job):
    seed, i, folder = job
    r = random.Random(f'{seed}/{i}')
    prog = ref.gen(r, features(r))
    I = ref.Interp(prog, SEM, None, ('obs',), 10000); R = I.explore()
    if not R.complete or 'send to nobody' in R.errs: return 'too large', None
    actions = [a for k in prog['kinds'].values() for st in k['states'].values() for a in st.get('actions', ())]
    path = os.path.join(folder, f'{i}.p')
    kinds = ({'deadlock'} if R.dead else set()) | ({'other'} if R.errs else set())
    def wrong(what, src): return 'WRONG', f'program {i} ({path}): {what}\n{src}'
    for mode in r.sample(MODES, 2):
        src = text(prog); got = run(path, src, mode)
        # `all_runs_discarded`: every run was discarded by a false `assume`.
        got = {'pass': None, 'all_runs_discarded': None, 'deadlock': 'deadlock'}.get(got, 'other' if got in ('assertion_failure', 'unhandled_event', 'null_target') else got)
        if got not in (kinds or {None}): return wrong(f'{mode}: found {got}, expected one of {kinds or "nothing"}', src)
    if not kinds:
        seen = sorted(prog['observes']); logs = [[seen.index(e) for e, _ in o] for o in R.obs if o]
        is_log = lambda l: '(sizeof(l) == ' + str(len(l)) + ''.join(f' && l[{n}] == {x}' for n, x in enumerate(l)) + ')'
        if logs and len(logs) <= 150:
            src = text(prog, 'assert ' + ' || '.join(map(is_log, logs)) + ';')
            if run(path, src, MODES[0]) not in ('pass', 'all_runs_discarded'): return wrong('specs see an order that the rules exclude', src)
        for l in r.sample(logs, min(2, len(logs))):
            src = text(prog, f'assert !{is_log(l)};')
            if run(path, src, MODES[0]) != 'assertion_failure': return wrong(f'specs never see {l}', src)
    os.remove(path)
    label = '+'.join(sorted(kinds)) or 'no bug'
    # Would the answer be different if every action, or no action, had to happen?
    if any(a[2] == 'plain' for a in actions) and R.dead:
        for k in prog['kinds'].values():
            for st in k['states'].values():
                if 'actions' in st: st['actions'] = [(a, c, 'fair', b) for a, c, _, b in st['actions']]
        if not ref.Interp(prog, SEM, None, ('obs',), 10000).explore().dead: label += ', only because an action is plain'
    return label + (' (with actions)' if actions else ''), None

if __name__ == '__main__':
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1000
    seed = sys.argv[2] if len(sys.argv) > 2 else '1'
    folder = tempfile.mkdtemp(prefix='reference_vs_check_'); count = {}; wrong = []
    with multiprocessing.Pool(max(1, (os.cpu_count() or 4) - 4)) as pool:
        for label, message in pool.imap_unordered(one, [(seed, i, folder) for i in range(n)], 8):
            count[label] = count.get(label, 0) + 1
            if message: wrong.append(message)
    for label, k in sorted(count.items(), key=lambda x: -x[1]): print(f'{k:6}  {label}')
    if wrong: print(min(wrong, key=len) + '\n' + '\n'.join(w.split('\n')[0] for w in wrong)); sys.exit(f'{len(wrong)} programs differ')
    os.rmdir(folder)
