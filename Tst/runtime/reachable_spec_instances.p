//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=not-reached, perSender=not-reached, bag=not-reached
//@ expect-property: reachable full: reached
//@ expect-property: reachable pair_9_7: reached
//@ expect-property: reachable pair_9_0: reached
//@ expect-property: reachable pair_4_0: reached
//@ expect-property: reachable pair_4_7: reached
//@ expect-property: reachable over: NOT REACHED
//@ expect-property: reachable logged: reached
//@ expect-property: init-condition 1: held
// One instance of a spec is enough, or one pair of instances. For the first instance of `Upto`,
// the entry of `logged` is always missing. That does not hide the second one.
event eTotal: int;
spec Upto(most: int) observes eTotal {
  var log: map[int, int];
  start state Below { on eTotal do (total: int) { log[most + total] = total; if (total == most) { goto Full; } } }
  state Full { ignore eTotal; }
}
spec Last(start_at: int) observes eTotal {
  var last: int;
  start state S { entry { last = start_at; } on eTotal do (total: int) { last = total; } }
}
machine Driver(totals: seq[int]) {
  start state S { entry { for (total in totals) { announce eTotal, total; } } }
}
init-condition Upto.most > 2;
reachable full: Upto is Full;
reachable pair_9_7: Upto.most == 9 && Last.start_at == 7 && Last.last == 4;
reachable pair_9_0: Upto.most == 9 && Last.start_at == 0;
reachable pair_4_0: Upto.most == 4 && Last.start_at == 0;
reachable pair_4_7: Upto.most == 4 && Last.start_at == 7;
reachable over: Last.last > Upto.most;
reachable logged: Upto.log[8] == 4;
test tc {
  system { Driver };
  main Driver([3, 4]);
  check Upto(9), Last(0), Upto(4), Last(7);
}
