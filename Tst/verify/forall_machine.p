//@ verify: pass
//@ check: skip
// 'machine' ranges over the machines that exist.
event e;
machine Main {
    var n: int;
    start state S {
        entry {
            n = 1;
        }
        ignore e;
    }
}
theorem T { invariant all_main: forall (x: machine) :: x is Main; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
