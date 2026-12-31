//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant sums: held
event eGo;
machine Main {
  var xs: seq[int];
  start state S { entry { for (i in 0 ..< 100) { xs.append(i); } } }
}
// The recursion is 100 calls deep.
pure sum(m: Main, n: int): int = if (n == 0) 0 else m.xs[n] + sum(m, n - 1);
invariant sums: forall (m: Main) :: sum(m, 99) == 4950;
test tc { system { Main }; main Main; }
