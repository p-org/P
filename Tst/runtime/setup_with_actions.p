//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ schedules: 100
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
// `Create` is left in the same step that creates the system, also if that step waits at choices.
// So its action never runs, although its condition is true all the time.
event eCount: int;

spec Complete observes eCount {
  start state S {
    on eCount do (n: int) { assert n == 3, "an action ran while the system was created"; }
  }
}

machine Worker(all: set[machine], size: int) {
  var done: bool;
  start state S {
    action report when !done { done = true; announce eCount, size; }
  }
}

machine Main {
  var all: set[machine];
  start state Create {
    entry {
      var i: int;
      while (i < 3) {
        all += (new Worker(all, 3));
        i = i + 1;
        if ($) { i = i + 0; }
      }
      goto Run;
    }
    action early when sizeof(all) < 3 { announce eCount, sizeof(all); }
  }
  state Run {
    entry { if ($) { all = all; } }
    action late when sizeof(all) > 0 { announce eCount, sizeof(all); all = default(set[machine]); }
  }
}

test T { system { Main, Worker }; main Main; check Complete; }
