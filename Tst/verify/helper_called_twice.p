//@ verify: pass
//@ check: pass
// Each call of a helper starts with fresh locals.
event e;
machine Main {
    start state S {
        entry {
            var n: int;
            n = 1;
            h(2);
            h(3);
            assert n == 1;
        }
        ignore e;
    }
    fun h(k: int) {
        var d: int;
        d = d + k;
        assert d == k;
    }
}
test tc {
  system { Main };
  main Main;
}
