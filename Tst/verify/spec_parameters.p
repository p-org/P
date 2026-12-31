//@ verify: pass
//@ check: pass
// The proof covers every value of a spec's parameters that the 'init-condition' allows. They never
// change, but the invariants have to repeat what is known about them.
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

init-condition forall (m: Main) :: m.top + AtMost.offset <= AtMost.most;

invariant bounded: forall (m: Main) :: m.top + AtMost.offset <= AtMost.most;
invariant waiting: forall (e: eNumber) :: unsent e ==> e.payload + AtMost.offset <= AtMost.most;
invariant counted: AtMost.seen >= 0;

test tc {
    system { Main, Sink };
    main Main(3);
    check AtMost(5, 2), AtMost(most = 3, offset = 0);
}
