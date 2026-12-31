//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit, observe

// Handlers directly in the body of a machine and a spec: the VM and generated Rust do the same.

event ePut: int;
event eTake;
event eStop;
event eTotal: int;
event eTaken: int;

machine Store {
    var parent: machine;
    var total: int;
    var start_: int;

    entry (p: machine) {
        parent = p;
        send parent, eTotal, 0;
    }
    on ePut do (n: int) {
        total = total + n;
        if (total > 5) {
            raise eTake;
        }
    }
    on eTake do {
        start_ = start_ + 1;
        send parent, eTotal, total;
        announce eTaken, total;
        total = 0;
    }
    on eStop do {
        raise halt;
    }
    exit {
        send parent, eTotal, 0 - start_;
    }
}

spec TotalsAreSmall observes eTaken {
    var seen: int;

    on eTaken do (n: int) {
        seen = seen + 1;
        assert n < 20;
    }
}

machine Main {
    entry {
        var s: machine;
        s = new Store(this);
        send s, ePut, 2;
        send s, ePut, 7;
        send s, ePut, 1;
        send s, eTake;
        send s, eStop;
        send s, ePut, 4;
    }
    ignore eTotal;
}

test tc [main = Main]: assert TotalsAreSmall in { Main, Store };
