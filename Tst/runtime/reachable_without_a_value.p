//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=not-reached
//@ expect-property: in some state it had no value:
// A state in which the condition has no value does not satisfy it. The report names the error.
machine Main {
  var log: map[int, int];
  start state S { entry { log[1] = 1; } }
}
reachable logged: exists (m: Main) :: m.log[2] == 1;
test tc {
  system { Main };
  main Main;
}
