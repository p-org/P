//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant yes_before_done: held
//@ expect-property: invariant one_direction: held
// The order in which messages were sent, also after they were taken or lost.
event eAsk: Main; event eYes: N; event eDone; event eOther;
machine N { start state S { on eAsk do (m: Main) { send m, eYes, this; } ignore eDone; } }
machine Main {
  var n: int;
  var all: seq[N];
  start state S {
    entry {
      all.insert(0, new N()); all.insert(1, new N());
      send all[0], eAsk, this;
      send all[1], eAsk, this;
    }
    on eYes do {
      n = n + 1;
      if (n == 2) { send all[0], eDone; }
    }
  }
}
invariant yes_before_done: forall (y: eYes, d: eDone) :: y before d;
invariant asks_first: forall (a: eAsk, d: eDone) :: a before d;
invariant one_direction: forall (a: eYes, b: eYes) :: a != b ==> (a before b) == !(b before a);
invariant not_itself: forall (a: eYes) :: !(a before a);
test tc {
  system { Main, N };
  main Main;
}
