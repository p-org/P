//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// Generated Rust gets the parameters from `start` and passes them on when it creates a machine.

type Limits = (low: int, high: int);

enum Mode { FAST, SLOW }

event eAdd: int;
event eTotal: (total: int, mode: Mode);

machine Store(parent: machine, limits: (int, int), mode: Mode, tags: seq[int], extra: any) {
    var total: int;

    start state Open {
        on eAdd do (n: int) {
            if (limits.0 <= n && n <= limits.1) {
                total = total + n + tags.size();
            }
            send parent, eTotal, (total = total, mode = mode);
            if (total > 8) {
                goto Closed;
            }
        }
    }

    state Closed {
        entry {
            assert extra != 3;
            if (mode == SLOW) {
                new Echo(limits = (low = total, high = limits.1), dest = parent);
            }
        }
        ignore eAdd;
    }
}

machine Echo(dest: machine, limits: Limits) {
    entry {
        send dest, eTotal, (total = limits.low + limits.high, mode = FAST);
    }
}

machine Main {
    entry {
        var s: machine;
        var tags: seq[int];
        tags.insert(0, 5);
        s = new Store(this, (1, 5), SLOW, tags, true);
        send s, eAdd, 4;
        send s, eAdd, 7;
        s = new Store(tags = tags, extra = 4, mode = FAST, limits = (1, 9), parent = this);
        send s, eAdd, 7;
        send s, eAdd, 7;
    }
    ignore eTotal;
}

test tc {
  system { Main, Store, Echo };
  main Main;
}
