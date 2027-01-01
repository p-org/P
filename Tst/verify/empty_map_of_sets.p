//@ verify: pass
//@ check: pass
// Comparing with an empty map never compares the sets inside.
event e;
machine Main {
    var n: int;
    var x: map[int, set[int]];
    start state S {
        entry {
            n = 1;
        }
        ignore e;
    }
}
theorem T { invariant empty: forall (m: Main) :: m.x == default(map[int, set[int]]); }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
