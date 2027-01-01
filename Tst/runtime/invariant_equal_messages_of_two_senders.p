//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ schedules: 200
//@ expect-message: Invariant 'in_order' is false for a = eGo
// The message that was sent first can arrive second. Which one was taken shows only in its sender.
event eGo;
machine Sink { start state S { ignore eGo; } }
machine A(s: Sink) { start state S { entry { send s, eGo; } } }
machine B(s: Sink) { start state S { entry { send s, eGo; } } }
machine Main {
  start state S { entry { var s: Sink; s = new Sink(); new A(s); new B(s); } }
}
invariant in_order: forall (a: eGo, b: eGo) :: a before b && received b ==> received a;
test tc {
  system { Main, A, B, Sink };
  main Main;
}
