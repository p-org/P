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
machine A {
  start state S { entry (s: (x: Sink, y: Sink)) { send s.x, eFirst; send s.y, eLast; } }
}
machine B { start state S { entry (z: Sink) { send z, eMiddle; } } }
machine Main {
  start state S { entry { new A((x = new Sink(), y = new Sink())); new B(new Sink()); } }
}
invariant together: forall (a: eFirst, b: eMiddle, c: eLast) :: a <~ b ==> c <~ b;
test tc [main=Main]: { Main, A, B, Sink };
