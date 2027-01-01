//@ verify: fail
//@ check: fail
// A 'break' ends the loop before the end of the range.
event e;
machine Main {
    start state S {
        entry {
            var rounds = 0;
            for (i in 0 ..< 3)
                invariant rounds == i;
            {
                if (i == 1) { break; }
                rounds += 1;
            }
            assert rounds == 3;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
