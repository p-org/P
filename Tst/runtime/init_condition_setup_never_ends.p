//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=discarded, perSender=discarded, bag=discarded
//@ expect-property: init-condition 1: not checked: no run got to the end of the setup
// Every run is still in the setup when it is discarded.
machine Main {
  var x: int;
  start state S { entry { x = 1; assume false; } }
}
init forall (m: Main) :: m.x < 2;
test tc {
  system { Main };
  main Main;
}
