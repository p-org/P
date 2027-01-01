//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: 'same' is false
// `receive` ends a segment, so the invariant has to hold while the machine waits there.
event eGo;
machine N {
  var a: int;
  var b: int;
  start state S {
    entry { a = 1; receive { case eGo { b = 1; } } }
  }
}
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
invariant same: forall (n: N) :: n.a == n.b;
test tc {
  system { Main, N };
  main Main;
}
