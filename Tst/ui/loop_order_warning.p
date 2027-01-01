//@ mode: lint
//@ expect: pass

// The order of a set or a map should not matter. What the loop itself declares is new each round.

event ePing;

machine Main {
    var ages: map[int, int];
    var ids: set[int];
    var total: int;

    start state S {
        entry {
            for (k, v in ages) { assert v == ages[k]; }
            for (x in ids) {
                for (i in 0 ..< x) { assert i < x; }
            }
            for (x in ids) {
                var next = x;
                next += 1;
                assert next > x;
            }

            for (k, v in ages) { total += v; } //~ WARN W0101: loop over unordered map
            for (x in ids) { //~ WARN W0101: loop over unordered set
                for (i in 0 ..< x) { total += i; }
            }
            for (i in 0 ..< 3) { total += i; }
        }
        ignore ePing;
    }
}

invariant positive: forall (m: Main) :: m.total >= 0;

test tc {
  system { Main };
  main Main;
}
