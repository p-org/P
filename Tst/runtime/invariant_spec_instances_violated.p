//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'within' is false for AtMost(1).most = 5, AtMost(1).last = 6
//@ expect-property: invariant above: held
//@ verify-replay: true
//@ verify-shrink: true
// Only the second instance shows the bug. It is named as in the trace.
event eTotal: int;

spec AtMost(most: int) observes eTotal {
  var last: int;
  start state S { on eTotal do (total: int) { last = total; } }
}

machine Driver(totals: seq[int]) {
  start state S {
    entry { for (total in totals) { announce eTotal, total; } }
  }
}

invariant within: AtMost.last <= AtMost.most;
invariant above: AtMost.last >= 0;

test tc {
  system { Driver };
  main Driver([3, 4, 6]);
  check AtMost(9), AtMost(5), AtMost(7);
}
