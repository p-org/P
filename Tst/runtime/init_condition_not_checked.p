//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: init-condition 1: not checked: it uses `rank`, which neither the test nor its driver defines
//@ expect-property: init-condition 2: held, evaluated
//@ expect-property: invariant fine: held
// A condition about a function without a body says nothing about the runs, so it is only listed.
machine Main {
  var x: int;
  start state S { entry { x = 1; } }
}
pure rank(n: int): int;
init-condition forall (m: Main) :: rank(m.x) == 0;
init-condition forall (m: Main) :: m.x == 1;
invariant fine: forall (m: Main) :: m.x < 2;
test tc [main=Main]: { Main };
