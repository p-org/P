#!/usr/bin/env python3
"""pref.py - small executable reference interpreter for the draft P 4 semantics.

Explores EVERY interleaving of a tiny program and returns what can be observed.
Run it with  python3 -I pref.py  (standard library only, one file on purpose,
because -I hides sibling modules). See `usage` at the bottom, or run with no args.

PROGRAM  = dict(kinds={name: KIND}, setup=[(id, kind, {field: value}), ...],
                observes={event,...}, spec=optional SPEC, faults=optional dict, main=optional id)
           main names the machine that a test creates; the other machines in `setup` are then none.
KIND     = dict(buffer='bag'|'perSender'|'queue', start=STATE, states={STATE: ST},
                durable={fields}, restart=BODY or absent)
ST       = dict(entry=BODY, exit=BODY, on={ev: BODY}, defer={ev}, ignore={ev},
                idle=BODY, actions=[(name, COND, 'plain'|'fair', BODY)])
BODY     = tuple of statements:
  ('send', T, ev, X) ('announce', ev, X) ('new', f, kind, X) ('set', f, X)
  ('goto', s) ('raise', ev, X) ('halt',) ('recv', ((ev or 'idle', BODY), ...))
  ('if', COND, BODY, BODY) ('choose', f, (vals)) ('assert', COND, label) ('assume', COND)
T = 'this' | '@ID' (a setup machine) | field name.   X = None | constant | ('f', field) | ('+', field, n)
COND = True | False | (op, field, constant) with op in == != < >= ; ('idlt', f, g)
A handler's payload is in field '_x'. Fields starting with '_' vanish when the handler ends.
SPEC = dict(init=value, step=function(value, ev, payload) -> value; raises AssertionError on failure)

SEMANTIC OPTIONS (class Sem), so that each claim is a comparison of two option sets:
  pause   every | skipfirst (draft S3) | f20 (plan F20) | atomic (PLean today)
  split   pause between the specs and the enqueue: queue (draft S5) | idle (queue, or target can idle) | none | all
  idle1   True: an `on idle` segment also pauses before its first visible operation (the fix)
  entry   loops: entry code after goto is part of the same step, except for a state whose entry code can lead back
          to it without a receive (SEMANTICS 2.5, 2.5b) | False: always the same step (today's VM) | True: always its own step (PLean today)
  assumepause  also pause before an `assume` that follows a visible operation in the same segment
  crash   any (between any two statements) | points (before a visible operation, a durable write or a halt) | pauses (only where the machine pauses) | cut (as any; use with atomic)
  before  True: an event whose order is asked for by `before` counts as observed for the pause rule
  ids     path (creator, n) | global (one counter)
  newpause  True: the f20 rule also pauses before `new` (creations are visible to refinement)
  dup     any (a duplicate may stand anywhere after its original) | end (only at the end of the buffer)
  setup   True: the rule of 2.1a. No other machine runs before the first segment of `main` ends, is about to
          send or announce, or is at a false `assume` after a `new`
          'hold': wrong on purpose, a false `assume` does not end the setup
          'late': wrong on purpose, the setup goes on until the segment ends
  splitcrash  sender crashes between the specs and the enqueue: keep (message still arrives) | drop
"""
import sys, random, itertools
from collections import namedtuple, deque

Sem = namedtuple('Sem', 'pause split idle1 entry crash before ids newpause splitcrash assumepause dup setup',
                 defaults=('skipfirst', 'queue', False, 'loops', 'any', False, 'path', False, 'keep', False, 'any', False))
# status: start (entry pending) | ready | run | wait | crashed | halted
# boot: (argument,) while the start state's entry code has not finished, else None
M = namedtuple('M', 'kind st fields status cont buf did src born boot', defaults=(None,))
# setup: the setup of `main` is not over
C = namedtuple('C', 'ms spec obs sent hist faults err nid setup', defaults=(False,))

def fz(d): return tuple(sorted(d.items(), key=lambda kv: kv[0]))

