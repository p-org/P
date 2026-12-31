//@ verify: fail
//@ check: pass
// The test only tries values that are fine, but the proof is about all of them.
event eNumber: int;

machine Sink {
    ignore eNumber;
}

machine Main(top: int) {
    var out: Sink;

    start state S {
        entry {
            out = new Sink();
            send out, eNumber, top;
            send out, eNumber, top - 1;
        }
        ignore eNumber;
    }
}

spec AtMost(most: int, offset: int) observes eNumber {
    var seen: int;

    on eNumber do (n: int) {
        assert n + offset <= most;
        seen = seen + 1;
    }
}

invariant counted: AtMost.seen >= 0;

test tc {
    system { Main, Sink };
    main Main(3);
    check AtMost(5, 2);
}
