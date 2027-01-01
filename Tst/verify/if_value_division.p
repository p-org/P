//@ verify: fail
//@ check: fail
// The value that is chosen can still fail.
event eMove: int;

machine Main {
    start state S {
        entry {
            send this, eMove, 0;
        }
        on eMove do (by) {
            var part = if (by == 0) 10 / by else by;
            assert part == part;
        }
    }
}

test tc {
  system { Main };
  main Main;
}
