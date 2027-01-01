//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: init-condition 1: held, evaluated
// The first `announce` ends the setup, like `send`.
event eStart;
spec Started observes eStart { var n: int; start state S { on eStart do { n = n + 1; } } }
machine Main {
  var x: int;
  start state S { entry { x = 1; announce eStart; x = 2; } }
}
init Started.n == 0 && (forall (m: Main) :: m.x == 1);
test tc {
  system { Main };
  main Main;
  check Started;
}
