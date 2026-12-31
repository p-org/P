//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
//@ expect-property: invariant same: held
//@ expect-property: invariant distance: held
// An invariant uses the definition that the driver chose in this run, with the values that it took
// there. The worker computes the same in its handler.
event eGo: int;

pure change(n: int): int;
pure between(n: int): int;

machine Worker {
    var given: int;
    var changed: int;
    var distance: int;

    start state Init {
        on eGo do (n: int) {
            given = n;
            changed = change(n);
            distance = between(n);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var low = 1;
            var high = 10;
            var way = choose(2);
            if (way == 0) {
                define change(n) = low * n;
            } else if (way == 1) {
                define change(n) = low - high * n;
            } else {
                high = 20;
                define change(n) = n + 100;
            }
            define between(n) = (high - n) * 1000 + n - low;
            var w = new Worker();
            send w, eGo, 3;
            send w, eGo, 4;
        }
    }
}

invariant same: forall (w: Worker) :: w.given == 0 || w.changed == change(w.given);
invariant distance: forall (w: Worker) :: w.given == 0 || w.distance == between(w.given);

// Every way is taken.
reachable first: exists (w: Worker) :: w.given == 3 && w.changed == 3;
reachable second: exists (w: Worker) :: w.given == 3 && w.changed == -29;
reachable third: exists (w: Worker) :: w.given == 3 && w.changed == 103;

test tc {
    system { Driver, Worker };
    main Driver;
}
