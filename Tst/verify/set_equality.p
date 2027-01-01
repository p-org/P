//@ verify: pass
//@ check: pass
// Sets are equal if they have the same elements, however they were filled.
event e;
machine Main {
    var x: set[int];
    var y: set[int];
    start state S {
        entry {
            x.add(1);
            x.add(2);
            y.add(2);
            y.add(1);
        }
        ignore e;
    }
}
theorem T { invariant same: forall (m: Main) :: m.x == m.y; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
