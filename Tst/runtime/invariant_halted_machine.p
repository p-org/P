//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'small' is false for n = N(1), n.x = 9
// A halted machine keeps its last values, and quantifiers still visit it.
event eGo;
machine N { var x: int; start state S { on eGo do { x = 9; raise halt; } } }
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
invariant small: forall (n: N) :: n.x < 5;
test tc {
  system { Main, N };
  main Main;
}
