//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant within: held, evaluated
//@ expect-property: init-condition 1: held
// A parameter has its value from the start, also one that holds a machine: the setup has created the
// workers, and they have not run yet. The same goes for a field with a value in its declaration.
event eWork: int;
event eReport: int;

machine Boss(limit: int) {
  var total: int;
  var kind: event = eReport;
  start state S {
    entry {
      var n: int = 2;
      for (i in 0 ..< n) { send (new Worker(this, limit - i)), eWork, i; }
    }
    on eReport do (n: int) { total += n; }
  }
}

machine Worker(boss: Boss, most: int) {
  var done: int = 0;
  start state S {
    on eWork do (n: int) { done += n; send boss, eReport, n; }
  }
}

init-condition forall (b: Boss, w: Worker) :: b.kind == eReport && w.boss == b && w.most <= b.limit;
invariant within: forall (w: Worker) :: w.done <= w.most && w.boss.total <= w.boss.limit && w.boss.kind == eReport;
test tc { system { Boss, Worker }; main Boss(3); }
