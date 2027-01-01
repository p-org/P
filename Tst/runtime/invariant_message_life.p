//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant waits_or_not: held
//@ expect-property: invariant taken: held
//@ expect-property: invariant dropped_was_sent: held
//@ expect-property: invariant announced_is_not_sent: held
//@ expect-property: invariant raised_is_not_sent: held
// Where a message can be: `eTake` is taken, `eIgnore` is taken and ignored, `eLate` is discarded when
// its target halts, and `eDrop` goes to a machine that has halted.
event eTake: int; event eIgnore: int; event eLate: int; event eDrop: int; event eTold: int;
event eRaised: int;
machine N {
  var got: set[int];
  start state S {
    on eTake do (n: int) { got.add(n); raise eRaised, n; }
    on eRaised do (n: int) { raise halt; }
    ignore eIgnore;
    defer eLate, eDrop;
  }
}
machine Main {
  var n: N;
  start state S {
    entry {
      n = new N();
      send n, eIgnore, 1;
      send n, eLate, 2;
      announce eTold, 3;
      send n, eTake, 4;
      send n, eDrop, 5;
    }
  }
}
spec Told observes eTold { start state S { ignore eTold; } }
invariant waits_or_not: forall (e: eTake) :: sent e && !(inflight e && received e);
invariant taken: forall (e: eTake, n: N) :: received e ==> e.payload in n.got && !(inflight e);
invariant dropped_was_sent: forall (e: eDrop) :: sent e && !(received e);
invariant late_was_not_taken: forall (e: eLate) :: sent e && !(received e);
invariant announced_is_not_sent: !(exists (e: eTold) :: sent e);
invariant raised_is_not_sent: !(exists (e: eRaised) :: sent e);
test tc {
  system { Main, N };
  main Main;
  check Told;
}
