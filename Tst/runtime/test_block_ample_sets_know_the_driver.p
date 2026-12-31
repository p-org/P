//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor, pex+ample
//@ expect-message: ticked before the driver's message

// With a spec attached, the driver is not the first instance of the run. A search that takes the
// spec for the driver lets the driver run first, and misses that a worker can tick before it gets
// the driver's message.
event eGo;
event eTick;
event eDone;

machine Worker [buffer = queue] {
    var hasTicked: bool;
    entry {
        send this, eTick;
    }
    on eTick do {
        hasTicked = true;
    }
    on eGo do {
        assert !hasTicked, "ticked before the driver's message";
    }
}

machine Driver [buffer = queue] {
    entry {
        var first: Worker;
        var second: Worker;
        first = new Worker();
        second = new Worker();
        send first, eGo;
        send second, eGo;
        announce eDone;
    }
}

spec Quiet observes eDone {
    ignore eDone;
}

test tcOrder {
    system { Driver, Worker };
    main Driver;
    check Quiet;
}
