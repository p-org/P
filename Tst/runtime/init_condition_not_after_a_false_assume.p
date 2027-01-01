//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: init-condition 1: held, evaluated
// A false `assume` ends the setup as well, but the system of that run is not one of the test.
machine N { start state S {} }
machine Main {
  var x: int;
  start state S { entry { x = choose(2); new N(); assume x < 2; } }
}
init forall (m: Main) :: m.x < 2;
test tc {
  system { Main, N };
  main Main;
}
