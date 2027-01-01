//@ verify: fail
//@ check: fail
// The invariant and the code use the same value of the constant.
const LIMIT = 10 / 3;
event eTick;

machine Main {
    var n: int = 0;

    start state S {
        entry {
            send this, eTick;
        }
        on eTick do {
            n = LIMIT + 1;
            assert n < 4;
        }
    }
}

invariant small: forall (m: Main) :: m.n <= LIMIT + 1;
test tc {
  system { Main };
  main Main;
}
