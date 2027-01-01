//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: reachable logged: reached
// It has no value at first, but it is true later.
event eLog;
machine Main {
  var log: map[int, int];
  start state S { entry { send this, eLog; } on eLog do { log[2] = 1; } }
}
reachable logged: exists (m: Main) :: m.log[2] == 1;
test tc {
  system { Main };
  main Main;
}
