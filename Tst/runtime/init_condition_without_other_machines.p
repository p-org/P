//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 1 is false for m = Main(0), m.x = 1
// The setup of a main machine that is alone, and never sends, is its whole entry code.
machine Main {
  var x: int;
  start state S { entry { x = 1; } }
}
init forall (m: Main) :: m.x == 0;
test tc {
  system { Main };
  main Main;
}