class Interp:
    def __init__(s, prog, sem, buffer=None, track=('obs',), limit=60000):
        s.p, s.sem, s.track, s.limit = prog, sem, track, limit
        s.over = buffer
        s.kinds = prog['kinds']
        s.obsd = set(prog.get('observes', ()))
        s.canidle = {k: any('idle' in st or s._recvidle(st) for st in K['states'].values())
                     for k, K in s.kinds.items()}
        s.own = {(k, q) for k, K in s.kinds.items() for q in K['states']
                 if sem.entry is True or sem.entry == 'loops' and s._loops(K['states'], q)}

    def _loops(s, states, q0):
        "can the entry code of q0 lead back to q0 through goto and raise alone, with no receive on the way?"
        seen, todo = set(), [(q0, 'entry')]
        while todo:
            q, key = todo.pop()
            st = states[q]
            def walk(b):
                for x in b:
                    if x[0] == 'recv': return
                    if x[0] == 'if': walk(x[2]); walk(x[3])
                    n = (x[1], 'entry') if x[0] == 'goto' else (q, x[1]) if x[0] == 'raise' else None
                    if n and n not in seen: seen.add(n); todo.append(n)
            walk(st.get('entry', ()) if key == 'entry' else st.get('on', {}).get(key, ()))
        return (q0, 'entry') in seen

    def _recvidle(s, st):
        def walk(b):
            for x in b:
                if x[0] == 'recv':
                    if any(e == 'idle' or walk(bb) for e, bb in x[1]): return True
                if x[0] == 'if' and (walk(x[2]) or walk(x[3])): return True
            return False
        bodies = [st.get('entry', ()), st.get('exit', ()), st.get('idle', ())]
        bodies += list(st.get('on', {}).values()) + [a[3] for a in st.get('actions', ())]
        return any(walk(b) for b in bodies)

    def bufkind(s, kind): return s.over or s.kinds[kind].get('buffer', 'bag')
    def S(s, m): return s.kinds[m.kind]['states'][m.st]

    # ---- initial configuration = the end of the setup segment (T1)
    def init(s):
        ms = {}
        for mid, kind, f in s.p['setup']:
            f = dict(s.kinds[kind].get('fields', {}), **f)
            ms[mid] = s.mkstart(M(kind, s.kinds[kind]['start'], fz(f), 'start', (), (), False, '', 0))
        sp = s.p.get('spec')
        return C(fz(ms), sp['init'] if sp else None, (), (), (), fz(s.p.get('faults', {})), None, 0,
                 bool(s.sem.setup) and bool(s.p.get('main')) and ms[s.p['main']].status == 'start')

    def mkstart(s, m):   # no step when there is no entry code (4.11)
        return m._replace(boot=(dict(m.fields).get('_x'),)) if s.S(m).get('entry') else m._replace(status='ready')

    # ---- values
    def val(s, x, f):
        if isinstance(x, tuple):
            if x[0] == 'f': return f.get(x[1])
            if x[0] == '+': return f.get(x[1], 0) + x[2]
        return x
    def tgt(s, t, me, f):
        return me if t == 'this' else t[1:] if t[0] == '@' else f.get(t)
    def cond(s, c, f):
        if c in (True, False): return c
        op, a, b = c
        if op == 'idlt': return f[a] < f[b]
        a = f.get(a)
        return {'==': a == b, '!=': a != b}[op] if op in ('==', '!=') else (a < b if op == '<' else a >= b)

    # ---- which messages may be taken now (B2); halt is always acceptable unless deferred
    def eligible(s, m):
        if m.status == 'ready':
            d = s.S(m).get('defer', ())
            ok = [i for i, x in enumerate(m.buf) if x[1] not in d]
        elif m.status == 'wait':
            cases = [e for e, _ in m.cont[0][1]]
            ok = [i for i, x in enumerate(m.buf) if x[1] in cases or x[1] == 'halt']
        else: return []
        bk = s.bufkind(m.kind)
        if bk == 'queue': return ok[:1]
        if bk == 'perSender':
            seen, r = set(), []
            for i in ok:
                if m.buf[i][0] not in seen: seen.add(m.buf[i][0]); r.append(i)
            return r
        return ok

    # ---- successors: list of (label, obligatory?, config)
    def succ(s, c):
        s.discarded = False   # a required step is possible, but a false `assume` ends every run that takes it
        if c.err: return []
        out = []; ms = dict(c.ms); fl = dict(c.faults)
        def must(label, ds):
            s.discarded |= not ds
            return [(label, True, d) for d in ds]
        for mid, m in c.ms:
            if c.setup and mid != s.p['main']: continue
            K = s.kinds[m.kind]
            if m.status == 'run':
                out += must(mid + ' continues', s.run(c, mid, m, True))
            elif m.status == 'start':
                m2 = m._replace(status='run', cont=tuple(s.S(m)['entry']) + ((('_fin',),) if m.boot else ()), did=False, src='entry')
                out += must(mid + ' runs entry of ' + m.st, s.run(c, mid, m2))
            if m.status in ('ready', 'wait'):
                el = s.eligible(m); seen = set()
                for i in el:
                    x = m.buf[i]
                    if s.bufkind(m.kind) == 'bag' and x in seen: continue
                    seen.add(x)
                    out += must(f'{mid} takes {x[1]} from {x[0]}', s.deliver(c, mid, m, i))
                if not el:
                    body = None
                    if m.status == 'ready' and 'idle' in s.S(m): body, rest = s.S(m)['idle'], ()
                    if m.status == 'wait':
                        for e, b in m.cont[0][1]:
                            if e == 'idle': body, rest = b, m.cont[1:]
                    if body is not None:
                        m2 = m._replace(status='run', cont=tuple(body) + rest, did=s.sem.idle1, src='idle')
                        out += must(mid + ' runs on idle', s.run(c, mid, m2))
            if m.status == 'ready':
                for (n, g, fair, b) in s.S(m).get('actions', ()):
                    if s.cond(g, dict(m.fields)):
                        m2 = m._replace(status='run', cont=tuple(b), did=False, src='action')
                        ds = s.run(c, mid, m2)
                        out += must(f'{mid} fires {n}', ds) if fair == 'fair' else [(f'{mid} fires {n}', False, d) for d in ds]
            if fl.get('crash ' + m.kind, 0) > 0 and m.status not in ('crashed', 'halted'):
                out.append((mid + ' crashes', False, s.crash(c, mid, m)))
            if m.status == 'crashed' and 'restart' in K:
                if m.boot:      # the start state's entry code never finished: it runs again
                    out.append((mid + ' restarts', False, s.put(c, mid, m._replace(status='start', fields=fz(dict(m.fields, _x=m.boot[0]))))))
                    continue
                m2 = m._replace(status='run', cont=tuple(K['restart']), did=False, src='restart')
                out += [(mid + ' restarts', False, d) for d in s.run(c, mid, m2)]
            for i, x in enumerate(m.buf):
                for w in ('lose', 'dup'):
                    k = w + ' ' + x[1]
                    if fl.get(k, 0) > 0:
                        bs = [m.buf[:i] + m.buf[i+1:]] if w == 'lose' else [m.buf + (x,)] if s.sem.dup == 'end' else \
                             [m.buf[:j] + (x,) + m.buf[j:] for j in range(i + 1, len(m.buf) + 1)]
                        for b in bs:
                            c2 = s.put(c, mid, m._replace(buf=s.canon(m.kind, b)))
                            out.append((f'{w} {x[1]} for {mid}', False, c2._replace(faults=fz(dict(fl, **{k: fl[k]-1})))))
        return out

    def put(s, c, mid, m):
        d = dict(c.ms); d[mid] = m
        return c._replace(ms=fz(d))
    def canon(s, kind, buf):
        return tuple(sorted(buf, key=repr)) if s.bufkind(kind) == 'bag' else buf

    def crash(s, c, mid, m):
        K = s.kinds[m.kind]; f = dict(m.fields)
        keep = {k: v for k, v in f.items() if k in K.get('durable', ())}
        fl = dict(c.faults); fl['crash ' + m.kind] -= 1
        # a message already shown to the specs (split send) is on the network: it still arrives
        if s.sem.splitcrash == 'keep' and m.cont and m.cont[0][0] == '_enq': c = s.enqueue(c, m.cont[0][1], m.cont[0][2])
        m = dict(c.ms)[mid]._replace(st=K['start'], fields=fz(dict(K.get('fields', {}), **keep)), status='crashed',
                                     cont=(), did=False, src='')
        return s.put(c, mid, m)._replace(faults=fz(fl))

    def deliver(s, c, mid, m, i):
        snd, ev, pay = m.buf[i]
        m = m._replace(buf=m.buf[:i] + m.buf[i+1:])
        f = dict(m.fields); f['_x'] = pay; st = s.S(m)
        if m.status == 'wait':
            hit = [b for e, b in m.cont[0][1] if e == ev]
            if not hit:                                                       # halt ends a receive
                h = st.get('on', {}).get('halt', (('halt',),)) if 'halt' not in st.get('ignore', ()) else ()
                return s.run(c, mid, m._replace(status='run', cont=tuple(h), fields=fz(f), did=False, src='msg'))
            m = m._replace(status='run', cont=tuple(hit[0]) + m.cont[1:], fields=fz(f), did=False, src='recv')
            return s.run(c, mid, m)
        if ev in st.get('ignore', ()): return [s.put(c, mid, m)]
        if ev not in st.get('on', {}):
            if ev == 'halt': return s.run(c, mid, m._replace(status='run', cont=(('halt',),), did=False, src='msg'))
            return [c._replace(err=f'unhandled {ev} at {mid}')]
        return s.run(c, mid, m._replace(status='run', cont=tuple(st['on'][ev]), fields=fz(f), did=False, src='msg'))

    def halted(s, m): return m._replace(status='halted', buf=(), cont=(), did=False, src='')

    # ---- S4: specs run synchronously, all of them, before anything else
    def specs(s, c, ev, pay, sender, tgt):
        if 'hist' in s.track: c = c._replace(hist=c.hist + ((sender, tgt, ev, pay),))
        if ev in s.obsd:
            if 'obs' in s.track: c = c._replace(obs=c.obs + ((ev, pay),))
            if s.p.get('spec'):
                try: c = c._replace(spec=s.p['spec']['step'](c.spec, ev, pay))
                except AssertionError as e: c = c._replace(err=f'spec: {e}')
        return c
    def enqueue(s, c, t, msg):
        m = dict(c.ms).get(t)
        if m is None: return c._replace(err='send to nobody')
        if 'sent' in s.track: c = c._replace(sent=tuple(sorted(c.sent + ((msg, t),), key=repr)))
        if m.status == 'halted': return c
        return s.put(c, t, m._replace(buf=s.canon(m.kind, m.buf + (msg,))))

    def pauses(s, op, m, c, f, mid):
        """does the machine pause BEFORE this visible operation?"""
        P = s.sem.pause
        if P == 'every': return True
        if P == 'atomic' or not m.did: return False
        if P == 'skipfirst': return True
        if P == 'f20obs': return op[0] != 'new' and (op[2] if op[0] == 'send' else op[1]) in s.obsd
        if op[0] == 'new': return s.sem.newpause
        ev = op[2] if op[0] == 'send' else op[1]
        if ev in s.obsd or s.sem.before: return True
        if op[0] == 'announce': return False
        t = dict(c.ms).get(s.tgt(op[1], mid, f))
        return t is not None and (s.bufkind(t.kind) == 'queue' or s.canidle[t.kind])

    # ---- run one machine until it pauses, waits or finishes; returns every outcome
    def run(s, c, mid, m, resumed=False):
        res = []; work = [(c, m, resumed)]; steps = 0
        dur = s.kinds[m.kind].get('durable', ())
        crashable = lambda c, m: dict(c.faults).get('crash ' + m.kind, 0) > 0 and (s.sem.crash in ('any', 'cut') or
            s.sem.crash == 'points' and bool(m.cont) and (m.boot and m.cont[0][0] in ('_fin', 'goto', 'raise') or
                                                          m.cont[0][0] in ('send', 'announce', 'new', 'halt', '_halted', 'assume') or
                                                          m.cont[0][0] in ('set', 'choose') and m.cont[0][1] in dur))
        while work:
            c, m, go = work.pop(); steps += 1
            if steps > 5000: raise RuntimeError('segment does not end')
            if crashable(c, m): res.append(s.crash(s.put(c, mid, m), mid, m))
            f = dict(m.fields)
            if c.setup and (not m.cont or m.cont[0][0] in ('recv', '_halted')): c = c._replace(setup=False)
            if not m.cont:                                                   # end of segment
                f = {k: v for k, v in f.items() if k[0] != '_'}
                res.append(s.put(c, mid, m._replace(status='ready', fields=fz(f), did=False, src='')))
                continue
            op, rest = m.cont[0], m.cont[1:]
            k = op[0]
            if c.setup and k in ('send', 'announce') and s.sem.setup != 'late': c = c._replace(setup=False)
            if c.setup and k == 'assume' and m.did and s.sem.setup is True and not s.cond(op[1], f): c, go = c._replace(setup=False), False
            if c.setup: go = True                                            # nobody else could run
            if k in ('send', 'announce', 'new') and not go and s.pauses(op, m, c, f, mid):
                res.append(s.put(c, mid, m)); continue
            if k == 'assume' and m.did and not go and s.sem.assumepause:
                res.append(s.put(c, mid, m)); continue
            nxt = lambda c, m2=None, **kw: work.append((c, (m2 or m)._replace(**dict(dict(cont=rest), **kw)), False))
            if k == '_enq':
                c2 = s.enqueue(s.put(c, mid, m), op[1], op[2])
                nxt(c2, dict(c2.ms)[mid] if c2.err is None else m)
            elif k == 'send':
                t = s.tgt(op[1], mid, f); pay = s.val(op[3], f); msg = (mid, op[2], pay)
                c2 = s.specs(c, op[2], pay, mid, t)
                if c2.err: res.append(c2); continue
                tk = dict(c.ms).get(t)
                sp = s.sem.split
                split = tk is not None and s.sem.pause != 'atomic' and (sp == 'all' or
                        sp in ('queue', 'idle') and s.bufkind(tk.kind) == 'queue' or sp == 'idle' and s.canidle[tk.kind])
                if split:
                    res.append(s.put(c2, mid, m._replace(cont=(('_enq', t, msg),) + rest, did=True))); continue
                c2 = s.enqueue(s.put(c2, mid, m), t, msg)
                if c2.err: res.append(c2); continue
                nxt(c2, dict(c2.ms)[mid], did=True)
            elif k == 'announce':
                c2 = s.specs(c, op[1], s.val(op[2], f), mid, None)
                if c2.err: res.append(c2)
                else: nxt(c2, did=True)
            elif k == 'new':
                K = s.kinds[op[2]]
                nid = f'{mid}.{m.born}' if s.sem.ids == 'path' else f'#{c.nid}'
                nf = dict(K.get('fields', {})); nf['_x'] = s.val(op[3], f)
                nm = s.mkstart(M(op[2], K['start'], fz(nf), 'start', (), (), False, '', 0))
                f[op[1]] = nid
                if 'hist' in s.track: c = c._replace(hist=c.hist + ((mid, nid, 'new ' + op[2], None),))
                nxt(s.put(c, nid, nm)._replace(nid=c.nid + 1), fields=fz(f), did=True, born=m.born + 1)
            elif k == 'set': f[op[1]] = s.val(op[2], f); nxt(c, fields=fz(f))
            elif k == 'choose':
                for v in op[2]:
                    f[op[1]] = v; nxt(c, fields=fz(f))
            elif k == 'if': nxt(c, cont=tuple(op[2] if s.cond(op[1], f) else op[3]) + rest)
            elif k == 'assert':
                if s.cond(op[1], f): nxt(c)
                else: res.append(c._replace(err=f'assert {op[2]} at {mid}'))
            elif k == 'assume':
                if s.cond(op[1], f): nxt(c)                                   # false: the run is discarded
            elif k == 'halt': nxt(c, cont=tuple(s.S(m).get('exit', ())) + (('_halted',),))
            elif k == '_halted': res.append(s.put(c, mid, s.halted(m)))
            elif k == '_fin': nxt(c, boot=None)
            elif k == 'raise':
                m = m._replace(boot=None)
                st = s.S(m); f['_x'] = s.val(op[2], f)
                if op[1] in st.get('ignore', ()): nxt(c, cont=())
                elif op[1] in st.get('on', {}): nxt(c, cont=tuple(st['on'][op[1]]), fields=fz(f))
                else: res.append(c._replace(err=f'unhandled raise {op[1]} at {mid}'))
            elif k == 'goto': nxt(c, boot=None, cont=tuple(s.S(m).get('exit', ())) + (('_enter', op[1]),))
            elif k == '_enter':
                m2 = m._replace(st=op[1]); f = {a: b for a, b in f.items() if a[0] != '_'}
                ent = tuple(s.S(m2).get('entry', ()))
                if ent and (m2.kind, op[1]) in s.own:
                    c = c._replace(setup=False)
                    res.append(s.put(c, mid, m2._replace(status='start', cont=(), fields=fz(f), did=False, src='')))
                else: nxt(c, m2, cont=ent, fields=fz(f))
            elif k == 'recv': res.append(s.put(c, mid, m._replace(status='wait', did=False, src='')))
            else: raise ValueError(op)
        return res

    # ---- explore everything
    def explore(s):
        i = s.init(); s.parent = {i: None}; q = deque([i]); R = Result()
        while q:
            c = q.popleft()
            ss = s.succ(c)
            R.add(s, c, ss)
            for lab, ob, d in ss:
                if d not in s.parent:
                    s.parent[d] = (c, lab); q.append(d)
            if len(s.parent) > s.limit: R.complete = False; break
        R.n = len(s.parent)
        return R
    def path(s, c):
        r = []
        while s.parent[c]: c, lab = s.parent[c]; r.append(lab)
        return r[::-1]

