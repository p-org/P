//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: reachable both_done: reached, evaluated
//@ expect-property: reachable lost_race: reached, evaluated
//@ expect-property: reachable at_the_start: reached, evaluated
//@ expect-property: invariant fine: held
// One state is enough for each. It need not be the same one, or the last one of a run.
event eGo; event eDone: N;
machine N { var x: int; start state S { on eGo do { x = x + 1; } } }
machine Main {
  start state S {
    entry { var a: N; var b: N; a = new N(); b = new N(); send a, eGo; send b, eGo; }
  }
}
reachable both_done: forall (n: N) :: n.x == 1;
reachable lost_race: exists (e: eGo, f: eGo) :: e before f && received f && inflight e;
reachable at_the_start: exists (n: N) :: n.x == 0;
invariant fine: forall (n: N) :: n.x < 2;
test tc {
  system { Main, N };
  main Main;
}
