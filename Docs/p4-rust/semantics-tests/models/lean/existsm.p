event eGo;
machine Main {
  start state S { on eGo do { } }
}
Theorem T {
  invariant other: exists (x: machine) :: !(x is Main);
}
Proof { prove T; }
test tc [main=Main]: { Main };
