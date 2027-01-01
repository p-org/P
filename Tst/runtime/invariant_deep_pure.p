//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant sums: held
event eGo;
machine Main {
  var xs: seq[int];
  var sums: seq[int];
  start state S {
    entry {
      var i: int; var sum: int;
      while (i < 100) { sum = sum + i; xs.insert(i, i); sums.insert(i, sum); i = i + 1; }
    }
  }
}
// The recursion is 100 calls deep.
pure right(m: Main, n: int): bool =
  n == 0 || (m.sums[n] == m.sums[n - 1] + m.xs[n] && right(m, n - 1));
invariant sums: forall (m: Main) :: right(m, 99);
test tc {
  system { Main };
  main Main;
}
