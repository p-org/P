//@ verify: pass
//@ check: skip
// 'machine' ranges over the machines that exist, also in a pure function.
pure all_main(): bool = forall (x: machine) :: x is Main;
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
theorem T { invariant all: all_main(); }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
