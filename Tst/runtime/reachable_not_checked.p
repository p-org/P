//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=invariants-not-checked, perSender=invariants-not-checked, bag=invariants-not-checked
//@ expect-property: reachable ranked: not checked: it uses `rank`, which neither the test nor its driver defines
//@ expect-property: reachable waiting: not checked: it only speaks of `unsent` messages
//@ expect-property: reachable fine: reached
//@ expect-note: 2 `reachable` declaration(s) were not checked, so this is not a pass
event eGo;
machine Main { var x: int; start state S { entry { x = 1; send this, eGo; } ignore eGo; } }
pure rank(n: int): int;
reachable ranked: exists (m: Main) :: rank(m.x) == 1;
reachable waiting: exists (e: eGo) :: unsent e;
reachable fine: exists (m: Main) :: m.x == 1;
test tc {
  system { Main };
  main Main;
}
