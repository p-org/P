//@ verify: pass
//@ check: pass

// A `slice` that stays inside the sequence, in a handler and in a spec.

event ePut: seq[int];

machine Node {
    var log: seq[int];
    var cut: bool;

    on ePut do (s) {
        cut = s.size() > 1;
        if (cut) {
            log = s.slice(1, s.size());
        }
        assert !cut || s.size() >= 2;
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, ePut, [1, 2];
        send n, ePut, [];
    }
    ignore ePut;
}

spec Heads observes ePut {
    var heads: seq[int];

    on ePut do (s) {
        if (s.size() > 3) {
            heads = s.slice(0, 3);
        }
    }
}

test tc {
    system { Main, Node };
    main Main;
    check Heads;
}
