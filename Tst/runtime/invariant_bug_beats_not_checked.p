//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: 'small' is false
//@ expect-property: invariant no_body: not checked
machine Main { var x: int; start state S { entry { x = 5; } } }
pure rank(n: int): int;
invariant no_body: forall (m: Main) :: rank(m.x) >= 0;
invariant small: forall (m: Main) :: m.x < 5;
test tc {
  system { Main };
  main Main;
}
