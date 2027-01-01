//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 1 cannot be evaluated for m = Main(0)
// A condition without a value is a mistake, not a pass.
machine Main {
  var log: map[int, int];
  start state S { entry { log[1] = 1; } }
}
init forall (m: Main) :: m.log[2] == 0;
test tc {
  system { Main };
  main Main;
}
