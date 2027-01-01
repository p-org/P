//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    start state S {
        entry { send this, eTick, 1; }
        on eTick do (n: int) { if (n < 3) { send this, eTick, n + 1; } }
    }
}
spec Count observes eTick {
    var seen: map[int, int];
    var ids: set[int];
    start state W {
        on eTick do (n: int) {
            seen[n] = seen.get(n, 0) + 1;
            ids.add(n);
            assert seen.contains(n) && ids.contains(n) && seen.get(n, 0) == seen[n];
            if (seen.keys().contains(0)) { seen.remove(0); }
            assert !seen.contains(0);
        }
    }
}
test tc {
  system { Main };
  main Main;
  check Count;
}
