//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex

// With two evaluations of the index, the value of one entry would go to another one.

machine Main {
    start state S {
        entry {
            var m: map[int, int];
            m[0] = 100;
            m[1] = 200;
            m[2] = 300;
            m[choose(2)] += 1;
            m[choose(keys(m))] *= 1;
            assert m[0] + m[1] + m[2] == 601, format("{0}", m);
            assert m[0] / 100 == 1 && m[1] / 100 == 2 && m[2] / 100 == 3, format("{0}", m);
        }
    }
}

test tcOnce [main=Main]: { Main };
