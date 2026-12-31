//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant not_two: held
// The run in which the `assume` is false is discarded, so nothing is evaluated in it, although the
// machines that were created still run to look for their bugs.
event eGo;
machine N { var x: int; start state S { entry (n: int) { x = n; } } }
machine Main {
  start state S {
    entry { var b: bool; b = $; if (b) { new N(1); } else { new N(2); } assume b; }
  }
}
invariant not_two: forall (n: N) :: n.x != 2;
test tc [main=Main]: { Main, N };