def view(c):
    "machine-state facts: control state, fields, status and buffer (as a multiset) of every machine"
    return tuple((mid, m.st, m.fields, m.status, tuple(sorted(m.buf, key=repr))) for mid, m in c.ms)

class Result:
    """obs: every order in which specs can see events; quiet: machine facts when nobody is mid-segment;
    both: quiet facts together with what specs saw; final/dead: ends of runs; errs: errors."""
    def __init__(r):
        for k in ('obs', 'quiet', 'both', 'hist', 'final', 'dead', 'errs', 'verdict'): setattr(r, k, {})
        r.complete = True
    def add(r, s, c, ss):
        r.obs.setdefault(c.obs, c); r.hist.setdefault(c.hist, c)
        if c.err: r.errs.setdefault(c.err, c); r.verdict.setdefault('bug', c); return
        if any(m.status == 'run' for _, m in c.ms): return
        v = (view(c), c.sent)
        r.quiet.setdefault(v, c); r.both.setdefault((v, c.obs, c.hist), c)
        if not any(ob for _, ob, _ in ss) and not s.discarded:
            r.final.setdefault((view(c), c.obs), c)
            if any(m.status == 'wait' for _, m in c.ms): r.dead.setdefault((view(c), c.obs), c)

def missing(a, b, what):
    "what can be observed in a but not in b"
    return {w: [k for k in getattr(a, w) if k not in getattr(b, w)] for w in what
            if any(k not in getattr(b, w) for k in getattr(a, w))}

# ------------------------------------------------------------------ printing
def show(prog):
    def x(e): return '' if e is None else f', {e[1]}' if isinstance(e, tuple) and e[0] == 'f' else f', {e[1]}+{e[2]}' if isinstance(e, tuple) else f', {e}'
    def cnd(c): return str(c).lower() if c in (True, False) else f'{c[1]} {c[0]} {c[2]}'
    def st(b):
        r = []
        for o in b:
            k = o[0]
            r.append({'send': lambda: f'send {o[1].lstrip("@")}, {o[2]}{x(o[3])};', 'announce': lambda: f'announce {o[1]}{x(o[2])};',
              'new': lambda: f'{o[1]} = new {o[2]}();', 'set': lambda: f'{o[1]} = {x(o[2])[2:]};', 'goto': lambda: f'goto {o[1]};',
              'raise': lambda: f'raise {o[1]}{x(o[2])};', 'halt': lambda: 'raise halt;',
              'recv': lambda: 'receive { ' + ' '.join((f'case {e} {{ {st(b)} }}') for e, b in o[1]) + ' }',
              'if': lambda: f'if ({cnd(o[1])}) {{ {st(o[2])} }}' + (f' else {{ {st(o[3])} }}' if o[3] else ''),
              'choose': lambda: f'{o[1]} = choose({list(o[2])});', 'assert': lambda: f'assert {cnd(o[1])}, "{o[2]}";',
              'assume': lambda: f'assume {cnd(o[1])};'}[k]())
        return ' '.join(r)
    L = []
    for n, K in prog['kinds'].items():
        L.append(f'machine {n} {{ buffer {K.get("buffer", "bag")};' + ''.join(f' durable {d};' for d in sorted(K.get('durable', ()))))
        for sn, S in K['states'].items():
            L.append(f'  {"start " if sn == K["start"] else ""}state {sn} {{')
            for key in ('entry', 'exit'):
                if S.get(key): L.append(f'    {key} {{ {st(S[key])} }}')
            for e, b in S.get('on', {}).items(): L.append(f'    on {e} {{ {st(b)} }}')
            for key in ('defer', 'ignore'):
                if S.get(key): L.append(f'    {key} {", ".join(sorted(S[key]))};')
            if 'idle' in S: L.append(f'    on idle {{ {st(S["idle"])} }}')
            for (a, g, fr, b) in S.get('actions', ()): L.append(f'    {"fair " if fr == "fair" else ""}action {a} when {cnd(g)} {{ {st(b)} }}')
            L.append('  }')
        if 'restart' in K: L.append(f'  on restart {{ {st(K["restart"])} }}')
        L.append('}')
    L.append('setup: ' + ', '.join(f'{i}: {k}{f or ""}' for i, k, f in prog['setup']) +
             f'; specs observe {sorted(prog.get("observes", ()))}' + (f'; faults {prog["faults"]}' if prog.get('faults') else ''))
    return '\n'.join(L)

