//@ verify: pass
//@ check: pass
// Each call of a helper starts with fresh locals, also in a loop.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            s.add(4);
            s.add(5);
            for (i in s) { h(); }
        }
        ignore e;
    }
    fun h() {
        var d: int;
        d = d + 1;
        assert d == 1;
    }
}
test tc {
  system { Main };
  main Main;
}
