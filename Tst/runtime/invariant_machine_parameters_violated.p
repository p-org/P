//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(InvariantViolation), perSender=bug(InvariantViolation), bag=bug(InvariantViolation)
//@ expect-message: Invariant 'other_boss' is false for w = Worker(1), w.boss = Boss(0)
machine Boss { start state S { entry { new Worker(this); } } }
machine Worker(boss: Boss) { start state S { } }
invariant other_boss: forall (w: Worker) :: w.boss == default(Boss);
test tc { system { Boss, Worker }; main Boss; }