# ------------------------------------------------------------------ random programs (always finite:
# goto only goes to a later state, a handler for e_i only sends e_j with j > i, actions fire at most once)
def gen(r, feats):
    evs = ['e1', 'e2', 'e3', 'e4']; names = ['A', 'B', 'D'][:r.choice([2, 3, 3])]
    kinds = {}
    def body(me, lo, si, ns, depth=0, inrecv=False):
        b = []
        for _ in range(r.choice([0, 1, 1, 2, 2, 3])):
            c = r.random()
            if c < .55 and lo < len(evs):
                t = r.choice([x for x in names if x != me] * 3 + [me])
                b.append(('send', '@' + t, r.choice(evs[lo:]), None))
            elif c < .60 and 'new' in feats and lo < len(evs) and me != 'N' and depth == 0:
                b += [('new', 'c', 'N', None), ('send', 'c', r.choice(evs[lo:]), None)]
            elif c < .67: b.append(('announce', 'n' + me, None))
            elif c < .75: b.append(('set', 'v', r.randrange(3)))
            elif c < .80 and 'recv' in feats and depth == 0 and lo < len(evs):
                cs = r.sample(evs[lo:], 1 if lo == len(evs) - 1 else r.choice([1, 2]))
                hi = max(evs.index(e) for e in cs) + 1
                cases = [(e, body(me, evs.index(e) + 1, si, ns, 1)) for e in cs]
                if 'idle' in feats and r.random() < .3: cases.append(('idle', body(me, lo + 1, si, ns, 1)))
                b.append(('recv', tuple(cases))); break
            elif c < .84 and 'choose' in feats: b.append(('choose', 'v', (0, 1)))
            elif c < .87 and 'if' in feats: b.append(('if', ('==', 'v', 1), (('announce', 'n' + me, None),), ()))
        c = r.random()
        if 'assume' in feats and r.random() < .3: b.append(r.choice([('assert', False, 'bug'), ('assume', False)]))
        elif si + 1 < ns and c < .45: b.append(('goto', f's{r.randrange(si + 1, ns)}'))
        elif c < .50 and 'raise' in feats and lo < len(evs): b.append(('raise', r.choice(evs[lo:]), None))
        elif c < .55 and 'halt' in feats: b.append(('halt',))
        elif c < .60 and 'assert' in feats: b.append(('assert', ('!=', 'v', 1), 'v'))
        elif c < .75 and 'assume' in feats: b.append(('assume', ('!=', 'v', r.randrange(2))))
        return tuple(b)
    for n in names:
        ns = r.choice([1, 2, 2, 3]); states = {}
        for i in range(ns):
            st = {}
            if r.random() < (.6 if i == 0 else .5): st['entry'] = body(n, r.choice([0, 0, 1]), i, ns)
            if not st.get('entry'): st.pop('entry', None)
            st['on'] = {}; st['ignore'] = set(); st['defer'] = set()
            for j, e in enumerate(evs):
                c = r.random()
                if c < .55: st['on'][e] = body(n, j + 1, i, ns)
                elif c < .75 and 'defer' in feats: st['defer'].add(e)
                else: st['ignore'].add(e)
            if 'exit' in feats and r.random() < .2: st['exit'] = (('announce', 'x' + n, None),)
            if 'idle' in feats and i + 1 < ns and r.random() < .5:
                b = tuple(x for x in body(n, 1, i, ns) if x[0] in ('send', 'announce', 'set'))
                st['idle'] = b + (('goto', f's{i+1}'),)
            if 'action' in feats and r.random() < .4:
                b = tuple(x for x in body(n, 1, i, ns) if x[0] in ('send', 'announce'))
                st['actions'] = [('t', ('<', 'k', 1), r.choice(['plain', 'fair']), (('set', 'k', 1),) + b)]
            if 'actions' in feats and r.random() < .7:   # any body, and two that turn each other on or off
                first, second = r.choice([(1, 2), (1, 1), (2, 2)])
                st['actions'] = [('a', ('<', 'k', first), r.choice(['plain', 'fair']), (('set', 'k', ('+', 'k', 1)),) + body(n, 1, i, ns)),
                                 ('b', ('==', 'k', second), r.choice(['plain', 'fair']), (('set', 'k', ('+', 'k', 1)),) + body(n, 2, i, ns))][:r.choice([1, 2])]
            states[f's{i}'] = st
        kinds[n] = dict(buffer=r.choice(feats['buffers']), start='s0', states=states, fields={'v': 0, 'k': 0})
    if 'new' in feats:
        st = dict(on={e: body('N', j + 1, 0, 1, 1) for j, e in enumerate(evs)})
        if r.random() < .5: st['entry'] = body('N', 2, 0, 1, 1)
        if not st.get('entry'): st.pop('entry', None)
        kinds['N'] = dict(buffer=r.choice(feats['buffers']), start='s0', states={'s0': st}, fields={'v': 0, 'k': 0})
    if 'assert' not in feats:       # raising a deferred event is an error; keep error-free programs error-free
        for K in kinds.values():
            rs = {x.split("'")[1] for x in repr(K).split("('raise', ")[1:]}
            for st in K['states'].values():
                st.setdefault('ignore', set()).update(rs & st.get('defer', set())); st.get('defer', set()).difference_update(rs)
    obs = {'nN'} | {'n' + n for n in names} | {'x' + n for n in names} | set(r.sample(evs, r.choice([0, 1, 2, 4])))
    pr = dict(kinds=kinds, setup=[(n, n, {}) for n in names], observes=obs)
    if 'crash' in feats:
        n = r.choice(names); K = kinds[n]; pr['faults'] = {'crash ' + n: 1}
        if r.random() < .7: K['durable'] = {'v'}
        if r.random() < .6: K['restart'] = tuple(x for x in body(n, 2, 0, 1) if x[0] in ('send', 'announce', 'set'))
        if 'net' in feats: pr['faults'].update({'lose ' + r.choice(evs): 1, 'dup ' + r.choice(evs): 1})
    return pr

def gen_order(r, feats):
    "one or two senders, one receiver whose state depends on the order of messages; crashes, loss, duplicates"
    evs = ['e1', 'e2', 'e3']
    def snds(n): return tuple(('send', '@B', r.choice(evs), None) for _ in range(n))
    kinds = {}
    for a in ['A', 'C'][:r.choice([1, 1, 2])]:
        b = list(snds(r.choice([1, 2, 2, 3])))
        for x in (('set', 'v', 1), ('set', 'v', 2), ('halt',) if r.random() < .3 else ('announce', 'n', None), ('goto', 's1')):
            if r.random() < .3: b.insert(r.randrange(len(b) + 1) if x[0] in ('set', 'announce') else len(b), x)
        if b[-1][0] != 'goto' and ('goto', 's1') in b: b.remove(('goto', 's1'))
        kinds[a] = dict(buffer='bag', start='s0', fields={'v': 0}, durable={'v'} if r.random() < .6 else set(),
                        states={'s0': dict(entry=tuple(b), ignore=set(evs)), 's1': dict(entry=snds(1), ignore=set(evs))})
        if r.random() < .6: kinds[a]['restart'] = snds(1)
    st = {}
    for i in range(4):
        st[f's{i}'] = dict(on={}, ignore=set(), defer=set())
        for e in evs:
            c = r.random()
            if c < .7 and i < 3: st[f's{i}']['on'][e] = (('goto', f's{r.randrange(i + 1, 4)}'),)
            elif c < .85: st[f's{i}']['defer'].add(e)
            else: st[f's{i}']['ignore'].add(e)
    kinds['B'] = dict(buffer=r.choice(feats['buffers']), start='s0', fields={}, states=st)
    fl = {f'{w} {e}': 1 for w in ('dup', 'lose') for e in evs if r.random() < .35}
    if r.random() < .5: fl['crash ' + r.choice(sorted(kinds))] = 1
    return dict(kinds=kinds, setup=[(n, n, {}) for n in kinds], faults=fl, observes={'n'} | set(r.sample(evs, r.choice([0, 0, 1]))))

