//@ verify: pass
//@ check: pass
// Only one value of an 'if' is computed: it alone can fail, and it alone makes a choice.
event eMove: int;

machine Main {
    var last: int = 0;

    start state S {
        entry {
            send this, eMove, 3;
        }
        on eMove do (by) {
            var part = if (by == 0) 0 else 10 / by;
            assert by == 0 ==> part == 0;
            last = if (by > 5) 5 else choose(20);
            assert last <= 20 && (by > 5 ==> last == 5);
            last = if (by > 5) if ($) 6 else 7 else if (by > 2) 8 else 9;
            assert last > 5;
        }
    }
}

invariant small: forall (m: Main) :: m.last == 0 || m.last > 5;

test tc {
  system { Main };
  main Main;
}
