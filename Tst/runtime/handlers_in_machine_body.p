//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+dpor, pex+symmetry
//@ expect-machine: Sum
//@ expect-state: start
//@ verify-replay: true

// Everything that a state can have, without a state: entry, exit, defer, ignore and handlers.

event eAdd: int;
event eLate: int;
event eOpen;
event eSkip;

spec Sum observes eAdd {
    var total: int;

    on eAdd do (n: int) {
        total = total + n;
        assert total < 6, "too much";
    }
}

machine Adder {
    var out: machine;

    entry (o: machine) {
        out = o;
        send out, eAdd, 1;
    }
    on eOpen do {
        raise halt;
    }
    ignore eSkip;
    exit {
        send out, eAdd, 5;
    }
}

machine Main {
    entry {
        var adder: machine;
        adder = new Adder(this);
        send adder, eSkip;
        send adder, eOpen;
    }
    ignore eAdd;
}

test tc [main = Main]: assert Sum in { Main, Adder };
