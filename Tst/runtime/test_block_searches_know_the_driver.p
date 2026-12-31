//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor, pex+symmetry

// With specs attached, the driver is not the first instance of the run. The searches treat its
// choices differently from those of the machines that it creates.
event eGo: int;

machine Worker {
    entry {
        var unused: int;
        unused = choose(2);
    }
}

machine Driver {
    entry {
        var n: int;
        new Worker();
        n = choose(2);
        announce eGo, n;
    }
}

spec AtLeast(least: int) observes eGo {
    on eGo do (n: int) {
        assert n >= least;
    }
}

spec AtMost(most: int) observes eGo {
    on eGo do (n: int) {
        assert n <= most;
    }
}

test tcChoices {
    system { Driver, Worker };
    main Driver;
    check AtLeast(0), AtMost(1);
}
