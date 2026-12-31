//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant within: held
//@ expect-property: invariant ordered: held
//@ expect-property: init-condition 1: held
//@ expect-property: axiom positive: held
//@ expect-property: invariant late: held
// The proof covers every value of a spec's parameters, so an invariant that reads a spec has to
// hold for each instance that the test checks, and for each pair if it reads two specs.
event eTotal: int;

spec AtMost(most: int) observes eTotal {
  var last: int;
  start state Below {
    on eTotal do (total: int) { last = total; if (total == most) { goto Full; } }
  }
  state Full { ignore eTotal; }
}

spec AtLeast(least: int) observes eTotal {
  var last: int = 100;
  start state S { on eTotal do (total: int) { last = total; } }
}

machine Driver(totals: seq[int]) {
  start state S {
    entry { for (total in totals) { announce eTotal, total; } }
  }
}

pure positive_limits(): bool = AtMost.most > 0 && AtLeast.least > 0;

init-condition AtLeast.least < AtMost.most;
axiom positive: positive_limits();
invariant within: AtMost.last <= AtMost.most;
invariant ordered: AtLeast.last >= AtLeast.least && AtLeast.least < AtMost.most;
invariant late: AtMost is Full ==> AtMost.last == AtMost.most;

test tc {
  system { Driver };
  main Driver([3, 4, 6]);
  check AtMost(6), AtLeast(3), AtMost(9), AtLeast(1);
}
