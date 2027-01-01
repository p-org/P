//@ verify: pass
//@ check: pass
// Each reserved word of P can name a field, also where the word means something in Lean. So can
// names that Lean gives to its own things, and 'type' next to 'type_'.
type tAll = (type: int, type_: int, end: int, end_: int, with: int, where: int);
type tWords0 = (announce: int, any: int, as: int, assert: int, assume: int, axiom: int, bool: int, break: int, case: int, choose: int, cold: int, compose: int);
type tWords1 = (continue: int, creates: int, data: int, default: int, defer: int, do: int, else: int, ensures: int, entry: int, enum: int, event: int, eventset: int);
type tWords2 = (except: int, exists: int, exit: int, false: int, float: int, forall: int, foreach: int, format: int, fun: int, goto: int, halt: int, hidee: int);
type tWords3 = (hidei: int, hot: int, if: int, ignore: int, implementation: int, in: int, inflight: int, int: int, interface: int, invariant: int, is: int, keys: int);
type tWords4 = (Lemma: int, machine: int, main: int, map: int, module: int, new: int, null: int, observes: int, on: int, pairwise: int, param: int, paramtest: int);
type tWords5 = (print: int, Proof: int, prove: int, pure: int, raise: int, receive: int, receives: int, refines: int, rename: int, requires: int, return: int, safe: int);
type tWords6 = (scenario: int, send: int, sends: int, sent: int, seq: int, set: int, sizeof: int, spec: int, start: int, state: int, string: int, targets: int);
type tWords7 = (test: int, Theorem: int, this: int, to: int, true: int, union: int, using: int, values: int, var: int, while: int, wise: int, abbrev: int);
type tWords8 = (at: int, by: int, calc: int, class: int, const: int, decide: int, def: int, deriving: int, example: int, for: int, from: int, have: int);
type tWords9 = (if_: int, import: int, inductive: int, instance: int, lemma: int, let: int, local: int, macro: int, match: int, mut: int, mutual: int, namespace: int);
type tWords10 = (open: int, partial: int, private: int, rec: int, mk: int, casesOn: int, section: int, show: int, structure: int, switch: int, syntax: int, then: int);
type tWords11 = (theorem: int, try: int, universe: int, variable: int, while_: int, Prop: int, Type: int, Sort: int, self: int, term: int, system: int, decreasing: int);
type tWords12 = (reads: int, modifies: int, pnew: int, this_: int, halted: int, buffer: int, store: int, id: int, fst: int, snd: int, val: int, toString: int);
type tWords13 = (ite: int, dite: int, none: int, some: int);

enum tWord { rec, mk, casesOn, ofNat, where, toNat }

type tNested = (state: (on: bool, event: int), machine: machine);
event eAll: tNested;

machine Main {
    var all: tAll;
    var nested: tNested;
    var word: tWord;
    var words0: tWords0;
    var words1: tWords1;
    var words2: tWords2;
    var words3: tWords3;
    var words4: tWords4;
    var words5: tWords5;
    var words6: tWords6;
    var words7: tWords7;
    var words8: tWords8;
    var words9: tWords9;
    var words10: tWords10;
    var words11: tWords11;
    var words12: tWords12;
    var words13: tWords13;

    start state S {
        entry {
            all = default(tAll);
            assert all.type == 0 && all.type_ == 0;
            all.type = 1;
            all.end = 2;
            all.type_ = 3;
            all.end_ = 4;
            all.with += 5;
            assert all.type == 1 && all.type_ == 3 && all.end == 2 && all.end_ == 4;
            assert all.with == 5 && all.where == 0;
            word = where;
            words0 = default(tWords0);
            words0.announce = words0.any + 1;
            assert words0.announce == 1 && words0.as == 0;
            words1 = default(tWords1);
            words1.continue = words1.creates + 1;
            assert words1.continue == 1 && words1.data == 0;
            words2 = default(tWords2);
            words2.except = words2.exists + 1;
            assert words2.except == 1 && words2.exit == 0;
            assert word == where && word != mk;
            nested = (state = (on = true, event = 7), machine = this);
            nested.state.event += 1;
            send this, eAll, nested;
        }
        on eAll do (n) {
            assert n.state.event == n.state.event;
            nested.machine = n.machine;
        }
    }
}

init forall (m: Main) :: m.all == default(tAll);

invariant typed: forall (m: Main) :: m.all.type == 0 || m.all.type_ == 3;

theorem named {
    invariant ended: forall (m: Main) :: m.all.end == 0 || m.all.end_ == 4;
}

test tc {
  system { Main };
  main Main;
}
