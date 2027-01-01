//@ verify: fail
//@ check: fail
// The second value is the one for a condition that is false.
event eMove: int;

machine Main {
    start state S {
        entry {
            send this, eMove, 1;
        }
        on eMove do (by) {
            var step = if (by > 0) by else 0;
            assert step <= 0;
        }
    }
}

test tc {
  system { Main };
  main Main;
}
