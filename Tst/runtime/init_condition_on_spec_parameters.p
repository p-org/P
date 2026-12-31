//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InitConditionViolation), perSender=bug(InitConditionViolation), bag=bug(InitConditionViolation)
//@ expect-message: Init-condition 1 is false for AtMost(1).most = 0
// A proof takes only what the init condition says about the parameter.
event eTotal: int;
spec AtMost(most: int) observes eTotal { start state S { ignore eTotal; } }
machine Main { start state S { entry { announce eTotal, 1; } } }
init-condition AtMost.most > 0;
test tc {
  system { Main };
  main Main;
  check AtMost(3), AtMost(0);
}
