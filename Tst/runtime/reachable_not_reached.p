//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=not-reached
//@ expect-property: reachable three: NOT REACHED, evaluated
//@ expect-property: reachable two: reached
//@ expect-note: The check got to no state that satisfies the `reachable` `three`, so this is not a pass.
// The mistake that `reachable` finds: nothing is wrong in any run, because too little happens.
event eAdd;
machine N { var x: int; start state S { on eAdd do { x = x + 1; } } }
machine Main {
  start state S { entry { var n: N; n = new N(); send n, eAdd; send n, eAdd; } }
}
reachable two: exists (n: N) :: n.x == 2;
reachable three: exists (n: N) :: n.x == 3;
test tc {
  system { Main, N };
  main Main;
}
