//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'taken_once' is false for a = eGo(1)
// Equal messages are still two messages once both were taken.
event eGo: int;
machine N { start state S { ignore eGo; } }
machine Main {
  start state S { entry { var n: N; n = new N(); send n, eGo, 1; send n, eGo, 1; } }
}
invariant taken_once: forall (a: eGo, b: eGo) :: received a && received b ==> a == b;
test tc {
  system { Main, N };
  main Main;
}
