//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant quorums_meet: held
//@ expect-property: invariant leader_has_quorum: held
event eVote: N; event eAsk: Main;
machine N { start state S { on eAsk do (m: Main) { send m, eVote, this; } } }
machine Main {
  var votes: set[N];
  var won: bool;
  start state S {
    entry {
      var i: int; var n: N;
      while (i < 3) { n = new N(); send n, eAsk, this; i = i + 1; }
    }
    on eVote do (n: N) { votes.add(n); if (votes.size() >= 2) { won = true; } }
  }
}
pure quorum(q: set[N]): bool = 2 * q.size() > 3;
invariant quorums_meet:
  forall (a: set[N], b: set[N]) :: quorum(a) && quorum(b) ==> exists (n: N) :: n in a && n in b;
invariant leader_has_quorum:
  forall (m: Main) :: m.won ==> exists (q: set[N]) :: quorum(q) && (forall (n: N) :: n in q ==> n in m.votes);
test tc {
  system { Main, N };
  main Main;
}
