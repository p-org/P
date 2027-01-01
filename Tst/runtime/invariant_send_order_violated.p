//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'first_wins' is false for a = e
// Two machines send to different targets. Nothing but the order of the sends tells the two runs
// apart, so the search must keep that order as part of the state.
event eOne; event eTwo; event eGo;
machine Sink { start state S { ignore eOne, eTwo; } }
machine One(s: Sink) { start state S { entry { send s, eOne; } } }
machine Two(s: Sink) { start state S { entry { send s, eTwo; } } }
machine Main {
  start state S {
    entry { new One(new Sink()); new Two(new Sink()); }
  }
}
invariant first_wins: forall (a: eOne, b: eTwo) :: a before b;
test tc {
  system { Main, One, Two, Sink };
  main Main;
}
