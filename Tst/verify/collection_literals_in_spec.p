//@ verify: pass
//@ check: pass
event eTick: int;
machine Main {
    start state S {
        entry { send this, eTick, 1; }
        on eTick do (n: int) { }
    }
}
spec Watch observes eTick {
    var seen: map[int, set[int]] = {0: {}};
    var last: seq[int] = [0];
    start state W {
        on eTick do (n: int) {
            var m = {n: {1}, n + 1: {}};
            assert m[n].contains(1) && !m[n + 1].contains(1);
            seen = {n: {n}};
            last = [n];
            assert seen[n].contains(n) && last == [n];
        }
    }
}
test tc {
  system { Main };
  main Main;
  check Watch;
}
