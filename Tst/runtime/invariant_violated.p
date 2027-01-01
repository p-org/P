//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'below_three' is false for n =
//@ expect-property: invariant below_three: VIOLATED
//@ expect-property: invariant never_negative: held
event eAdd;
machine N {
  var x: int;
  start state S { on eAdd do { x = x + 1; } }
}
machine Main {
  start state S {
    entry { var n: N; n = new N(); send n, eAdd; send n, eAdd; send n, eAdd; }
  }
}
invariant never_negative: forall (n: N) :: n.x >= 0;
invariant below_three: forall (n: N) :: n.x < 3;
test tc {
  system { Main, N };
  main Main;
}
