//@ verify: pass
//@ check: pass
// The invariants of a range loop also hold where the loop ends early. After such a loop only they
// are known.
event eTick: int;
machine Main {
    start state S {
        entry {
            send this, eTick, 4;
        }
        on eTick do (n: int) {
            var rounds = 0;
            for (i in 0 ..< n)
                invariant rounds == i;
            {
                if (i == 7) { return; }
                for (j in 0 ..< 3)
                    invariant rounds == i;
                {
                    if (i + j == 4) { break; }
                }
                rounds += 1;
            }
            assert rounds <= n || n < 0;
        }
    }
}
test tc {
  system { Main };
  main Main;
}
