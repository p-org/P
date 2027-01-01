//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=not-reached
//@ expect-property: reachable halfway: NOT REACHED
// `x == 1` holds only while the handler is paused at its `send`, where invariants need not hold.
event eGo; event eSeen;
spec Watch observes eSeen { start state S { ignore eSeen; } }
machine N { var x: int; start state S { on eGo do { x = 1; send this, eSeen; x = 2; } ignore eSeen; } }
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
reachable halfway: exists (n: N) :: n.x == 1;
test tc {
  system { Main, N };
  main Main;
  check Watch;
}
