//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'together' is false for a = eFirst
// B can send between the two sends of A. No spec sees these events and each machine that takes
// one has a single sender, so only the invariant makes the order matter.
event eFirst;
event eMiddle;
event eLast;
machine Sink { start state S { ignore eFirst, eMiddle, eLast; } }
machine A(x: Sink, y: Sink) {
  start state S { entry { send x, eFirst; send y, eLast; } }
}
machine B(z: Sink) { start state S { entry { send z, eMiddle; } } }
machine Main {
  start state S { entry { new A(x = new Sink(), y = new Sink()); new B(new Sink()); } }
}
invariant together: forall (a: eFirst, b: eMiddle, c: eLast) :: a before b ==> c before b;
test tc {
  system { Main, A, B, Sink };
  main Main;
}
