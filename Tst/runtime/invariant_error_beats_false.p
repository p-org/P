//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: cannot be evaluated for n = N(1), k = 0, n.xs = [1, 0]: division by zero
// The invariant is false for 1 and has no value for 0. The order of the values must not matter, so
// it is an error in either case.
event eGo;
machine N {
  var xs: seq[int];
  start state S { on eGo do { xs.insert(0, 0); xs.insert(0, 1); } }
}
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
invariant quotient: forall (n: N, k: int) :: k in n.xs ==> 10 / k == 1;
test tc {
  system { Main, N };
  main Main;
}
