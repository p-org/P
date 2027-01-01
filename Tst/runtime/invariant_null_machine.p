//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: cannot be evaluated for m = Main(0), m.first = null: it reads `m.first.x`, but `m.first` is null, which is no `N`
// `first` has a value, but the value is no machine, so it has no field `x`.
event eGo;
machine N { var x: int; start state S { } }
machine Main {
  var first: N;
  start state S {
    entry { new N(); first = default(N); }
  }
}
invariant positive: forall (m: Main) :: m.first.x >= 0;
test tc {
  system { Main, N };
  main Main;
}
