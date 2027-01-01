//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-property: reachable never: NOT REACHED
//@ expect-property: the check stopped at the bug
// A bug counts more than something that is not reached.
event eGo;
machine Main {
  var x: int;
  start state S { entry { send this, eGo; } on eGo do { assert false, "wrong"; } }
}
reachable never: exists (m: Main) :: m.x == 1;
test tc {
  system { Main };
  main Main;
}
