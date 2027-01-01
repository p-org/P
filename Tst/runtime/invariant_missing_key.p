//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'positive' cannot be evaluated for n = N(1), k = 7, n.keys_ = [7], n.votes = {}: `n.votes` has no key 7
// An entry that is missing is an error, not the default value.
event eGo;
machine N {
  var keys_: seq[int];
  var votes: map[int, int];
  start state S {
    on eGo do { keys_.insert(0, 7); }
  }
}
machine Main { start state S { entry { var n: N; n = new N(); send n, eGo; } } }
invariant positive: forall (n: N, k: int) :: k in n.keys_ ==> n.votes[k] >= 0;
test tc {
  system { Main, N };
  main Main;
}
