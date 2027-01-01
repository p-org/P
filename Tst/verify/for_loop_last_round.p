//@ verify: fail
//@ check: fail
// The end is not a part of the range.
event e;
machine Main {
    start state S {
        entry {
            var last = -1;
            for (i in 0 ..< 3)
                invariant last == i - 1;
            { last = i; }
            assert last == 3;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
