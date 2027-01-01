//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'not_two' is false for n = N(1), n.x = 2
// The program never looks at `x`, so a search that treats the values of `choose` alike must still
// try each of them for the invariant.
event eGo;
machine N { var x: int; start state S { on eGo do { x = choose(3); } } }
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
invariant not_two: forall (n: N) :: n.x != 2;
test tc {
  system { Main, N };
  main Main;
}
