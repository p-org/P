//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: is false for Count(2).most = 2, state of Count(2) = Full
event eOne;
spec Count(most: int) observes eOne {
  var n: int;
  start state Open { on eOne do { n = n + 1; if (n == most) { goto Full; } } }
  state Full { ignore eOne; }
}
machine Main { start state S { entry { announce eOne; announce eOne; } } }
invariant open: Count is Open;
test tc {
  system { Main };
  main Main;
  check Count(5), Count(4), Count(2);
}
