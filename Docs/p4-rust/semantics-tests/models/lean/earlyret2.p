event eGo: (x: int);
machine Main {
  start state A {
    entry { send this, eGo, (x = 1,); }
    on eGo goto B with (p: (x: int)) { if (p.x == 1) { return; } }
  }
  state B { entry { assert false; } ignore eGo; }
}
Theorem T {
  invariant one: forall (e: eGo) :: inflight e ==> e.x == 1;
  invariant inA: forall (m: Main) :: m is A;
}
Proof { prove T; }
test tc [main=Main]: { Main };