def gen_main(r, feats):
    "a main machine that creates the others in its entry code and passes references on; see SEMANTICS 2.1a"
    p = gen(r, feats); evs = ['e1', 'e2', 'e3', 'e4']; old = [n for n in p['kinds'] if n != 'N']
    def link(b):        # a created machine knows only the machines it was told about
        q = []
        for x in b:
            if x[0] == 'send' and x[1][0] == '@':
                t = r.choice(['p', 'p', '_x', 'this'])
                x = ('send', t, x[2], r.choice([None, ('f', 'p'), ('f', '_x')]))
                if t != 'this': x = ('if', ('!=', t, None), (x,), ())
            elif x[0] == 'if': x = (x[0], x[1], link(x[2]), link(x[3]))
            elif x[0] == 'recv': x = ('recv', tuple((e, link(bb)) for e, bb in x[1]))
            q.append(x)
        return tuple(q)
    learn = (('if', ('!=', '_x', None), (('set', 'p', ('f', '_x')),), ()),)
    for K in p['kinds'].values():
        K['fields'] = dict(K['fields'], p=None)
        for q, st in K['states'].items():
            for k in ('entry', 'exit', 'idle'):
                if k in st: st[k] = link(st[k])
            if q == K['start'] and r.random() < .8: st['entry'] = learn + st.get('entry', ())
            st['on'] = {e: (learn if r.random() < .5 else ()) + link(b) for e, b in st.get('on', {}).items()}
            if 'actions' in st: st['actions'] = [(a, g, fr, link(b)) for a, g, fr, b in st['actions']]
    refs = []; b = []
    def arg(): return ('f', r.choice(refs)) if refs and r.random() < .7 else None
    def extra(c):
        if c < .15: return ('set', 'v', r.randrange(3))
        if c < .35 and 'choose' in feats: return ('choose', 'v', (0, 1))
        if c < .42 and 'assert' in feats: return ('assert', ('!=', 'v', 1), 'm')
        if c < .52 and 'assume' in feats: return ('assume', ('!=', 'v', r.randrange(2)))
        if c < .60: return ('announce', 'nM', None)
        if c < .85 and refs: return ('send', r.choice(refs), r.choice(evs), arg())
    for i in range(r.choice([1, 2, 2, 3])):
        if r.random() < .6: b.append(extra(r.random() * (.6 if r.random() < .8 else 1)))
        new = ('new', f'r{i}', r.choice(old), arg())
        if r.random() < .15 and refs: b.append(('if', ('==', 'v', 1), (new,), (('set', f'r{i}', ('f', refs[0])),)))
        else: b.append(new)
        refs.append(f'r{i}')
    for _ in range(r.choice([0, 1, 1, 2, 3])): b.append(extra(r.random()))
    c = r.random(); s1 = {}
    if c < .3: b.append(('goto', 's1')); s1['entry'] = tuple(x for x in (extra(r.random()) for _ in range(2)) if x) or (('set', 'v', 2),)
    elif c < .4 and 'halt' in feats: b.append(('halt',))
    elif c < .5 and 'recv' in feats: b.append(('recv', ((r.choice(evs), (('set', 'v', 2),)),)))
    elif c < .6 and 'raise' in feats: b.append(('raise', 'e1', None))
    on = {'e1': tuple(x for x in [extra(r.random())] if x and x[0] != 'send')}
    ig = {e for e in evs if e not in on}
    st = {'s0': dict(entry=tuple(x for x in b if x), on=on, ignore=ig, **({'exit': (('announce', 'xM', None),)} if r.random() < .3 else {})),
          's1': dict(s1, ignore=set(evs))}
    p['kinds']['M'] = dict(buffer=r.choice(feats['buffers']), start='s0', states=st, fields=dict(v=0, k=0, r0=None, r1=None, r2=None))
    p['setup'] = [('M', 'M', {})]; p['main'] = 'M'; p['observes'] |= {'nM', 'xM'}
    return p

def shrink(prog, bad):
    "delete statements, handlers and machines while the counterexample survives"
    import copy
    def variants(p):
        for n in list(p['kinds']):
            q = copy.deepcopy(p); del q['kinds'][n]; q['setup'] = [x for x in q['setup'] if x[1] != n]; yield q
            for sn, S in p['kinds'][n]['states'].items():
                if sn != p['kinds'][n]['start']:
                    q = copy.deepcopy(p); del q['kinds'][n]['states'][sn]; yield q
                for key in ('entry', 'exit', 'idle', 'actions'):
                    if key in S: q = copy.deepcopy(p); del q['kinds'][n]['states'][sn][key]; yield q
                for e in list(S.get('on', {})):
                    q = copy.deepcopy(p); del q['kinds'][n]['states'][sn]['on'][e]; q['kinds'][n]['states'][sn].setdefault('ignore', set()).add(e); yield q
                for e in list(S.get('defer', ())):
                    q = copy.deepcopy(p); q['kinds'][n]['states'][sn]['defer'].discard(e); q['kinds'][n]['states'][sn].setdefault('ignore', set()).add(e); yield q
                def cuts(b):
                    for i in range(len(b)):
                        yield b[:i] + b[i+1:]
                        if b[i][0] == 'recv':
                            for j, (e, bb) in enumerate(b[i][1]):
                                if len(b[i][1]) > 1: yield b[:i] + (('recv', b[i][1][:j] + b[i][1][j+1:]),) + b[i+1:]
                                for bc in cuts(bb): yield b[:i] + (('recv', b[i][1][:j] + ((e, bc),) + b[i][1][j+1:]),) + b[i+1:]
                        if b[i][0] == 'if': yield b[:i] + tuple(b[i][2]) + b[i+1:]
                for key in ('entry', 'exit', 'idle'):
                    for b in cuts(S.get(key, ())): q = copy.deepcopy(p); q['kinds'][n]['states'][sn][key] = b; yield q
                for e in S.get('on', {}):
                    for b in cuts(S['on'][e]): q = copy.deepcopy(p); q['kinds'][n]['states'][sn]['on'][e] = b; yield q
                for ai, (a, g, fr, ab) in enumerate(S.get('actions', ())):
                    for b in cuts(ab): q = copy.deepcopy(p); q['kinds'][n]['states'][sn]['actions'][ai] = (a, g, fr, b); yield q
        for e in list(p['observes']):
            q = copy.deepcopy(p); q['observes'].discard(e); yield q
    again = True
    while again:
        again = False
        for q in variants(prog):
            try:
                if bad(q): prog = q; again = True; break
            except Exception: pass
    return prog

# ------------------------------------------------------------------ claims
ALL = ('obs', 'quiet', 'final', 'dead', 'errs')
BASE = {'new', 'raise', 'defer', 'recv', 'halt', 'choose', 'if', 'exit', 'action'}
def O(*b): return dict(buffers=b, order=1)
def F(*b, idle=False, asserts=False, crash=False, net=False, assume=False):
    d = {k: 1 for k in BASE}; d['buffers'] = b
    if asserts: d['assert'] = 1
    if crash or net: d['crash'] = 1
    if net: d['net'] = 1
    if assume: d['assume'] = 1
    if idle: d['idle'] = 1
    return d
