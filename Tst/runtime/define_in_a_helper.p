//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
//@ expect-property: invariant small: held
//@ expect-property: invariant workers: held
// The driver can define something in the functions that it calls.
event eGo;

const top: int;
const workers: set[Worker];
pure twice(n: int): int;

fun defineTop(n: int) {
    define top = n;
}

machine Worker {
    var n: int;

    start state Init {
        on eGo do {
            n = top;
        }
    }
}

machine Driver {
    fun setUp(all_workers: set[Worker]) {
        define workers = all_workers;
        define twice(n) = 2 * n;
        defineTop(4);
    }

    start state Init {
        entry {
            var a = new Worker();
            setUp({a, new Worker()});
            assert top == 4 && workers.size() == 2;
            send all workers, eGo;
        }
    }
}

invariant small: forall (w: Worker) :: twice(w.n) <= 2 * top;
invariant workers: forall (w: Worker) :: w in workers;

test tc {
    system { Driver, Worker };
    main Driver;
}
