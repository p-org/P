//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=bug(InvariantViolation)
//@ schedules: 200
// A bag can give the second of two equal messages first. That makes no difference to the machine
// that takes it, but it does to an invariant about the order.
event eGo: int;
machine N { start state S { ignore eGo; } }
machine Main {
  start state S { entry { var n: N; n = new N(); send n, eGo, 1; send n, eGo, 1; } }
}
invariant in_order: forall (a: eGo, b: eGo) :: a before b && received b ==> received a;
test tc {
  system { Main, N };
  main Main;
}