REF  = Sem(pause='every')                            # draft S5 + a pause before every visible operation
REFI = Sem(pause='every', split='idle')              # reference with the wider split of the fix
FIX  = Sem(pause='f20', split='idle', idle1=True)    # the corrected pause rule (v2)
# name: (features, [(label, sem, buffer override)...] , pairs (a, b) meaning a must be contained in b, what, track)
CLAIMS = {
 # sanity: each of these drops one clause of a rule and must fail, or the fuzzer proves nothing
 'X-nosplit':     (F('bag', 'queue'), {'every': (REF, None), 'nosplit': (REF._replace(split='none'), None)}, [('every', 'nosplit')], ALL, ('obs', 'sent')),
 'X-f20noqueue':  (F('queue'), {'every': (REF, None), 'f20': (Sem(pause='f20obs', split='none'), None)}, [('every', 'f20')], ALL, ('obs', 'sent')),
 # programs with failing asserts: same verdict (some bug / no bug), though not always the same bug
 'F20-verdict':   (F('bag', 'perSender', 'queue', asserts=True), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20'), ('f20', 'every')], ('verdict',), ('obs',)),
 'F20-which':     (F('bag', 'perSender', 'queue', asserts=True), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20')], ('errs',), ('obs',)),
 'R1-verdict':    (F('bag', asserts=True), {'fine': (REF, None), 'atomic': (Sem(pause='atomic'), None)}, [('fine', 'atomic'), ('atomic', 'fine')], ('verdict',), ('sent',)),
 'B4':            (F('bag'), {'q': (REF, 'queue'), 'p': (REF, 'perSender'), 'b': (REF, 'bag')}, [('q', 'p'), ('p', 'b')], ALL, ('obs', 'sent')),
 'B4-f20':        (F('bag'), {k[0]: (Sem(pause='f20'), k) for k in ('queue', 'perSender', 'bag')}, [('q', 'p'), ('p', 'b')], ALL, ('obs', 'sent')),
 'B4-idle':       (F('bag', idle=True), {'q': (REF, 'queue'), 'p': (REF, 'perSender'), 'b': (REF, 'bag')}, [('q', 'p'), ('p', 'b')], ALL, ('obs', 'sent')),
 'B4-idle-fixed': (F('bag', idle=True), {'q': (REFI, 'queue'), 'p': (REFI, 'perSender'), 'b': (REFI, 'bag')}, [('q', 'p'), ('p', 'b')], ALL, ('obs', 'sent')),
 'R1-bag':        (F('bag'), {'fine': (REF, None), 'atomic': (Sem(pause='atomic'), None)}, [('fine', 'atomic'), ('atomic', 'fine')], ('quiet', 'final'), ('sent',)),
 'R1-perSender':  (F('bag', 'perSender'), {'fine': (REF, None), 'atomic': (Sem(pause='atomic'), None)}, [('fine', 'atomic'), ('atomic', 'fine')], ('quiet', 'final'), ('sent',)),
 'R1-queue':      (F('queue'), {'fine': (REF, None), 'atomic': (Sem(pause='atomic'), None)}, [('fine', 'atomic')], ('quiet', 'final'), ('sent',)),
 'R1-idle':       (F('bag', idle=True), {'fine': (REF, None), 'atomic': (Sem(pause='atomic'), None)}, [('fine', 'atomic')], ('quiet', 'final'), ('sent',)),
 'S3':            (F('bag', 'perSender', 'queue'), {'every': (REF, None), 'skip': (Sem(pause='skipfirst'), None)}, [('every', 'skip'), ('skip', 'every')], ALL, ('obs', 'sent')),
 'S3-idle':       (F('bag', 'perSender', 'queue', idle=True), {'every': (REF, None), 'skip': (Sem(pause='skipfirst'), None)}, [('every', 'skip')], ALL, ('obs', 'sent')),
 'F20':           (F('bag', 'perSender', 'queue'), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20'), ('f20', 'every')], ALL, ('obs', 'sent')),
 'F20-idle':      (F('bag', 'perSender', 'queue', idle=True), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20')], ALL, ('obs', 'sent')),
 'F20-both':      (F('bag', 'perSender', 'queue'), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20'), ('f20', 'every')], ('both',), ('obs', 'sent')),
 'F20-before':    (F('bag', 'perSender', 'queue'), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20')], ('both',), ('hist',)),
 'V2-idle':       (F('bag', 'perSender', 'queue', idle=True), {'every': (REFI, None), 'fix': (FIX, None)}, [('every', 'fix'), ('fix', 'every')], ALL + ('both',), ('obs', 'sent')),
 'V2-before':     (F('bag', 'perSender', 'queue', idle=True), {'every': (REFI, None), 'fix': (FIX._replace(before=True, newpause=True), None)}, [('every', 'fix'), ('fix', 'every')], ('both',), ('hist',)),
 'ENTRY':         (F('bag', 'perSender', 'queue'), {'own': (REF._replace(entry=True), None), 'same': (REF._replace(entry=False), None)}, [('own', 'same'), ('same', 'own')], ('obs', 'final', 'dead', 'errs'), ('obs', 'sent')),
 'ENTRY-idle':    (F('bag', 'perSender', 'queue', idle=True), {'own': (REFI._replace(entry=True), None), 'same': (REFI._replace(entry=False), None)}, [('own', 'same'), ('same', 'own')], ('obs', 'final', 'dead', 'errs'), ('obs', 'sent')),
 # crash points
 'CRASH-pauses':  (F('bag', crash=True), {'any': (REF, None), 'f20': (Sem(pause='f20', crash='pauses'), None)}, [('any', 'f20')], ('quiet', 'final'), ('sent',)),
 'CRASH-every':   (F('bag', crash=True), {'any': (REF, None), 'every': (REF._replace(crash='pauses'), None)}, [('any', 'every')], ('quiet', 'final'), ('sent',)),
 'CRASH-cut':     (F('bag', 'perSender', crash=True), {'fine': (REF, None), 'cut': (Sem(pause='atomic', crash='cut'), None)}, [('fine', 'cut'), ('cut', 'fine')], ('quiet', 'final'), ('sent',)),
 'CRASH-points':  (F('bag', 'perSender', 'queue', idle=True, crash=True), {'any': (REFI, None), 'points': (FIX._replace(crash='points'), None)}, [('any', 'points'), ('points', 'any')], ('obs', 'both', 'final', 'dead'), ('obs', 'sent')),
 # a false assume discards the run
 'ASSUME':        (F('bag', asserts=True, assume=True), {'every': (REF, None), 'f20': (Sem(pause='f20'), None)}, [('every', 'f20')], ('verdict',), ('obs',)),
 'V2-assume':     (F('bag', 'perSender', 'queue', idle=True, asserts=True, assume=True), {'every': (REFI._replace(assumepause=True), None), 'fix': (FIX._replace(assumepause=True), None)}, [('every', 'fix'), ('fix', 'every')], ('verdict',), ('obs',)),
 'V2-crash':      (F('bag', 'perSender', 'queue', idle=True, crash=True), {'every': (REFI, None), 'fix': (FIX, None)}, [('every', 'fix'), ('fix', 'every')], ('obs', 'both', 'final', 'dead'), ('obs', 'sent')),
 # Theorem 1 of FORMAL_SEMANTICS.md with every fault; the next one must fail
 'T1-faults':     (F('bag', 'perSender', 'queue', idle=True, crash=True, net=True), {'every': (REFI, None), 'fix': (FIX._replace(crash='points'), None)}, [('every', 'fix'), ('fix', 'every')], ('obs', 'both', 'final', 'dead'), ('obs', 'sent')),
 'T1-order':      (O('bag', 'perSender', 'queue'), {'every': (REFI, None), 'fix': (FIX._replace(crash='points'), None)}, [('every', 'fix'), ('fix', 'every')], ('quiet', 'both', 'final', 'dead', 'obs'), ('obs', 'sent')),
 'X-dupend':      (O('perSender'), {'every': (REFI._replace(dup='end'), None), 'fix': (FIX._replace(crash='points', dup='end'), None)}, [('every', 'fix')], ('quiet', 'both', 'final', 'dead', 'obs'), ('obs', 'sent')),
 'T1-assume':     (F('bag', 'perSender', 'queue', idle=True, asserts=True, assume=True, crash=True), {'every': (REFI._replace(assumepause=True), None), 'fix': (FIX._replace(assumepause=True, crash='points'), None)}, [('every', 'fix'), ('fix', 'every')], ('verdict',), ('obs',)),
 # the setup (2.1a): nothing is lost if no other machine runs before the main machine has created the system
 'SETUP':         (dict(F('bag', 'perSender', 'queue'), main=1), {'every': (REF, None), 'setup': (REF._replace(setup=True), None)}, [('every', 'setup'), ('setup', 'every')], ALL + ('both',), ('obs', 'sent')),
 'SETUP-idle':    (dict(F('bag', 'perSender', 'queue', idle=True), main=1), {'every': (REFI, None), 'setup': (REFI._replace(setup=True), None)}, [('every', 'setup'), ('setup', 'every')], ALL + ('both',), ('obs', 'sent')),
 'SETUP-fix':     (dict(F('bag', 'perSender', 'queue', idle=True), main=1), {'every': (REFI, None), 'fix': (FIX._replace(setup=True), None)}, [('every', 'fix'), ('fix', 'every')], ALL + ('both',), ('obs', 'sent')),
 'SETUP-verdict': (dict(F('bag', 'perSender', 'queue', idle=True, asserts=True), main=1), {'every': (REFI, None), 'fix': (FIX._replace(setup=True), None)}, [('every', 'fix'), ('fix', 'every')], ('verdict',), ('obs',)),
 'X-setup-assume': (dict(F('bag', 'perSender', 'queue', idle=True, asserts=True, assume=True), main=1), {'every': (REFI._replace(assumepause=True), None), 'setup': (REFI._replace(assumepause=True, setup='hold'), None)}, [('every', 'setup'), ('setup', 'every')], ('verdict',), ('obs',)),
 'SETUP-assume': (dict(F('bag', 'perSender', 'queue', idle=True, asserts=True, assume=True), main=1), {'every': (REFI._replace(assumepause=True), None), 'fix': (FIX._replace(assumepause=True, setup=True), None)}, [('every', 'fix'), ('fix', 'every')], ('verdict',), ('obs',)),
 'SETUP-actions': (dict(F('bag', 'perSender', 'queue', idle=True), main=1, actions=1), {'every': (REFI, None), 'fix': (FIX._replace(setup=True), None)}, [('every', 'fix'), ('fix', 'every')], ALL + ('both',), ('obs', 'sent')),
 'X-setup':       (dict(F('bag', 'perSender', 'queue'), main=1), {'every': (REF, None), 'late': (REF._replace(setup='late'), None)}, [('every', 'late')], ALL, ('obs', 'sent')),
 'B4-faults':     (F('bag', net=True), {'q': (REF, 'queue'), 'p': (REF, 'perSender'), 'b': (REF, 'bag')}, [('q', 'p'), ('p', 'b')], ALL, ('obs', 'sent')),
 'B4-crashdrop':  (F('bag', crash=True), {'q': (REF._replace(splitcrash='drop'), 'queue'), 'b': (REF, 'bag')}, [('q', 'b')], ('final',), ('obs',)),
}

def check(name, prog, limit=20000):
    feats, sides, pairs, what, track = CLAIMS[name]
    R = {}
    for k, (sem, buf) in sides.items():
        I = Interp(prog, sem, buf, track, limit); R[k] = I.explore(); R[k].I = I
        if not R[k].complete or 'send to nobody' in R[k].errs: return None
    return [(a, b, w, d, R[a]) for a, b in pairs for w, d in missing(R[a], R[b], what).items()]

def fuzz(name, n, seed=1, do_shrink=True, only=None):
    feats = CLAIMS[name][0]; used = skipped = 0
    for i in range(n):
        p = (gen_order if 'order' in feats else gen_main if 'main' in feats else gen)(random.Random(f'{seed}/{i}'), feats)
        r = check(name, p, 6000)
        if r is None: skipped += 1; continue
        used += 1
        r = [x for x in r if only is None or x[2] in only]
        if r:
            kind = (r[0][0], r[0][1], r[0][2])
            print(f'== {name}: FAILS on random program {i} ({used} used): seen with "{kind[0]}" but not with "{kind[1]}": {kind[2]}')
            if do_shrink:
                bad = lambda q: any((x[0], x[1], x[2]) == kind for x in (check(name, q, 6000) or []))
                p = shrink(p, bad); r = [x for x in check(name, p) if (x[0], x[1], x[2]) == kind]
            report(p, r[0]); return p
    print(f'== {name}: holds on {used} random programs ({skipped} skipped as too large)')

def report(p, x):
    a, b, w, d, R = x
    k = min(d, key=lambda k: len(R.I.path(getattr(R, w)[k])))
    print(show(p)); print(f'  only with "{a}" ({w}): {k}\n  run: ' + '; '.join(R.I.path(getattr(R, w)[k])))

# ------------------------------------------------------------------ hand-written cases
def K(states, start='s', **kw): return dict(dict(states=states, start=start), **kw)
def prog(kinds, obs=(), setup=None, **kw):
    return dict(kinds=kinds, setup=setup or [(k, k, {}) for k in kinds], observes=set(obs), **kw)
def snd(t, e, x=None): return ('send', '@' + t, e, x)
SINK = K({'s': dict(ignore={'x', 'y', 'z', 'e', 'e1', 'e2', 'e3', 'pong', 'ping', 'req', 'rep'})})

def run(p, sem, track=('obs',), buf=None):
    I = Interp(p, sem, buf, track); R = I.explore(); R.I = I; assert R.complete; return R
def quiet(p, sem):
    "configurations in which no machine is in the middle of a segment"
    I = Interp(p, sem, None, ()); I.explore()
    return [c for c in I.parent if all(m.status != 'run' for _, m in c.ms)]
F20 = Sem(pause='f20'); ATOM = Sem(pause='atomic')

def fair_cycle(p, sem, label, machine, goal):
    """Is there an infinite run that never takes step `label` and never makes goal(obs-free config) true,
    and that weak fairness for `label` allows?  Returns (naive, corrected):
      naive      fairness looks at every configuration;  corrected: only at those where `machine` is ready."""
    I = Interp(p, sem, None, ()); I.explore(); G = {}
    for c in I.parent:
        ss = I.succ(c); G[c] = ([d for l, _, d in ss if l != label], any(l == label for l, _, _ in ss))
    ok = {c for c in G if not goal(c)}
    def reach(a):
        seen = set(); st = [d for d in G[a][0] if d in ok]
        while st:
            x = st.pop()
            if x not in seen: seen.add(x); st += [d for d in G[x][0] if d in ok]
        return seen
    R = {c: reach(c) for c in ok}; naive = fixed = False
    for c in ok:
        if c not in R[c]: continue
        scc = [d for d in R[c] if c in R[d]]
        naive |= not all(G[d][1] for d in scc)
        rd = [d for d in scc if dict(d.ms)[machine].status == 'ready']
        fixed |= not rd or not all(G[d][1] for d in rd)
    return naive, fixed

def cases():
    n = [0]
    def ok(name, cond, note=''):
        n[0] += not cond; print(('  ok   ' if cond else '  WRONG ') + name + (': ' + note if note else ''))
    has = lambda R, ev: any(tuple(e for e, _ in o)[:len(ev)] == ev for o in R.obs)

    print('F20 example (e1, e3, e2)')
    p = prog({'A': K({'s': dict(entry=(snd('C', 'e1'), snd('C', 'e2')))}), 'B': K({'s': dict(entry=(snd('C', 'e3'),))}), 'C': SINK}, ('e1', 'e2', 'e3'))
    ok('found by the F20 rule', has(run(p, F20), ('e1', 'e3', 'e2')))
    ok('not found by atomic handlers', not has(run(p, ATOM), ('e1', 'e3', 'e2')))

    print('1. on idle starts, then a message arrives, then the idle handler announces')
    p = prog({'A': K({'s': dict(entry=(snd('C', 'e'),))}), 'C': K({'s': dict(idle=(('announce', 'idle1', None), ('goto', 't')), on={'e': (('announce', 'got', None),)}), 't': dict(on={'e': (('announce', 'late', None),)})})}, ('e', 'idle1', 'got', 'late'))
    want = ('e', 'idle1')
    ok('possible when every operation pauses (P 3)', has(run(p, REF), want))
    ok('MISSED by skip-first-pause (draft S3)', not has(run(p, Sem()), want))
    ok('MISSED by the plan F20 rule', not has(run(p, F20), want))
    ok('found by the v2 rule', has(run(p, FIX), want))

    print('2. a queue lets the target go idle after the specs saw the message; a bag does not (B4)')
    p = prog({'A': K({'s': dict(entry=(snd('C', 'e'),))}), 'C': K({'s': dict(idle=(('announce', 'i1', None), ('goto', 't')), ignore={'e'}), 't': dict(idle=(('announce', 'i2', None), ('goto', 'u')), ignore={'e'}), 'u': dict(on={'e': (('announce', 'late', None),)})})}, ('e', 'i1', 'i2', 'late'))
    want = ('e', 'i1', 'i2', 'late')
    ok('queue: possible', has(run(p, REF, buf='queue'), want)); ok('bag: IMPOSSIBLE under the draft', not has(run(p, REF, buf='bag'), want))
    ok('bag: possible with the wider split (v2)', has(run(p, REFI, buf='bag'), want))

    print('3. atomic handlers are not enough for machine state once there is `on idle` (R1)')
    p = prog({'A': K({'s': dict(entry=(snd('D', 'x'), snd('C', 'y')))}), 'D': K({'s': dict(on={'x': (snd('C', 'z'),)})}),
              'C': K({'s': dict(on={'z': (('goto', 't'),)}, defer={'y'}), 't': dict(idle=(('goto', 'u'),), on={'y': (('goto', 'v'),)}), 'u': dict(on={'y': ()}), 'v': {}})})
    st = lambda R: {dict(c.ms)['C'].st for c in R.quiet.values()}
    ok('state u reachable step by step', 'u' in st(run(p, REF))); ok('state u NOT reachable with atomic handlers', 'u' not in st(run(p, ATOM)))

    print('4. a crash cuts a broadcast short, default (bag) buffer, no spec watching')
    p = prog({'A': K({'s': dict(entry=(snd('B', 'x'), snd('C', 'x')))}), 'B': SINK, 'C': SINK}, faults={'crash A': 1})
    cut = lambda R: any(len(s) == 1 for _, s in R.quiet)
    ok('possible (F1: at any point)', cut(run(p, REF, ('sent',))))
    ok('MISSED if a crash happens only where the plan pauses (4.10 + F20)', not cut(run(p, F20._replace(crash='pauses'), ('sent',))))

    print('5. a durable write, then a crash before the reply')
    p = prog({'P': K({'s': dict(entry=(snd('A', 'x'),), ignore={'y'})}), 'A': K({'s': dict(on={'x': (('set', 'promised', 1), ('set', 'who', 7), snd('P', 'y'))})}, durable={'promised', 'who'}, fields={'promised': 0, 'who': 0})}, faults={'crash A': 1})
    def dur(R): return {(dict(a.fields)['promised'], dict(a.fields)['who'], len(sent)) for (v, sent), c in R.quiet.items() for a in [dict(c.ms)['A']] if a.status == 'crashed'}
    ok('written, no reply sent: possible', (1, 7, 1) in dur(run(p, REF, ('sent',))))
    ok('half written (torn): possible', (1, 0, 1) in dur(run(p, REF, ('sent',))))
    ok('both MISSED at F20 pause points', not {(1, 7, 1), (1, 0, 1)} & dur(run(p, F20._replace(crash='pauses'), ('sent',))))
    ok('torn write still MISSED with a pause before every send, if that is the only crash point', (1, 0, 1) not in dur(run(p, REF._replace(crash='pauses'), ('sent',))))

    print('6. crash before the constructor ran: the constructor runs again, so durable fields are set')
    p = prog({'R': K({'s': dict(entry=(('set', 'peers', 1),))}, durable={'peers'}, fields={'peers': None}, restart=(('assert', ('==', 'peers', 1), 'peers known'),))}, faults={'crash R': 1})
    ok('no false bug from `on restart`', not run(p, REF).errs)

    print('7. false assume hides an earlier bug')
    p = prog({'A': K({'s': dict(entry=(snd('D', 'x'), snd('E', 'y'), ('assume', False)))}), 'D': K({'s': dict(on={'x': (('assert', False, 'real bug'),)})}), 'E': SINK})
    ok('bug found when every send pauses', bool(run(p, REF).errs)); ok('PASS under the F20 rule', not run(p, F20).errs)
    ok('PASS with atomic handlers', not run(p, ATOM).errs)

    print('8. which bug is reported (matters for `expect violation`)')
    p = prog({'A': K({'s': dict(entry=(snd('D', 'x'), snd('E', 'y'), ('assert', False, 'mine')))}), 'D': K({'s': dict(on={'x': (('assert', False, 'other'),)})}), 'E': SINK})
    ok('every: both bugs', len(run(p, REF).errs) == 2); ok('F20: only the sender\'s own', len(run(p, F20).errs) == 1)

    print('9. `before` and refinement need orders the F20 rule skips')
    p = prog({'A': K({'s': dict(entry=(snd('C', 'e1'), snd('C', 'e2')))}), 'B': K({'s': dict(entry=(snd('C', 'e3'),))}), 'C': SINK})
    o = lambda R: {tuple(h[2] for h in k) for k in R.hist}
    ok('order e1 e3 e2 exists', ('e1', 'e3', 'e2') in o(run(p, REF, ('hist',))))
    ok('MISSED by F20: no spec observes them and C has a bag', ('e1', 'e3', 'e2') not in o(run(p, F20, ('hist',))))
    ok('so a system does not refine ITSELF if only the implementation pauses at visible sends', bool(o(run(p, REF, ('hist',))) - o(run(p, F20, ('hist',)))))
    p = prog({'A': K({'s': dict(entry=(snd('D', 'x'), ('new', 'c', 'C', None)))}), 'D': K({'s': dict(on={'x': (('new', 'c', 'E', None),)})}), 'C': SINK, 'E': SINK}, setup=[('A', 'A', {}), ('D', 'D', {})])
    w = ('x', 'new E', 'new C'); f = F20._replace(before=True)
    ok('creation order x, new E, new C exists', w in o(run(p, REF, ('hist',))))
    ok('MISSED unless `new` pauses too', w not in o(run(p, f, ('hist',))) and w in o(run(p, f._replace(newpause=True), ('hist',))))

    print('10. machine numbers handed out from one counter leak the schedule')
    p = prog({'A': K({'s': dict(entry=(snd('D', 'x'), ('new', 'c', 'C', None), snd('D', 'y', ('f', 'c'))))}), 'D': K({'s': dict(on={'x': (('new', 'mine', 'C', None),), 'y': (('if', ('==', 'mine', None), (), (('assert', ('idlt', '_x', 'mine'), 'order'),)),)})}, fields={'mine': None}), 'C': SINK}, setup=[('A', 'A', {}), ('D', 'D', {})])
    g = lambda s: bool(run(p, s._replace(ids='global')).errs)
    ok('one counter: step by step finds it, F20 and atomic do not', g(REF) and not g(F20) and not g(ATOM))
    ok('names from (creator, count): all agree', len({bool(run(p, s).errs) for s in (REF, F20, ATOM)}) == 1)

    print('11. end of a run')
    p = prog({'S': K({'s': dict(entry=(('recv', (('req', ()),)),))}), 'C': K({'s': dict(actions=[('op', ('<', 'k', 1), 'plain', (('set', 'k', 1), snd('S', 'req')))])}, fields={'k': 0})})
    ok('plain action: a server waiting in receive for it is reported as a deadlock', bool(run(p, REF).dead))
    p['kinds']['C']['states']['s']['actions'] = [('op', ('<', 'k', 1), 'fair', (('set', 'k', 1), snd('S', 'req')))]
    ok('fair action: no deadlock', not run(p, REF).dead)

    print('12. weak fairness of a fair action while its machine keeps handling messages')
    def fp(goto):
        h = (snd('P', 'pong'), ('announce', 'tick', None)) if not goto else (snd('P', 'pong'), ('goto', 's'))
        S = dict(on={'ping': h}, actions=[('timeout', ('<', 'done', 1), 'fair', (('set', 'done', 1),))])
        if goto: S['entry'] = (('set', 'v', 0),)
        return prog({'S': K({'s': S}, fields={'done': 0, 'v': 0}), 'P': K({'s': dict(entry=(snd('S', 'ping'),), on={'pong': (snd('S', 'ping'),)})})}, ('tick',))
    goal = lambda c: dict(dict(c.ms)['S'].fields)['done'] == 1
    ok('atomic handlers: the timeout must happen', fair_cycle(fp(False), ATOM, 'S fires timeout', 'S', goal) == (False, False))
    ok('with a pause in the handler: naive weak fairness allows NEVER', fair_cycle(fp(False), F20, 'S fires timeout', 'S', goal) == (True, False))
    ok('with `goto` to a state whose entry code is its own step (PLean today): NEVER even with atomic handlers', fair_cycle(fp(True), ATOM._replace(entry=True), 'S fires timeout', 'S', goal) == (True, False))
    ok('with the entry code in the same step: the timeout must happen', fair_cycle(fp(True), ATOM, 'S fires timeout', 'S', goal) == (False, False))

    print('13. entry code after `goto` (SEMANTICS 2.5, 2.5b)')
    p = prog({'A': K({'s': dict(entry=(('goto', 't'),)), 't': dict(entry=(('set', 'v', 1),))}, fields={'v': 0})})
    seen = lambda sem: {(m.st, dict(m.fields)['v']) for m in (dict(c[0])['A'] for c in quiet(p, sem))}
    ok('t is never seen before its entry code has run', ('t', 0) not in seen(REF) and ('t', 0) in seen(REF._replace(entry=True)))
    lp = lambda st: Interp(prog({'A': K(st)}), REF).own
    ok('a direct loop is its own step', lp({'s': dict(entry=(('goto', 's'),))}) == {('A', 's')})
    ok('so are both states of a longer loop', lp({'s': dict(entry=(('goto', 't'),)), 't': dict(entry=(('goto', 's'),))}) == {('A', 's'), ('A', 't')})
    ok('and a loop through raise', lp({'s': dict(entry=(('raise', 'x', None),), on={'x': (('goto', 's'),)})}) == {('A', 's')})
    ok('a receive on the way breaks the loop', lp({'s': dict(entry=(('recv', (('x', (('goto', 's'),)),)),))}) == set())
    ok('a goto from a handler is not a loop', lp({'s': dict(entry=(('set', 'v', 1),), on={'x': (('goto', 's'),)})}) == set())
    print('all as described' if not n[0] else f'{n[0]} cases changed'); return n[0]

if __name__ == '__main__':
    a = sys.argv[1:]
    if a and a[0] == 'fuzz':
        n = int(a[2]) if len(a) > 2 else 300
        for nm in (CLAIMS if a[1] == 'all' else a[1].split(',')): fuzz(nm, n, seed=a[3] if len(a) > 3 else 1)
    elif a and a[0] == 'cases': sys.exit(1 if cases() else 0)
    else: print(__doc__)
