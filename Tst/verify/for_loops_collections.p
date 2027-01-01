//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    var ids: set[int];
    var ages: map[int, int];
    var sum: int;
    start state S {
        entry {
            ids.add(3);
            ids.add(5);
            ages[1] = 10;
            ages[2] = 20;
            for (x in ids) { assert x in ids; }
            for (k in ages) { assert k in ages; }
            var total = 0;
            for (k, v in ages)
                invariant total >= 0;
            {
                assert k in ages && ages[k] == v;
                if (v > 0) { total += v; }
            }
            assert total >= 0;
            sum = total;
            // The values are those from before the loop.
            var left = ages;
            for (k, v in left) {
                left.remove(k);
                assert ages[k] == v && !(k in left);
            }
        }
        ignore eTick;
    }
}
invariant positive: forall (m: Main) :: m.sum >= 0;
test tc {
  system { Main };
  main Main;
}
