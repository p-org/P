//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'never_lost' is false for e = eLate
// The message that waits when its target halts is neither received nor in flight afterwards.
event eStop; event eLate: int;
machine N { start state S { on eStop do { raise halt; } defer eLate; } }
machine Main {
  start state S { entry { var n: N; n = new N(); send n, eLate, 7; send n, eStop; } }
}
invariant never_lost: forall (e: eLate) :: received e || inflight e;
test tc {
  system { Main, N };
  main Main;
}
