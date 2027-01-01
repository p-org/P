//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(AxiomViolation), perSender=bug(AxiomViolation), bag=bug(AxiomViolation)
//@ expect-message: Axiom 'wrong' is false. This test sets up
//@ expect-property: axiom wrong: VIOLATED
//@ expect-property: init-condition 1: VIOLATED
// Both are false. The axiom is reported, because a wrong axiom makes the conditions meaningless.
machine Main { var x: int; start state S { entry { x = 1; } } }
init forall (m: Main) :: m.x == 0;
axiom wrong: 1 > 2;
test tc {
  system { Main };
  main Main;
}
