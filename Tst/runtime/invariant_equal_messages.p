//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'only_one' is false for a = eGo(1)
// Two messages with the same content are two messages.
event eGo: int;
machine N { start state S { ignore eGo; } }
machine Main {
  start state S { entry { var n: N; n = new N(); send n, eGo, 1; send n, eGo, 1; } }
}
invariant same_content: forall (a: eGo, b: eGo) :: a.payload == b.payload;
invariant only_one: forall (a: eGo, b: eGo) :: a == b;
test tc {
  system { Main, N };
  main Main;
}
