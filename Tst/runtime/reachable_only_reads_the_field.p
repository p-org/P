//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: reachable first: reached
//@ expect-property: reachable second: reached
// Nothing but `reachable` reads `last`, so it has to stay part of the state. Two states that
// differ only in it come before the one that counts.
event eGo: int; event eDone;
machine N {
  var last: int; var seen: int; var done: bool;
  start state S {
    on eGo do (n: int) { last = n; seen = seen + 1; if (seen == 2) { send this, eDone; } }
    on eDone do { done = true; }
  }
}
machine Sender { start state S { entry (p: (n: N, v: int)) { send p.n, eGo, p.v; } } }
machine Main {
  start state S {
    entry { var n: N; n = new N(); new Sender((n = n, v = 1)); new Sender((n = n, v = 2)); }
  }
}
reachable first: exists (n: N) :: n.done && n.last == 1;
reachable second: exists (n: N) :: n.done && n.last == 2;
test tc [main=Main]: { Main, N, Sender };
