//@ verify: unsupported
//@ check: fail
// 'values' has another order in Lean.
event e;
machine Main {
    start state S {
        entry {
            var m: map[int, int];
            var v: seq[int];
            m[1] = 10;
            m[2] = 20;
            v = values(m);
            assert v[0] == 20;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
