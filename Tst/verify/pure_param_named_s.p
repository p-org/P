//@ verify: pass
//@ check: pass
// A parameter named like the state in the proof.
event e;
machine Main {
    var n: int;
    start state S { ignore e; }
}
init forall (m: Main) :: m.n == 0;
pure all_are(s: int): bool = forall (m: Main) :: m.n == s;
pure below(s: int, k: int): bool = s < k;
invariant zero: all_are(0) && below(0, 1);
test tc {
  system { Main };
  main Main;
}
