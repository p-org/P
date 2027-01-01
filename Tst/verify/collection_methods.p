//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    var log: seq[int];
    var ages: map[int, int];
    var least: int;
    start state S {
        entry {
            // An append is always in range.
            log.append(4);

            var ids: set[int];
            ids.add(1);
            ids.add(2);
            ids.remove(1);
            assert ids.contains(2) && !ids.contains(1);

            var m: map[int, int];
            assert m.get(1, -1) == -1;
            m[1] = 10;
            m.insertNew(2, 20);
            assert m.get(1, 0) == 10 && m.get(3, 5) + 1 == 6;
            assert m.keys().contains(2) && !m.keys().contains(3);
            for (k in m.keys()) { assert k in m; }
            m.remove(1);
            assert m.contains(2) && !m.contains(1);
            least = m.get(9, 3);
            ages = m;
            send this, eTick, 1;
        }
        on eTick do (n: int) {
            ages[n] = ages.get(n, 0) + 1;
            assert ages.contains(n);
            least = 1;
        }
    }
}
invariant positive: forall (m: Main) :: m.least >= 0;
invariant known: forall (m: Main, k: int) :: m.ages.keys().contains(k) ==> m.ages.contains(k);
invariant missing: forall (m: Main, k: int) :: !m.ages.contains(k) ==> m.ages.get(k, 5) == 5;
test tc {
  system { Main };
  main Main;
}
