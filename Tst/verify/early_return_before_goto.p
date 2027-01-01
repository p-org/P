//@ verify: fail
//@ check: skip
// 'return' in a transition function does not skip the transition.
event eGo: (x: int);
machine Main {
    start state A {
        entry { send this, eGo, (x = 1,); }
        on eGo goto B with (p: (x: int)) { if (p.x == 1) { return; } }
    }
    state B { ignore eGo; }
}
theorem T {
    invariant one: forall (e: eGo) :: inflight e ==> e.x == 1;
    invariant inA: forall (m: Main) :: m is A;
}
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
