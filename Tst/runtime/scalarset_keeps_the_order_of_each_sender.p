//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: pex, pex+scalarset, pex+exact, pex+bfs, pex+iddfs
//@ verify-replay: false
//@ verify-shrink: false

// Each worker sends `eA` and `eB` in an order of its choice, and the hub reads them only after both
// workers are done. Until then the order inside each sender's queue is the only difference between
// two states. A search that treats equal workers as exchangeable must still keep them apart:
// otherwise it finds the bug in one of these tests only.

event eA: machine;
event eB: machine;
event eReady;
event eStart;

machine Worker(hub: machine, boss: machine) {
    start state S {
        entry {
            if ($) {
                send hub, eA, this;
                send hub, eB, this;
            } else {
                send hub, eB, this;
                send hub, eA, this;
            }
            send boss, eReady;
        }
    }
}

machine Hub(aFirst: bool) [buffer = perSender] {
    var seen: set[machine];
    var matching: int;

    start state Filling {
        defer eA, eB;
        entry {
        }
        on eStart goto Reading;
    }

    state Reading {
        on eA do (from: machine) {
            Note(from, aFirst);
        }
        on eB do (from: machine) {
            Note(from, !aFirst);
        }
    }

    fun Note(from: machine, wanted: bool) {
        if (!(from in seen)) {
            seen.add(from);
            if (wanted) {
                matching = matching + 1;
            }
            assert matching < 2, "both workers used the same order";
        }
    }
}

fun Boot(boss: machine, aFirst: bool): machine {
    var hub: machine;
    hub = new Hub(aFirst);
    new Worker(hub = hub, boss = boss);
    new Worker(hub = hub, boss = boss);
    return hub;
}

machine MainA {
    var hub: machine;
    var ready: int;

    start state S {
        entry {
            hub = Boot(this, true);
        }
        on eReady do {
            ready = ready + 1;
            if (ready == 2) {
                send hub, eStart;
            }
        }
    }
}

machine MainB {
    var hub: machine;
    var ready: int;

    start state S {
        entry {
            hub = Boot(this, false);
        }
        on eReady do {
            ready = ready + 1;
            if (ready == 2) {
                send hub, eStart;
            }
        }
    }
}

test tcA {
  system { MainA, Hub, Worker };
  main MainA;
}
test tcB {
  system { MainB, Hub, Worker };
  main MainB;
}
